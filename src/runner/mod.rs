pub mod archive;
pub mod command;
pub mod config;
pub mod exec;
pub mod fetch;
pub mod manifest;
pub mod project;
pub mod runtime;
pub mod venv;

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use config::Script;
use exec::{Console, Stream};
use fetch::Fetch;

/// Lifecycle of a single run, observable from the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Running {
        script: String,
        ip: Ipv4Addr,
    },
    Done {
        code: i32,
    },
    /// The run was cancelled by the user (Stop); a neutral terminal state,
    /// distinct from a genuine failure.
    Stopped,
    Failed {
        message: String,
    },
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

    /// Request the active run (if any) to stop at the next phase boundary, and
    /// to cancel an in-flight download promptly.
    pub fn stop(&self) {
        if self.active() {
            self.console.push(Stream::Status, "stopping...");
        }
        self.stop.store(true, Ordering::SeqCst);
    }

    /// True while a run is in progress; a fresh launch would be refused.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Start running `script` against `ip` on a background thread. Refuses a
    /// second run while one is already active. With `update` true the project
    /// tree is conditionally refreshed (ETag) before the phases run. With
    /// `force_standalone` true the private, downloaded runtime is always used;
    /// otherwise a compatible system runtime is reused when present.
    pub fn launch<F: Fetch + Send + 'static>(
        &self,
        script: Script,
        ip: Ipv4Addr,
        data_dir: PathBuf,
        update: bool,
        force_standalone: bool,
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
            let outcome = run_chain(
                &script,
                ip,
                &data_dir,
                &fetch,
                &stop,
                &console,
                update,
                force_standalone,
            );
            // A user Stop takes precedence over however the chain happened to
            // end (a killed phase looks like exit 143, a cancelled download
            // returns an error): report a neutral stopped state, not a failure.
            let next = if stopped(&stop) {
                console.push(Stream::Status, "stopped");
                Status::Stopped
            } else {
                match outcome {
                    Ok(code) => Status::Done { code },
                    Err(message) => {
                        console.push(Stream::Status, format!("error: {message}"));
                        Status::Failed { message }
                    }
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

/// Parse the major version out of a `vX.Y.Z` string. Only used by the Node
/// provisioning path, on the platforms the runner supports.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn node_major(version: &str) -> Option<u32> {
    version
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|major| major.parse().ok())
}

/// Which Node runtime a run should use.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeChoice {
    /// Reuse the system Node already on PATH; the value is its major version.
    /// Nothing is downloaded and no bin dir is prepended.
    System(u32),
    /// Provision and use the private, pinned Node.
    Private,
}

/// A probe for a system Node/npm, behind a trait so tests never depend on a
/// real Node being installed.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub trait SystemNode {
    /// The major version of the system `node`, or `None` when it is absent or
    /// its version cannot be parsed.
    fn version(&self) -> Option<u32>;
    /// Whether a system `npm` is present and runnable.
    fn has_npm(&self) -> bool;
}

/// The real probe: runs `node --version` and `npm --version` on the host.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct HostNode;

/// Run `<program> <args...>` to probe a system tool. On Windows `npm` is
/// `npm.cmd`, which `Command::new("npm")` cannot resolve (CreateProcess only
/// appends `.exe`), so the probe goes through `cmd /C` there, exactly like the
/// phases; `CREATE_NO_WINDOW` keeps a console from flashing for this GUI app.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn probe_tool(program: &str, args: &[&str]) -> Option<std::process::Output> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new("cmd");
        command.arg("/C").arg(program).args(args);
        command
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .output()
            .ok()
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(program).args(args).output().ok()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl SystemNode for HostNode {
    fn version(&self) -> Option<u32> {
        let output = probe_tool("node", &["--version"])?;
        if !output.status.success() {
            return None;
        }
        node_major(String::from_utf8_lossy(&output.stdout).trim())
    }
    fn has_npm(&self) -> bool {
        probe_tool("npm", &["--version"])
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

/// Decide which Node runtime to use. Pure, so it is exhaustively unit-tested.
/// `min` is the script's minimum major (if any); `system` is the system Node's
/// major (if present) and `npm` whether system npm is present. A system Node is
/// reused only when `force_standalone` is off, the Node is present and new
/// enough, and npm is present too; otherwise the private runtime is chosen.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn choose_node(
    min: Option<u32>,
    force_standalone: bool,
    system: Option<u32>,
    npm: bool,
) -> NodeChoice {
    if force_standalone {
        return NodeChoice::Private;
    }
    match system {
        Some(major) if npm && manifest::satisfies(major, min) => NodeChoice::System(major),
        _ => NodeChoice::Private,
    }
}

/// Resolve the Node runtime for a script that declares `minimum`. Returns the
/// bin dir to prepend to PATH when the private runtime is used, or `None` when
/// a compatible system Node is reused (it is already on PATH). The chosen
/// runtime is logged to the console. Only the private branch downloads.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn resolve_node(
    minimum: u32,
    force_standalone: bool,
    system: &dyn SystemNode,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<Option<PathBuf>, String> {
    let choice = choose_node(
        Some(minimum),
        force_standalone,
        system.version(),
        system.has_npm(),
    );
    match choice {
        NodeChoice::System(major) => {
            console.push(
                Stream::Status,
                format!("Node systeme v{major} / System Node v{major}"),
            );
            Ok(None)
        }
        NodeChoice::Private => {
            let target =
                manifest::current_target().ok_or("no pinned Node build for this platform")?;
            let build =
                manifest::node_build(target).ok_or("no pinned Node build for this platform")?;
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
            console.push(
                Stream::Status,
                format!("Node prive {v} / Private Node {v}", v = build.version),
            );
            Ok(Some(runtime::ensure_node(data_dir, target, fetch, stop)?))
        }
    }
}

/// Parse the (major, minor) version out of a `Python X.Y.Z` version-banner
/// line. The prefix is matched case-insensitively and the first two dotted
/// numbers are taken (`Python 3` parses as `(3, 0)`). Returns `None` when the
/// text does not look like a Python version banner. Only used by the Python
/// provisioning path, on the platforms the runner supports.
///
/// Consumed by the run chain in a later task; silenced until then, like the
/// other not-yet-wired Python items.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[cfg_attr(not(test), expect(dead_code))]
fn python_version(text: &str) -> Option<(u32, u32)> {
    let rest = text.trim().to_ascii_lowercase();
    let rest = rest.strip_prefix("python")?.trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let mut numbers = rest[..end].split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next().map_or(Ok(0), |n| n.parse()).ok()?;
    Some((major, minor))
}

/// Which Python runtime a run should use.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[cfg_attr(not(test), expect(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PythonChoice {
    /// Reuse the system Python already on PATH; the value is its
    /// (major, minor) version. Nothing is downloaded and no bin dir is
    /// prepended.
    System((u32, u32)),
    /// Provision and use the private, pinned Python.
    Private,
}

/// A probe for a system Python, behind a trait so tests never depend on a
/// real Python being installed.
///
/// Consumed by the run chain in a later task; silenced until then, like the
/// other not-yet-wired Python items.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[expect(dead_code)]
pub trait SystemPython {
    /// The (major, minor) version of the system Python, or `None` when it is
    /// absent or its version cannot be parsed.
    fn version(&self) -> Option<(u32, u32)>;
    /// Whether `pip` is usable with the system Python (the venv bootstrap
    /// needs it).
    fn has_pip(&self) -> bool;
    /// The command name that probed OK (`python3` or `python`), so callers
    /// invoke the probed interpreter instead of guessing the name again.
    fn program(&self) -> Option<String>;
}

/// The real probe: runs `python3 --version` then `python --version` on Unix,
/// `python --version` on Windows, plus `-m pip --version` for pip.
///
/// Exercised only by the `#[ignore]` test of a later task; silenced until
/// then, like the other not-yet-wired Python items.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[expect(dead_code)]
struct HostPython;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl HostPython {
    /// The candidate interpreter names, in probe order. On Windows there is
    /// only `python` (no `python3.exe` shim on a stock install); on Unix
    /// `python3` is preferred, falling back to `python`.
    #[expect(dead_code)]
    fn candidates() -> &'static [&'static str] {
        if cfg!(windows) {
            &["python"]
        } else {
            &["python3", "python"]
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl SystemPython for HostPython {
    fn version(&self) -> Option<(u32, u32)> {
        Self::candidates().iter().find_map(|program| {
            let output = probe_tool(program, &["--version"])?;
            if !output.status.success() {
                return None;
            }
            python_version(String::from_utf8_lossy(&output.stdout).trim())
        })
    }
    fn has_pip(&self) -> bool {
        Self::candidates().iter().any(|program| {
            probe_tool(program, &["-m", "pip", "--version"])
                .map(|o| o.status.success())
                .unwrap_or(false)
        })
    }
    fn program(&self) -> Option<String> {
        Self::candidates()
            .iter()
            .find(|program| {
                probe_tool(program, &["--version"])
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            })
            .map(|program| program.to_string())
    }
}

/// Decide which Python runtime to use. Pure, so it is exhaustively
/// unit-tested. `minimum` is the script's minimum (major, minor) version (if
/// any); `system` is the system Python's version (if present) and `pip`
/// whether system pip works. A system Python is reused only when
/// `force_standalone` is off, the Python is present and new enough, and pip
/// works too; otherwise the private runtime is chosen.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[cfg_attr(not(test), expect(dead_code))]
fn choose_python(
    minimum: Option<(u32, u32)>,
    force_standalone: bool,
    system: Option<(u32, u32)>,
    pip: bool,
) -> PythonChoice {
    if force_standalone {
        return PythonChoice::Private;
    }
    match system {
        Some(version) if pip && manifest::satisfies_python(version, minimum) => {
            PythonChoice::System(version)
        }
        _ => PythonChoice::Private,
    }
}

fn stopped(stop: &Arc<AtomicBool>) -> bool {
    stop.load(Ordering::SeqCst)
}

/// Run the whole chain: provision Node (if needed), provision the project,
/// then run the `pre`, `exec` and `post` phases in order. Returns the final
/// exit code on success, or an error message describing the failure.
///
/// Supported on Linux, macOS and Windows. On any other platform the runner
/// refuses to download and execute third-party code, running nothing.
#[allow(clippy::too_many_arguments)]
fn run_chain(
    script: &Script,
    ip: Ipv4Addr,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
    update: bool,
    force_standalone: bool,
) -> Result<i32, String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        run_chain_supported(
            script,
            ip,
            data_dir,
            fetch,
            stop,
            console,
            update,
            force_standalone,
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (
            script,
            ip,
            data_dir,
            fetch,
            stop,
            console,
            update,
            force_standalone,
        );
        // Internal strings stay French; the UI translates them at display time
        // via i18n `ERROR_TEXT`. This literal must stay byte-identical to that
        // key so the English counterpart ("Scripts are not supported on this
        // platform yet.") fires.
        Err("Les scripts ne sont pas encore pris en charge sur ce système.".to_string())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
fn run_chain_supported(
    script: &Script,
    ip: Ipv4Addr,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
    update: bool,
    force_standalone: bool,
) -> Result<i32, String> {
    // 1. Node runtime, only when the script asks for it. Either reuse a
    // compatible system Node (nothing prepended; it is already on PATH) or
    // provision the private one and prepend its bin dir.
    let node_bin = if let Some(minimum) = script.deps.node {
        resolve_node(
            minimum,
            force_standalone,
            &HostNode,
            data_dir,
            fetch,
            stop,
            console,
        )?
    } else {
        None
    };
    if stopped(stop) {
        return Err("stopped".to_string());
    }

    // 2. Project tree.
    console.push(Stream::Status, "provisioning project");
    let project_dir = project::ensure(data_dir, &script.id, &script.source, fetch, stop, update)?;
    if stopped(stop) {
        return Err("stopped".to_string());
    }

    // 3. Phases. The provisioned Node bin dir is prepended to PATH when the
    // script declared `node:`; a runtime-less script gets NO provisioned
    // runtime and no PATH changes, only the project dir as its working dir.
    // Later stages prepend more private dirs here (Python, venv).
    let extra_paths: Vec<PathBuf> = node_bin.iter().cloned().collect();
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
            let phase = exec::Phase { argv };
            let code = exec::run_phase(&phase, &project_dir, &extra_paths, stop, console)?;
            // A user Stop mid-phase kills the child (looks like exit 143): treat
            // it as a stop, not a command failure.
            if stopped(stop) {
                return Err("stopped".to_string());
            }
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

/// Pure-logic test, kept platform-neutral. `node_major` and `choose_node` only
/// exist on the Node provisioning path (Linux/macOS/Windows), so these pure
/// tests are gated the same way; they need no shell and run everywhere it does.
#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod logic_tests {
    use super::{NodeChoice, choose_node, node_major};

    #[test]
    fn node_major_is_parsed() {
        assert_eq!(node_major("v24.22.3"), Some(24));
        assert_eq!(node_major("20.1.0"), Some(20));
        assert_eq!(node_major("junk"), None);
    }

    // `choose_node` is pure; exercise the whole decision space:
    // force on/off x system present/absent/too-old x npm present/absent x
    // min some/none.
    #[test]
    fn force_standalone_always_picks_the_private_runtime() {
        // Even a perfectly compatible system Node is ignored when forced.
        assert_eq!(
            choose_node(Some(20), true, Some(24), true),
            NodeChoice::Private
        );
        assert_eq!(choose_node(None, true, Some(24), true), NodeChoice::Private);
        assert_eq!(
            choose_node(Some(20), true, None, false),
            NodeChoice::Private
        );
    }

    #[test]
    fn a_compatible_system_node_is_reused_when_not_forced() {
        // Newer than, equal to, and (with no floor) any version all qualify.
        assert_eq!(
            choose_node(Some(20), false, Some(24), true),
            NodeChoice::System(24)
        );
        assert_eq!(
            choose_node(Some(20), false, Some(20), true),
            NodeChoice::System(20)
        );
        assert_eq!(
            choose_node(None, false, Some(18), true),
            NodeChoice::System(18)
        );
    }

    #[test]
    fn an_absent_too_old_or_npm_less_system_falls_back_to_private() {
        // Absent node.
        assert_eq!(
            choose_node(Some(20), false, None, true),
            NodeChoice::Private
        );
        // Present but too old.
        assert_eq!(
            choose_node(Some(20), false, Some(18), true),
            NodeChoice::Private
        );
        // Present and new enough, but no npm.
        assert_eq!(
            choose_node(Some(20), false, Some(24), false),
            NodeChoice::Private
        );
        // Absent node and no npm.
        assert_eq!(
            choose_node(Some(20), false, None, false),
            NodeChoice::Private
        );
    }
}

// Pure-logic tests for the Python provisioning path, gated the same way as the
// code they exercise and as `logic_tests` above: they need no shell and no
// real Python, so they run everywhere the runner does.
#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod python_choice_tests {
    use super::*;

    #[test]
    fn python_version_parses_real_outputs() {
        assert_eq!(python_version("Python 3.11.2\n"), Some((3, 11)));
        assert_eq!(python_version("Python 3.12\n"), Some((3, 12)));
        assert_eq!(python_version("Python 3\n"), Some((3, 0)));
        assert_eq!(python_version(""), None);
        assert_eq!(python_version("nope"), None);
    }

    #[test]
    fn choose_python_reuses_only_a_compatible_pip_capable_system() {
        assert_eq!(
            choose_python(Some((3, 10)), false, Some((3, 11)), true),
            PythonChoice::System((3, 11))
        );
        assert_eq!(
            choose_python(Some((3, 10)), false, Some((3, 9)), true),
            PythonChoice::Private
        );
        assert_eq!(
            choose_python(Some((3, 10)), false, Some((3, 11)), false),
            PythonChoice::Private
        );
        assert_eq!(
            choose_python(Some((3, 10)), false, None, false),
            PythonChoice::Private
        );
        assert_eq!(
            choose_python(Some((3, 10)), true, Some((3, 11)), true),
            PythonChoice::Private
        );
    }
}

// The runner tests drive `run_chain` and spawn `/bin/sh` and `/bin/echo`, so
// they run on the platforms where `run_chain` is implemented AND those shell
// tools exist: Linux and macOS. On other platforms `run_chain` is the "not
// supported" stub, so gate the tests to match. Pure-logic tests live in
// `logic_tests` above.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use config::{Deps, Source};
    use fetch::Fetched;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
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
        fn get(
            &self,
            url: &str,
            etag: Option<&str>,
            _stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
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

    /// A fetcher whose body never arrives until the run is stopped: it blocks
    /// inside `get`, polling the same stop flag the runner threads in, then
    /// returns a stop error. Simulates a stalled download that only the Stop
    /// button can cancel.
    #[derive(Clone)]
    struct BlockingFetch;

    impl Fetch for BlockingFetch {
        fn get(
            &self,
            _url: &str,
            _etag: Option<&str>,
            stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            Err("stopped".to_string())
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
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), false, false, fetch())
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
            .launch(
                slow,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();

        let second = runner.launch(
            script(&[], &["/bin/echo hi"], &[]),
            Ipv4Addr::LOCALHOST,
            data.clone(),
            false,
            false,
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
                false,
                false,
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
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), false, false, fetch())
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
            .launch(s, Ipv4Addr::LOCALHOST, data.clone(), false, false, fetch())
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
            |s| !matches!(s, Status::Running { .. } | Status::Idle),
            Duration::from_secs(10),
        );
        // A user Stop is a neutral terminal state, not a failure.
        assert_eq!(status, Status::Stopped, "{status:?}");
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

    #[test]
    fn stopping_a_stalled_download_frees_the_run_and_reports_stopped() {
        let data = scratch("cancel");
        let runner = Runner::new();
        // The exec phase is never reached: the project download blocks until
        // Stop is pressed, so this proves stop is threaded into the fetch.
        let s = script(&[], &["/bin/echo never"], &[]);
        runner
            .launch(
                s,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                BlockingFetch,
            )
            .unwrap();

        // Wait until provisioning has started (the fetch is now blocking).
        wait_until(
            &runner,
            |_| {
                runner
                    .console()
                    .snapshot()
                    .iter()
                    .any(|l| l.text == "provisioning project")
            },
            Duration::from_secs(10),
        );
        assert!(runner.active(), "the run must still hold the slot");
        runner.stop();

        let status = wait_until(
            &runner,
            |s| !matches!(s, Status::Running { .. } | Status::Idle),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Stopped, "{status:?}");
        assert!(!runner.active(), "a cancelled download must free the slot");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A fetcher that panics, to prove the worker lifecycle is panic-safe.
    #[derive(Clone)]
    struct PanicFetch;

    impl Fetch for PanicFetch {
        fn get(
            &self,
            _url: &str,
            _etag: Option<&str>,
            _stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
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
                false,
                false,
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
                false,
                false,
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
            .launch(
                s,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                HttpClient::new(),
            )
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
        let stop = Arc::new(AtomicBool::new(false));
        let Fetched::Body { bytes, .. } = client.get(build.url, None, &stop).unwrap() else {
            panic!("expected a 200 body");
        };
        assert_eq!(manifest::sha256_hex(&bytes), build.sha256);
    }

    /// A system probe with scripted answers, so the resolution logic can be
    /// tested without a real `node`/`npm` on the host.
    struct FakeSystem {
        version: Option<u32>,
        npm: bool,
    }

    impl SystemNode for FakeSystem {
        fn version(&self) -> Option<u32> {
            self.version
        }
        fn has_npm(&self) -> bool {
            self.npm
        }
    }

    /// A fetcher that records how many times it is asked for a URL and never
    /// serves a body, so a test can prove whether the private download path was
    /// entered without actually downloading anything.
    #[derive(Clone, Default)]
    struct CountingFetch {
        calls: Arc<Mutex<usize>>,
    }

    impl CountingFetch {
        fn count(&self) -> usize {
            *self.calls.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    impl Fetch for CountingFetch {
        fn get(
            &self,
            url: &str,
            _etag: Option<&str>,
            _stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
            *self.calls.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            Err(format!("no route for {url}"))
        }
    }

    fn no_stop() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn resolve_node_reuses_a_compatible_system_node_without_fetching() {
        let data = scratch("resolve-system");
        let console = Console::default();
        let fetch = CountingFetch::default();
        let system = FakeSystem {
            version: Some(24),
            npm: true,
        };
        let bin = resolve_node(20, false, &system, &data, &fetch, &no_stop(), &console).unwrap();
        // No private bin dir is prepended; the system runtime is on PATH.
        assert_eq!(bin, None);
        // The system branch must not touch the network at all.
        assert_eq!(fetch.count(), 0, "the system branch must not fetch");
        assert!(
            console
                .snapshot()
                .iter()
                .any(|l| l.stream == Stream::Status && l.text.contains("System Node v24")),
            "the chosen system runtime must be logged"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn resolve_node_provisions_the_private_runtime_when_forced() {
        let data = scratch("resolve-private");
        let console = Console::default();
        let fetch = CountingFetch::default();
        // A perfectly good system Node is present, but force_standalone wins.
        let system = FakeSystem {
            version: Some(24),
            npm: true,
        };
        let result = resolve_node(20, true, &system, &data, &fetch, &no_stop(), &console);
        // The private branch enters download/provisioning: our CountingFetch
        // serves nothing, so the provisioning fails, but the fetch was reached.
        assert!(
            result.is_err(),
            "the private branch must attempt a download"
        );
        assert_eq!(
            fetch.count(),
            1,
            "the private branch must fetch exactly once"
        );
        assert!(
            console
                .snapshot()
                .iter()
                .any(|l| l.stream == Stream::Status && l.text.contains("Private Node")),
            "the chosen private runtime must be logged"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn resolve_node_falls_back_to_private_when_no_system_node() {
        let data = scratch("resolve-fallback");
        let console = Console::default();
        let fetch = CountingFetch::default();
        // No system Node and no npm: must fall back to the private runtime.
        let system = FakeSystem {
            version: None,
            npm: false,
        };
        let result = resolve_node(20, false, &system, &data, &fetch, &no_stop(), &console);
        assert!(result.is_err(), "fallback must reach the download path");
        assert_eq!(fetch.count(), 1, "fallback must fetch the private runtime");
        let _ = std::fs::remove_dir_all(&data);
    }
}
