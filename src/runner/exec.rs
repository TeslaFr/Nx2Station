//! Runs one command phase, streaming its output and stopping its whole tree.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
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

/// Prepends `extra`, in order, to the inherited `PATH`.
fn prepend_path(extra: &[PathBuf]) -> Result<std::ffi::OsString, String> {
    let mut dirs = extra.to_vec();
    if let Some(current) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&current));
    }
    std::env::join_paths(dirs).map_err(|e| format!("invalid PATH: {e}"))
}

/// Builds the command for a phase. On Windows every phase runs through
/// `cmd /C` so that `PATH`/`PATHEXT` resolve `npm.cmd` and other `.cmd`/`.bat`
/// shims (`Command::new("npm")` cannot, since CreateProcess only appends
/// `.exe`); `CREATE_NO_WINDOW` keeps a console from flashing for this GUI app.
/// On Unix the program is spawned directly.
fn build_command(program: &str, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(program).args(args);
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    }
}

#[cfg(unix)]
fn signal_tree(child: &Child, signal: i32) {
    // The child leads its own group (process_group(0)), so pgid == pid.
    // Errors (e.g. the group is already gone) are expected and ignored.
    // Callers must not have reaped the leader yet, so the pid cannot be reused.
    let _ = unsafe { libc::killpg(child.id() as libc::pid_t, signal) };
}

#[cfg(unix)]
const SIGTERM: i32 = libc::SIGTERM;
#[cfg(unix)]
const SIGKILL: i32 = libc::SIGKILL;

/// Owns a Windows job object used to terminate a phase's whole process tree.
/// Windows has no process groups or signals, so the child (and every process it
/// spawns) is assigned to a job; terminating or closing the job kills the tree.
#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    pub(super) struct Job {
        handle: HANDLE,
    }

    impl Job {
        /// Create an anonymous job marked KILL_ON_JOB_CLOSE, so closing the last
        /// handle also kills every process still assigned to it.
        pub(super) fn create() -> Result<Self, String> {
            // SAFETY: a standard Win32 call; null attributes/name request an
            // anonymous job with default security.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(format!(
                    "CreateJobObjectW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let job = Job { handle };
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = Default::default();
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `info` is a valid, correctly sized extended-limit struct
            // that outlives the call.
            let ok = unsafe {
                SetInformationJobObject(
                    job.handle,
                    JobObjectExtendedLimitInformation,
                    std::ptr::addr_of!(info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(format!(
                    "SetInformationJobObject failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(job)
        }

        /// Assign `child` to the job right after spawn. Nested jobs are allowed
        /// on Windows 8+, so this succeeds even if the child is already in a job.
        pub(super) fn assign(&self, child: &Child) -> Result<(), String> {
            let process: HANDLE = child.as_raw_handle() as HANDLE;
            // SAFETY: both handles are valid; the child was just spawned.
            let ok = unsafe { AssignProcessToJobObject(self.handle, process) };
            if ok == 0 {
                return Err(format!(
                    "AssignProcessToJobObject failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(())
        }

        /// Terminate every process in the job with exit code 1. This also frees
        /// any output pipes a lingering descendant was holding open.
        pub(super) fn terminate(&self) {
            // SAFETY: the job handle is valid for the lifetime of `self`.
            let _ = unsafe { TerminateJobObject(self.handle, 1) };
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // Closing the last handle to a KILL_ON_JOB_CLOSE job also kills any
            // process still assigned to it.
            // SAFETY: `handle` came from CreateJobObjectW and is closed once.
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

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
#[cfg(unix)]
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

/// Runs `phase` in `cwd`, streaming output into `console`. Each dir of
/// `extra_path` is prepended, in order, to `PATH` (the provisioned runtimes'
/// bin dirs); an empty slice leaves `PATH` untouched, so a script that declares
/// no runtime is not handed any provisioned one. When `stop` becomes true the
/// whole process tree is terminated (the process group on Unix, a job object
/// on Windows). Returns the exit code (128+signal when signalled on Unix).
pub fn run_phase(
    phase: &Phase,
    cwd: &Path,
    extra_path: &[PathBuf],
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<i32, String> {
    let (program, args) = phase.argv.split_first().ok_or("empty command")?;
    let mut cmd = build_command(program, args);
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !extra_path.is_empty() {
        cmd.env("PATH", prepend_path(extra_path)?);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    // On Windows the job must exist before spawn so the child can be assigned
    // the instant it exists; closing it on any early return kills the tree.
    #[cfg(windows)]
    let job = job::Job::create()?;

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {program}: {e}"))?;

    // Place the child (and thus every process it spawns) under the job at once.
    // If assignment fails the child is spawned but not in the job, so the job's
    // KILL_ON_JOB_CLOSE cannot reap it: kill it directly before bailing out.
    #[cfg(windows)]
    if let Err(e) = job.assign(&child) {
        let _ = child.kill();
        return Err(e);
    }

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
            // pipes open, tear the tree down so they reach EOF.
            let deadline = Instant::now() + TERM_GRACE;
            while Instant::now() < deadline && !pumps_done(&handles) {
                thread::sleep(Duration::from_millis(10));
            }
            if !pumps_done(&handles) {
                #[cfg(unix)]
                stop_tree(&mut child, |_| pumps_done(&handles));
                #[cfg(windows)]
                job.terminate();
            }
            break;
        }
        if stop.load(Ordering::SeqCst) {
            #[cfg(unix)]
            stop_tree(&mut child, leader_exited);
            #[cfg(windows)]
            job.terminate();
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
            &[],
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
        let dirs = vec![
            PathBuf::from("/nonexistent-extra-bin"),
            PathBuf::from("/nonexistent-extra-bin-2"),
        ];
        run_phase(&sh("echo \"$PATH\""), &tmp, &dirs, &stop, &console).unwrap();
        // The child inherits our environment, so its PATH must be dir1, then
        // dir2, then our own PATH, in that order.
        let inherited = std::env::var("PATH").unwrap_or_default();
        let expected = format!("/nonexistent-extra-bin:/nonexistent-extra-bin-2:{inherited}");
        let lines = console.snapshot();
        assert!(
            lines.iter().any(|l| l.text == expected),
            "child PATH must start with dir1, then dir2, then the inherited rest"
        );
    }

    #[test]
    fn an_empty_command_is_an_error() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let empty = Phase { argv: vec![] };
        assert!(run_phase(&empty, &tmp, &[], &stop, &console).is_err());
    }

    // On Unix a missing program fails to spawn (an error). On Windows the phase
    // runs through `cmd /C`, which spawns fine and then exits non-zero when the
    // command is not found, so this is a failing exit code, not a spawn error;
    // that path is covered by the chain's "command failed" handling instead.
    #[cfg(unix)]
    #[test]
    fn spawning_a_missing_binary_is_an_error() {
        let console = Console::default();
        let stop = Arc::new(AtomicBool::new(false));
        let tmp = std::env::temp_dir();
        let phase = Phase {
            argv: vec!["/definitely/not/a/binary".into()],
        };
        assert!(run_phase(&phase, &tmp, &[], &stop, &console).is_err());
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
            &[],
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
        let code = run_phase(&sh("sleep 30 & echo $!; wait"), &tmp, &[], &stop, &console).unwrap();
        assert!(started.elapsed() < Duration::from_secs(10), "stop was slow");
        assert_ne!(code, 0);
        let pid = watcher.join().unwrap().expect("grandchild pid was printed");
        assert!(!alive(pid), "grandchild {pid} survived the stop");
    }
}
