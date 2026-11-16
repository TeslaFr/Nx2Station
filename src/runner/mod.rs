pub mod archive;
pub mod command;
pub mod config;
pub mod exec;
pub mod fetch;
pub mod manifest;
pub mod project;
pub mod runtime;

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use config::Script;
use exec::{Console, Phase, Stream};
use fetch::Fetch;

/// Lifecycle of a single run, observable from the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Running { script: String, ip: Ipv4Addr },
    Done { code: i32 },
    Failed { message: String },
}

/// Drives one script run at a time on a background thread, exposing its live
/// console and status. The background holds no state the UI cannot re-read.
pub struct Runner {
    console: Console,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    active: Arc<AtomicBool>,
}

impl Default for Runner {
    fn default() -> Self {
        Runner {
            console: Console::default(),
            stop: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(Status::Idle)),
            active: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Runner {
    pub fn new() -> Self {
        Self::default()
    }

    /// The live console; callers snapshot it to render output.
    pub fn console(&self) -> Console {
        self.console.clone()
    }

    /// A copy of the current status.
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Request the active run (if any) to stop at the next phase boundary.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// True while a run is in progress; a fresh launch would be refused.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Start running `script` against `ip` on a background thread. Refuses a
    /// second run while one is already active.
    pub fn launch<F: Fetch + Send + 'static>(
        &self,
        script: Script,
        ip: Ipv4Addr,
        data_dir: PathBuf,
        fetch: F,
    ) -> Result<(), String> {
        if self
            .active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("a run is already in progress".to_string());
        }
        self.stop.store(false, Ordering::SeqCst);
        self.console.clear();
        self.set_status(Status::Running {
            script: script.name.clone(),
            ip,
        });

        let console = self.console.clone();
        let stop = Arc::clone(&self.stop);
        let status = Arc::clone(&self.status);
        let active = Arc::clone(&self.active);
        thread::spawn(move || {
            // The guard makes the lifecycle panic-safe: if `run_chain` (or
            // anything it calls) panics, the thread unwinds without setting a
            // terminal status, and the guard's drop records `Failed` and clears
            // `active` so `status()` never stays `Running` and later launches
            // are not refused forever.
            let mut guard = FinishGuard {
                status,
                active,
                finished: false,
            };
            let outcome = run_chain(&script, ip, &data_dir, &fetch, &stop, &console);
            let next = match outcome {
                Ok(code) => Status::Done { code },
                Err(message) => {
                    console.push(Stream::Status, format!("error: {message}"));
                    Status::Failed { message }
                }
            };
            *guard.status.lock().unwrap_or_else(|e| e.into_inner()) = next;
            guard.finished = true;
        });
        Ok(())
    }

    fn set_status(&self, status: Status) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }
}

/// Ensures a run always leaves the `Running` state. On drop it clears `active`,
/// and if no terminal status was recorded (the worker panicked) it records a
/// `Failed` status so the Runner stays usable.
struct FinishGuard {
    status: Arc<Mutex<Status>>,
    active: Arc<AtomicBool>,
    finished: bool,
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        if !self.finished {
            *self.status.lock().unwrap_or_else(|e| e.into_inner()) = Status::Failed {
                message: "internal error".to_string(),
            };
        }
        self.active.store(false, Ordering::SeqCst);
    }
}

/// Parse the major version out of a `vX.Y.Z` string.
fn node_major(version: &str) -> Option<u32> {
    version
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|major| major.parse().ok())
}

fn stopped(stop: &Arc<AtomicBool>) -> bool {
    stop.load(Ordering::SeqCst)
}

/// Run the whole chain: provision Node (if needed), provision the project,
/// then run the `pre`, `exec` and `post` phases in order. Returns the final
/// exit code on success, or an error message describing the failure.
fn run_chain(
    script: &Script,
    ip: Ipv4Addr,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<i32, String> {
    // 1. Node runtime, only when the script asks for it.
    let node_bin = if let Some(minimum) = script.deps.node {
        let target = manifest::current_target().ok_or("no pinned Node build for this platform")?;
        let build = manifest::node_build(target).ok_or("no pinned Node build for this platform")?;
        let shipped = node_major(build.version)
            .ok_or_else(|| format!("cannot parse bundled Node version {}", build.version))?;
        if !manifest::satisfies(shipped, Some(minimum)) {
            return Err(format!(
                "script needs Node >= {minimum}, but the bundled runtime is {}",
                build.version
            ));
        }
        if stopped(stop) {
            return Err("stopped".to_string());
        }
        console.push(Stream::Status, "provisioning Node runtime");
        Some(runtime::ensure_node(data_dir, target, fetch)?)
    } else {
        None
    };
    if stopped(stop) {
        return Err("stopped".to_string());
    }

    // 2. Project tree.
    console.push(Stream::Status, "provisioning project");
    let project_dir = project::ensure(data_dir, &script.id, &script.source, fetch, false)?;
    if stopped(stop) {
        return Err("stopped".to_string());
    }

    // 3. Phases. `extra_path` prepends the Node bin dir when present.
    let extra_path = node_bin.clone().unwrap_or_else(|| project_dir.clone());
    let mut last = 0;
    for (label, steps) in [
        ("pre", &script.pre),
        ("exec", &script.exec),
        ("post", &script.post),
    ] {
        for command_line in steps {
            if stopped(stop) {
                return Err("stopped".to_string());
            }
            let argv = command::render(command_line, ip)?;
            console.push(Stream::Status, format!("$ {command_line}"));
            let phase = Phase { argv };
            let code = exec::run_phase(&phase, &project_dir, &extra_path, stop, console)?;
            if code != 0 {
                return Err(format!(
                    "{label} command failed (exit {code}): {command_line}"
                ));
            }
            last = code;
        }
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::{Deps, Source};
    use fetch::Fetched;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[derive(Clone)]
    struct FakeFetch {
        routes: Arc<HashMap<String, Vec<u8>>>,
    }

    impl FakeFetch {
        fn new(routes: HashMap<String, Vec<u8>>) -> Self {
            FakeFetch {
                routes: Arc::new(routes),
            }
        }
    }

    impl Fetch for FakeFetch {
        fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched, String> {
            if etag.is_some() {
                return Ok(Fetched::NotModified);
            }
            match self.routes.get(url) {
                Some(bytes) => Ok(Fetched::Body {
                    bytes: bytes.clone(),
                    etag: Some("\"etag-1\"".to_string()),
                }),
                None => Err(format!("no route for {url}")),
            }
        }
    }

    fn fake_zip() -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file("proj/package.json", opts).unwrap();
        w.write_all(b"{}").unwrap();
        w.finish().unwrap().into_inner()
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wnx-runner-{name}-{}-{:p}",
            std::process::id(),
            &name
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const URL: &str = "test://proj.zip";

    fn script(pre: &[&str], exec: &[&str], post: &[&str]) -> Script {
        Script {
            id: "runner-test".to_string(),
            name: "Runner Test".to_string(),
            source: Source::Zip { url: URL.into() },
            deps: Deps::default(),
            pre: pre.iter().map(|s| s.to_string()).collect(),
            exec: exec.iter().map(|s| s.to_string()).collect(),
            post: post.iter().map(|s| s.to_string()).collect(),
            visible: true,
        }
    }

    fn fetch() -> FakeFetch {
        let mut routes = HashMap::new();
        routes.insert(URL.to_string(), fake_zip());
        FakeFetch::new(routes)
    }

    fn wait_until(runner: &Runner, pred: impl Fn(&Status) -> bool, timeout: Duration) -> Status {
        let deadline = Instant::now() + timeout;
        loop {
            let status = runner.status();
            if pred(&status) {
                return status;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting; last status = {status:?}");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn runs_pre_exec_post_in_order_and_finishes_done() {
        let data = scratch("order");
        let runner = Runner::new();
        let s = script(&["/bin/echo PRE"], &["/bin/echo EXEC"], &["/bin/echo POST"]);
        runner
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), fetch())
            .unwrap();

        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });

        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        assert_eq!(out, vec!["PRE", "EXEC", "POST"]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_second_launch_while_running_is_refused() {
        let data = scratch("busy");
        let runner = Runner::new();
        let slow = script(&[], &["/bin/sh -c 'sleep 0.4'"], &[]);
        runner
            .launch(slow, Ipv4Addr::LOCALHOST, data.clone(), fetch())
            .unwrap();

        let second = runner.launch(
            script(&[], &["/bin/echo hi"], &[]),
            Ipv4Addr::LOCALHOST,
            data.clone(),
            fetch(),
        );
        assert!(second.is_err(), "second launch must be refused");

        wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        // Once finished, a fresh launch is accepted again.
        runner
            .launch(
                script(&[], &["/bin/echo again"], &[]),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                fetch(),
            )
            .unwrap();
        wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. }),
            Duration::from_secs(10),
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_failing_phase_ends_failed_and_skips_later_phases() {
        let data = scratch("fail");
        let runner = Runner::new();
        let s = script(
            &["/bin/echo PRE"],
            &["/bin/sh -c 'exit 7'"],
            &["/bin/echo POST"],
        );
        runner
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), fetch())
            .unwrap();

        let status = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        match status {
            Status::Failed { message } => assert!(message.contains("exit 7"), "{message}"),
            other => panic!("expected Failed, got {other:?}"),
        }
        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        assert_eq!(out, vec!["PRE"], "post must not run after a failure");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn stop_interrupts_the_run_and_skips_later_phases() {
        let data = scratch("stop");
        let runner = Runner::new();
        let s = script(
            &["/bin/echo PRE"],
            &["/bin/sh -c 'sleep 5'"],
            &["/bin/echo POST"],
        );
        runner
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), fetch())
            .unwrap();

        // Wait until the exec phase has actually started (PRE is on the console).
        wait_until(
            &runner,
            |_| {
                runner
                    .console()
                    .snapshot()
                    .iter()
                    .any(|l| l.stream == Stream::Out && l.text == "PRE")
            },
            Duration::from_secs(10),
        );
        runner.stop();

        let status = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert!(matches!(status, Status::Failed { .. }), "{status:?}");
        assert!(
            !runner
                .console()
                .snapshot()
                .iter()
                .any(|l| l.stream == Stream::Out && l.text == "POST"),
            "post must not run after stop"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A fetcher that panics, to prove the worker lifecycle is panic-safe.
    #[derive(Clone)]
    struct PanicFetch;

    impl Fetch for PanicFetch {
        fn get(&self, _url: &str, _etag: Option<&str>) -> Result<Fetched, String> {
            panic!("boom in fetch");
        }
    }

    #[test]
    fn a_panic_in_the_chain_leaves_failed_not_running_forever() {
        let data = scratch("panic");
        let runner = Runner::new();
        // Silence the expected panic backtrace from the worker thread.
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));

        runner
            .launch(
                script(&[], &["/bin/echo hi"], &[]),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                PanicFetch,
            )
            .unwrap();

        let status = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert!(
            matches!(status, Status::Failed { .. }),
            "a panicking run must reach Failed, got {status:?}"
        );

        std::panic::set_hook(previous);

        // The Runner must be usable again: a fresh launch is accepted, not
        // refused forever by a stuck `active` flag.
        runner
            .launch(
                script(&[], &["/bin/echo again"], &[]),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                fetch(),
            )
            .unwrap();
        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn node_major_is_parsed() {
        assert_eq!(node_major("v24.22.3"), Some(24));
        assert_eq!(node_major("20.1.0"), Some(20));
        assert_eq!(node_major("junk"), None);
    }

    /// Real end-to-end run against the network (no Node needed): fetches a tiny
    /// public GitHub project, extracts and flattens it, then runs a phase that
    /// reads an extracted file. Proves the real HTTP -> extract -> phase chain.
    /// Run with `cargo test --locked -- --ignored full_real_project_run`.
    #[test]
    #[ignore]
    fn full_real_project_run() {
        use fetch::HttpClient;
        let data = scratch("realproject");
        let runner = Runner::new();
        let s = Script {
            id: "octocat-hello-world".to_string(),
            name: "Hello World".to_string(),
            source: Source::Repo {
                url: "https://github.com/octocat/Hello-World".to_string(),
                reference: "master".to_string(),
            },
            deps: Deps::default(),
            pre: vec![],
            exec: vec!["cat README".to_string()],
            post: vec![],
            visible: true,
        };
        runner
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), HttpClient::new())
            .unwrap();
        let status = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(120),
        );
        assert_eq!(
            status,
            Status::Done { code: 0 },
            "console: {:?}",
            runner.console().snapshot()
        );
        assert!(
            runner
                .console()
                .snapshot()
                .iter()
                .any(|l| l.stream == Stream::Out && !l.text.is_empty()),
            "expected output from the extracted project"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Real network check that the pinned Node archive downloads and matches its
    /// pinned SHA-256. NOTE: `runtime::ensure_node` cannot yet *install* the real
    /// build: the Node tarball contains symlinks (`bin/npm`, `npx`, `corepack`)
    /// that `archive::extract_tar_gz` rejects by design, so full node
    /// provisioning is blocked until the archive module gains safe symlink
    /// support. This test exercises the fetch + checksum half end to end.
    /// Run with `cargo test --locked -- --ignored real_node_download_checksum`.
    #[test]
    #[ignore]
    fn real_node_download_checksum() {
        use fetch::{Fetched, HttpClient};
        let target = manifest::current_target().expect("linux host");
        let build = manifest::node_build(target).expect("pinned build");
        let client = HttpClient::new();
        let Fetched::Body { bytes, .. } = client.get(build.url, None).unwrap() else {
            panic!("expected a 200 body");
        };
        assert_eq!(manifest::sha256_hex(&bytes), build.sha256);
    }
}
