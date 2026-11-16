//! Runs one command phase, streaming its output and stopping its whole tree.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
const TERM_GRACE: Duration = Duration::from_secs(2);

/// Which stream a console line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
    Status,
}

/// One line shown in the console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub stream: Stream,
    pub text: String,
}

/// Shared, append-only console buffer.
#[derive(Debug, Clone, Default)]
pub struct Console(Arc<Mutex<Vec<Line>>>);

impl Console {
    pub fn push(&self, stream: Stream, text: impl Into<String>) {
        let mut lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
        lines.push(Line {
            stream,
            text: text.into(),
        });
    }

    pub fn snapshot(&self) -> Vec<Line> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// An already-rendered command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phase {
    pub argv: Vec<String>,
}

fn pump(reader: impl Read, stream: Stream, console: Console) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&buf);
                console.push(stream, text.trim_end_matches(['\n', '\r']));
            }
        }
    }
}

fn prepend_path(extra: &Path) -> Result<std::ffi::OsString, String> {
    let mut dirs = vec![extra.to_path_buf()];
    if let Some(current) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&current));
    }
    std::env::join_paths(dirs).map_err(|e| format!("invalid PATH: {e}"))
}

#[cfg(unix)]
fn signal_tree(child: &Child, signal: i32) {
    // The child leads its own group (process_group(0)), so pgid == pid.
    // Errors (e.g. the group is already gone) are expected and ignored.
    // Callers must not have reaped the leader yet, so the pid cannot be reused.
    let _ = unsafe { libc::killpg(child.id() as libc::pid_t, signal) };
}

#[cfg(not(unix))]
fn signal_tree(child: &mut Child, _signal: i32) {
    let _ = child.kill();
}

#[cfg(unix)]
const SIGTERM: i32 = libc::SIGTERM;
#[cfg(unix)]
const SIGKILL: i32 = libc::SIGKILL;
#[cfg(not(unix))]
const SIGTERM: i32 = 15;
#[cfg(not(unix))]
const SIGKILL: i32 = 9;

/// True once the leader has exited. On Unix it is left as an unreaped zombie
/// (WNOWAIT) so its pid/pgid stays reserved until the final `wait()`.
#[cfg(unix)]
fn leader_exited(child: &mut Child) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    rc != 0 || unsafe { info.si_pid() } != 0
}

#[cfg(not(unix))]
fn leader_exited(child: &mut Child) -> bool {
    !matches!(child.try_wait(), Ok(None))
}

/// SIGTERM the group, give `done` up to TERM_GRACE to become true, then
/// SIGKILL the group. The leader must not have been reaped.
fn stop_tree(child: &mut Child, done: impl Fn(&mut Child) -> bool) {
    signal_tree(child, SIGTERM);
    let deadline = Instant::now() + TERM_GRACE;
    while Instant::now() < deadline && !done(child) {
        thread::sleep(Duration::from_millis(20));
    }
    // Always follow up: a descendant that ignores SIGTERM may still hold the
    // group (and our output pipes) open.
    signal_tree(child, SIGKILL);
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    -1
}

/// Runs `phase` in `cwd`, streaming output into `console`. When `extra_path` is
/// `Some`, it is prepended to `PATH` (the provisioned runtime's bin dir); when
/// `None`, `PATH` is left untouched, so a script that declares no runtime is not
/// handed any provisioned one. When `stop` becomes true the whole process group
/// is terminated. Returns the exit code (128+signal when signalled).
pub fn run_phase(
    phase: &Phase,
    cwd: &Path,
    extra_path: Option<&Path>,
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<i32, String> {
    let (program, args) = phase.argv.split_first().ok_or("empty command")?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = extra_path {
        cmd.env("PATH", prepend_path(dir)?);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {program}: {e}"))?;

    let out = child.stdout.take().map(|r| {
        let c = console.clone();
        thread::spawn(move || pump(r, Stream::Out, c))
    });
    let err = child.stderr.take().map(|r| {
        let c = console.clone();
        thread::spawn(move || pump(r, Stream::Err, c))
    });

    let handles: Vec<_> = [out, err].into_iter().flatten().collect();
    let pumps_done = |hs: &[thread::JoinHandle<()>]| hs.iter().all(|h| h.is_finished());
    loop {
        if leader_exited(&mut child) {
            // Let the pumps drain normally; if a background process kept the
            // pipes open, tear the group down so they reach EOF.
            let deadline = Instant::now() + TERM_GRACE;
            while Instant::now() < deadline && !pumps_done(&handles) {
                thread::sleep(Duration::from_millis(10));
            }
            if !pumps_done(&handles) {
                stop_tree(&mut child, |_| pumps_done(&handles));
            }
            break;
        }
        if stop.load(Ordering::SeqCst) {
            stop_tree(&mut child, leader_exited);
            break;
        }
        thread::sleep(POLL);
    }
    // Single reap, after every signal that targets the group.
    let status = child
        .wait()
        .map_err(|e| format!("cannot wait for {program}: {e}"));
    for handle in handles {
        let _ = handle.join();
    }
    status.map(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn sh(script: &str) -> Phase {
        Phase {
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
        }
    }

    #[cfg(unix)]
    #[test]
    fn captures_output_and_returns_the_exit_code() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let code = run_phase(
            &sh("echo hi; echo oops 1>&2; exit 3"),
            &tmp,
            None,
            &stop,
            &console,
        )
        .unwrap();
        assert_eq!(code, 3);
        let lines = console.snapshot();
        assert!(
            lines
                .iter()
                .any(|l| l.stream == Stream::Out && l.text == "hi")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.stream == Stream::Err && l.text == "oops")
        );
    }

    #[test]
    fn console_push_snapshot_and_clear() {
        let console = Console::default();
        console.push(Stream::Status, "starting");
        assert_eq!(
            console.snapshot(),
            vec![Line {
                stream: Stream::Status,
                text: "starting".into()
            }]
        );
        console.clear();
        assert!(console.snapshot().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn extra_path_is_prepended_for_the_child() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let extra = Path::new("/nonexistent-extra-bin");
        run_phase(&sh("echo \"$PATH\""), &tmp, Some(extra), &stop, &console).unwrap();
        let lines = console.snapshot();
        assert!(
            lines
                .iter()
                .any(|l| l.text.starts_with("/nonexistent-extra-bin:"))
        );
    }

    #[test]
    fn spawn_failure_is_an_error() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let phase = Phase {
            argv: vec!["/definitely/not/a/binary".into()],
        };
        assert!(run_phase(&phase, &tmp, None, &stop, &console).is_err());
        let empty = Phase { argv: vec![] };
        assert!(run_phase(&empty, &tmp, None, &stop, &console).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn lingering_background_process_does_not_hang_a_normal_run() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let started = Instant::now();
        let code = run_phase(
            &sh("sleep 30 & echo started; exit 0"),
            &tmp,
            None,
            &stop,
            &console,
        )
        .unwrap();
        assert_eq!(code, 0);
        assert!(started.elapsed() < Duration::from_secs(6), "run_phase hung");
        assert!(console.snapshot().iter().any(|l| l.text == "started"));
    }

    // Liveness via /proc, so this helper and the test that uses it are Linux
    // only (macOS has no /proc). The group-kill path itself is shared Unix code.
    #[cfg(target_os = "linux")]
    fn alive(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // State is the field after the ")" closing the command name.
            Ok(stat) => !stat
                .rsplit(')')
                .next()
                .unwrap_or("")
                .trim_start()
                .starts_with('Z'),
            Err(_) => false,
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stop_kills_the_whole_process_group() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();

        let watcher = {
            let console = console.clone();
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    if let Some(line) = console.snapshot().into_iter().next() {
                        stop.store(true, Ordering::SeqCst);
                        return line.text.trim().parse::<u32>().ok();
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                None
            })
        };

        let started = Instant::now();
        let code = run_phase(&sh("sleep 30 & echo $!; wait"), &tmp, None, &stop, &console).unwrap();
        assert!(started.elapsed() < Duration::from_secs(10), "stop was slow");
        assert_ne!(code, 0);
        let pid = watcher.join().unwrap().expect("grandchild pid was printed");
        assert!(!alive(pid), "grandchild {pid} survived the stop");
    }
}
