pub mod archive;
pub mod command;
pub mod config;
pub mod exec;
pub mod fetch;
pub mod manifest;
pub mod markdown;
pub mod project;
pub mod runtime;
pub mod venv;

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use config::{CmdSpec, Script, ScriptCommand, script_label};
use exec::{Console, Stream};
use fetch::Fetch;

/// Lifecycle of a single run, observable from the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    /// The run's display label: `script_label`'s "Script - Command" for a
    /// named command, the script's name alone for a flat script.
    Running {
        script: String,
        ip: Ipv4Addr,
    },
    /// A gate or instruction page is waiting for confirmation to continue.
    Waiting {
        message: String,
        token: u64,
        /// The rendered markdown for a page; gates carry no page payload.
        page: Option<String>,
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

#[derive(Default)]
struct ConfirmState {
    expected: Option<u64>,
    confirmed: Option<u64>,
}

/// Drives one script run at a time on a background thread, exposing its live
/// console and status. The background holds no state the UI cannot re-read.
pub struct Runner {
    console: Console,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    confirm: Arc<(Mutex<ConfirmState>, Condvar)>,
    next_gate_token: Arc<AtomicU64>,
    active: Arc<AtomicBool>,
}

impl Default for Runner {
    fn default() -> Self {
        Runner {
            console: Console::default(),
            stop: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(Status::Idle)),
            confirm: Arc::new((Mutex::new(ConfirmState::default()), Condvar::new())),
            next_gate_token: Arc::new(AtomicU64::new(0)),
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
        self.confirm.1.notify_all();
    }

    /// Confirm only the gate whose published token is waiting now. A stale or
    /// unmatched token neither records a confirmation nor wakes the gate.
    pub fn confirm(&self, token: u64) {
        let (state, wake) = &*self.confirm;
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        let waiting = matches!(
            &*self.status.lock().unwrap_or_else(|e| e.into_inner()),
            Status::Waiting { token: current, .. } if *current == token
        );
        if waiting && state.expected == Some(token) {
            state.confirmed = Some(token);
            wake.notify_all();
        }
    }

    /// True while a run is in progress; a fresh launch would be refused.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Start running one `command` of `script` against `ip` on a background
    /// thread. `command` names the command to run: `None` selects the
    /// implicit command a flat script carries, and on a script written with
    /// `commands:` - whose commands are all named - it falls back to the
    /// FIRST command; the UIs never send None for such scripts, so the
    /// fallback is defense in depth, not a user-reachable path. A name the
    /// script does not define fails the run at once. Refuses a second run
    /// while one is already active. With `update` true the project tree is
    /// conditionally refreshed (ETag) before the phases run. With
    /// `force_standalone` true the private, downloaded runtime is always
    /// used; otherwise a compatible system runtime is reused when present.
    #[allow(clippy::too_many_arguments)]
    pub fn launch<F: Fetch + Send + 'static>(
        &self,
        script: Script,
        command: Option<String>,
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
        // Resolve before anything runs: the Running label needs the chosen
        // command, and an unknown name fails the run before a single byte
        // is downloaded or provisioned.
        let chosen = match resolve_command(&script, command.as_deref()) {
            Ok(chosen) => chosen,
            Err(message) => {
                self.active.store(false, Ordering::SeqCst);
                self.console
                    .push(Stream::Status, format!("error: {message}"));
                self.set_status(Status::Failed { message });
                return Ok(());
            }
        };
        self.set_status(Status::Running {
            script: script_label(&script, chosen),
            ip,
        });
        let chosen = chosen.clone();

        let console = self.console.clone();
        let stop = Arc::clone(&self.stop);
        let status = Arc::clone(&self.status);
        let confirm = Arc::clone(&self.confirm);
        let next_gate_token = Arc::clone(&self.next_gate_token);
        let active = Arc::clone(&self.active);
        thread::spawn(move || {
            // The guard makes the lifecycle panic-safe: if `run_chain` (or
            // anything it calls) panics, the thread unwinds without setting a
            // terminal status, and the guard's drop records `Failed` and clears
            // `active` so `status()` never stays `Running` and later launches
            // are not refused forever.
            let mut guard = FinishGuard {
                status: Arc::clone(&status),
                active,
                finished: false,
            };
            let outcome = run_chain(
                &script,
                &chosen,
                ip,
                &data_dir,
                &fetch,
                &stop,
                &console,
                &status,
                &confirm,
                &next_gate_token,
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

/// The command a run targets. `None` selects the implicit command a flat
/// script carries (its only entry) and, on a script written with
/// `commands:`, the first named one; the UIs never send None for such
/// scripts, so the fallback is defense in depth. `Some` must name one of
/// the script's commands, or the run fails before anything is provisioned.
fn resolve_command<'a>(
    script: &'a Script,
    command: Option<&str>,
) -> Result<&'a ScriptCommand, String> {
    match command {
        Some(name) => script
            .commands
            .iter()
            .find(|entry| entry.name.as_deref() == Some(name))
            .ok_or_else(|| format!("unknown command '{name}'")),
        None => script
            .commands
            .first()
            .ok_or_else(|| "the script defines no command".to_string()),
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

/// Provision the pinned private Python build for `minimum`, returning the
/// interpreter venvs are created with and its bin dir. Shared by
/// `resolve_python`'s private branch and the chain's venv fallback, so the
/// pinned build's minimum check exists in exactly one place: the run is
/// refused, with nothing downloaded, when the pinned build is too old.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn private_python(
    minimum: (u32, u32),
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<(venv::Interpreter, PathBuf), String> {
    let target = manifest::current_target().ok_or("no pinned Python build for this platform")?;
    let build = manifest::python_build(target).ok_or("no pinned Python build for this platform")?;
    let pinned = python_version_tuple(build.version)
        .ok_or_else(|| format!("cannot parse bundled Python version {}", build.version))?;
    if !manifest::satisfies_python(pinned, Some(minimum)) {
        return Err(format!(
            "script needs Python >= {}.{}, but the bundled runtime is {}",
            minimum.0, minimum.1, build.version
        ));
    }
    if stopped(stop) {
        return Err("stopped".to_string());
    }
    // The status line shows the plain version; the interpreter label keeps
    // the full pinned one, so two builds of the same X.Y never share a venv.
    let display = build.version.split('+').next().unwrap_or(build.version);
    console.push(
        Stream::Status,
        format!("Python prive {display} / Private Python {display}"),
    );
    let bin = runtime::ensure_python(data_dir, target, fetch, stop)?;
    Ok((
        venv::Interpreter {
            label: format!("private:{}", build.version),
            exe: bin.join(runtime::PYTHON_EXE).into_os_string(),
        },
        bin,
    ))
}

/// Resolve the Python runtime for a script that declares `minimum`.
/// Returns the interpreter the venv is created with, plus the private bin
/// dir to prepend to PATH when the private runtime is used, or `None` when
/// a compatible, pip-capable system Python is reused (it is already on
/// PATH). The chosen runtime is logged to the console. Only the private
/// branch downloads.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn resolve_python(
    minimum: (u32, u32),
    force_standalone: bool,
    system: &dyn SystemPython,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
) -> Result<(venv::Interpreter, Option<PathBuf>), String> {
    let choice = choose_python(
        Some(minimum),
        force_standalone,
        system.version(),
        system.has_pip(),
    );
    match choice {
        PythonChoice::System((major, minor)) => {
            console.push(
                Stream::Status,
                format!("Python systeme {major}.{minor} / System Python {major}.{minor}"),
            );
            // The probe answered for this candidate moments ago; if it
            // stopped answering in between, fail rather than guess a name.
            let program = system
                .program()
                .ok_or_else(|| "no usable system Python program".to_string())?;
            Ok((
                venv::Interpreter {
                    label: format!("system:{major}.{minor}"),
                    exe: program.into(),
                },
                None,
            ))
        }
        PythonChoice::Private => {
            let (interpreter, bin) = private_python(minimum, data_dir, fetch, stop, console)?;
            Ok((interpreter, Some(bin)))
        }
    }
}

/// Parse the (major, minor) version out of a `Python X.Y.Z` version-banner
/// line. The prefix is matched case-insensitively and the first two dotted
/// numbers are taken (`Python 3` parses as `(3, 0)`). Returns `None` when the
/// text does not look like a Python version banner. Only used by the Python
/// provisioning path, on the platforms the runner supports.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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

/// Parse the (major, minor) version out of a pinned Python build version
/// string, e.g. `3.12.16+20261110` -> `(3, 12)`. The build metadata after
/// `+` is ignored, so a plain `3.12.16` parses the same way. Returns `None`
/// when the text does not start with two dotted numbers. Only used by the
/// Python provisioning path, on the platforms the runner supports.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn python_version_tuple(version: &str) -> Option<(u32, u32)> {
    let base = version.split('+').next()?;
    let mut numbers = base.split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?.parse().ok()?;
    Some((major, minor))
}

/// Which Python runtime a run should use.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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

/// The real probe: resolves ONE pip-capable system interpreter and reports
/// on it, so `version`, `has_pip` and `program` can never disagree about
/// which interpreter answered. On Unix `python3` is tried first, falling
/// back to `python`; on Windows there is only `python`. A candidate counts
/// only when its `--version` AND `-m pip --version` both succeed, so a
/// venv is only ever attempted with a pip-capable interpreter; a host
/// without any such candidate reports no version and no pip, which routes
/// the run to the private build.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct HostPython;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl HostPython {
    /// The candidate interpreter names, in probe order. On Windows there is
    /// only `python` (no `python3.exe` shim on a stock install); on Unix
    /// `python3` is preferred, falling back to `python`.
    fn candidates() -> &'static [&'static str] {
        if cfg!(windows) {
            &["python"]
        } else {
            &["python3", "python"]
        }
    }

    /// The first candidate whose `--version` and `-m pip --version` both
    /// answer successfully: the single interpreter every probe reports on.
    fn pip_capable() -> Option<&'static str> {
        Self::candidates().iter().copied().find(|program| {
            probe_tool(program, &["--version"]).is_some_and(|o| o.status.success())
                && probe_tool(program, &["-m", "pip", "--version"])
                    .is_some_and(|o| o.status.success())
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl SystemPython for HostPython {
    fn version(&self) -> Option<(u32, u32)> {
        let program = Self::pip_capable()?;
        let output = probe_tool(program, &["--version"])?;
        if !output.status.success() {
            return None;
        }
        python_version(String::from_utf8_lossy(&output.stdout).trim())
    }
    fn has_pip(&self) -> bool {
        Self::pip_capable().is_some()
    }
    fn program(&self) -> Option<String> {
        Self::pip_capable().map(str::to_string)
    }
}

/// Decide which Python runtime to use. Pure, so it is exhaustively
/// unit-tested. `minimum` is the script's minimum (major, minor) version (if
/// any); `system` is the system Python's version (if present) and `pip`
/// whether system pip works. A system Python is reused only when
/// `force_standalone` is off, the Python is present and new enough, and pip
/// works too; otherwise the private runtime is chosen.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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

/// Run the whole chain for `command`: provision the runtimes the script
/// needs (Node and Python), provision the project and, for a Python
/// script, its venv, then run the command's `pre`, `exec` and `post`
/// phases in order. Returns the final exit code on success, or an error
/// message describing the failure.
///
/// Supported on Linux, macOS and Windows. On any other platform the runner
/// refuses to download and execute third-party code, running nothing.
#[allow(clippy::too_many_arguments)]
fn run_chain(
    script: &Script,
    command: &ScriptCommand,
    ip: Ipv4Addr,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
    status: &Arc<Mutex<Status>>,
    confirm: &Arc<(Mutex<ConfirmState>, Condvar)>,
    next_gate_token: &AtomicU64,
    update: bool,
    force_standalone: bool,
) -> Result<i32, String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        run_chain_supported(
            script,
            command,
            ip,
            data_dir,
            fetch,
            stop,
            console,
            status,
            confirm,
            next_gate_token,
            update,
            force_standalone,
            &HostPython,
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (
            script,
            command,
            ip,
            data_dir,
            fetch,
            stop,
            console,
            status,
            confirm,
            next_gate_token,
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
    command: &ScriptCommand,
    ip: Ipv4Addr,
    data_dir: &Path,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    console: &Console,
    status: &Arc<Mutex<Status>>,
    confirm: &Arc<(Mutex<ConfirmState>, Condvar)>,
    next_gate_token: &AtomicU64,
    update: bool,
    force_standalone: bool,
    system_python: &dyn SystemPython,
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

    // 1b. Python runtime, only when the script asks for it. Either a
    // compatible, pip-capable system Python is reused (nothing prepended;
    // the venv below is created from it) or the private one is provisioned
    // and its bin dir is returned for PATH. Resolving before the project
    // means a refusal costs no download at all. The minimum travels with
    // the result: the venv fallback below re-checks it against the private
    // build.
    let python = match script.deps.python {
        Some(minimum) => {
            let (interpreter, bin) = resolve_python(
                minimum,
                force_standalone,
                system_python,
                data_dir,
                fetch,
                stop,
                console,
            )?;
            Some((interpreter, bin, minimum))
        }
        None => None,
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

    // 2b. The per-project venv, from the resolved interpreter: created
    // fresh (or reused when a previous run used the same one). A system
    // interpreter whose creation fails (Debian's python3 without the
    // python3-venv package, for example) falls back to the private build,
    // which re-checks the minimum; a private interpreter's failure is the
    // run's error.
    let mut python_bin: Option<PathBuf> = None;
    let mut venv_bin: Option<PathBuf> = None;
    if let Some((interpreter, bin, minimum)) = python {
        python_bin = bin.clone();
        let created = match venv::ensure_venv(data_dir, &script.id, &interpreter, stop) {
            Ok(created) => created,
            Err(error) => match bin {
                // The private build itself could not create the venv: no
                // further fallback.
                Some(_) => return Err(error),
                // The system one could not: provision the private build and
                // create the venv with it instead.
                None => {
                    console.push(
                        Stream::Status,
                        "Python systeme inapte au venv, repli sur le runtime prive / System Python cannot create a venv, falling back",
                    );
                    let (private_interpreter, private_bin) =
                        private_python(minimum, data_dir, fetch, stop, console)?;
                    python_bin = Some(private_bin);
                    venv::ensure_venv(data_dir, &script.id, &private_interpreter, stop)?
                }
            },
        };
        venv_bin = Some(created);
    }
    if stopped(stop) {
        return Err("stopped".to_string());
    }

    // 3. Phases of the chosen command. Each line's PATH starts with the venv
    // bin (when a Python was resolved), then the private Python bin and the
    // private Node bin (whichever were provisioned). A runtime-less script
    // gets NO provisioned runtime and no PATH changes; each line's cwd is
    // the project dir, or the subdir its own `dir` (failing that, the
    // command's) names.
    let extra_paths: Vec<PathBuf> = venv_bin
        .into_iter()
        .chain(python_bin)
        .chain(node_bin)
        .collect();
    let mut last = 0;
    let mut previous_command = 0..0;
    const POLL: std::time::Duration = std::time::Duration::from_millis(50);
    for (label, steps) in [
        ("pre", &command.pre),
        ("exec", &command.exec),
        ("post", &command.post),
    ] {
        for spec in steps {
            if stopped(stop) {
                return Err("stopped".to_string());
            }
            let (command_line, line_dir) = match spec {
                CmdSpec::Line(command_line) => (command_line.as_str(), None),
                CmdSpec::WithDir { cmd, dir } => (cmd.as_str(), dir.as_deref()),
                CmdSpec::Gate(gate) => {
                    let ip_text = ip.to_string();
                    let confirm_text = gate
                        .confirm
                        .as_ref()
                        .map(|text| text.replace("{IP}", &ip_text));
                    let expected = gate
                        .expect
                        .as_ref()
                        .map(|text| text.replace("{IP}", &ip_text));
                    let error = gate
                        .error
                        .as_ref()
                        .map(|text| text.replace("{IP}", &ip_text));
                    let lines = console.snapshot();
                    // A mid-run console clear invalidates the span; its output
                    // is now absent, so the gate takes its normal miss path.
                    let previous_lines = lines.get(previous_command.clone()).unwrap_or(&[]);
                    let expected_seen = expected.as_ref().is_some_and(|expected| {
                        previous_lines.iter().any(|line| {
                            matches!(line.stream, Stream::Out | Stream::Err)
                                && line.text.contains(expected)
                        })
                    });
                    if expected_seen {
                        console.push(
                            Stream::Status,
                            "attendu vu, suite / expected output seen, continuing",
                        );
                        continue;
                    }
                    if let Some(message) = confirm_text {
                        let token = next_gate_token.fetch_add(1, Ordering::SeqCst) + 1;
                        let (confirmation, wake) = &**confirm;
                        let mut confirmation =
                            confirmation.lock().unwrap_or_else(|e| e.into_inner());
                        confirmation.expected = Some(token);
                        if expected.is_some() {
                            console.push(
                                Stream::Status,
                                "attendu non vu, confirmation requise / expected output not seen, confirmation required",
                            );
                        }
                        console.push(Stream::Status, message.clone());
                        *status.lock().unwrap_or_else(|e| e.into_inner()) = Status::Waiting {
                            message,
                            token,
                            page: None,
                        };
                        loop {
                            if stopped(stop) {
                                confirmation.expected = None;
                                confirmation.confirmed = None;
                                return Err("stopped".to_string());
                            }
                            if confirmation.confirmed == Some(token) {
                                confirmation.expected = None;
                                confirmation.confirmed = None;
                                break;
                            }
                            let (next, _) = wake
                                .wait_timeout(confirmation, POLL)
                                .unwrap_or_else(|e| e.into_inner());
                            confirmation = next;
                        }
                        drop(confirmation);
                        if stopped(stop) {
                            return Err("stopped".to_string());
                        }
                        *status.lock().unwrap_or_else(|e| e.into_inner()) = Status::Running {
                            script: script_label(script, command),
                            ip,
                        };
                        continue;
                    }
                    return Err(error.expect("gate validation requires an error"));
                }
                CmdSpec::Page(page) => {
                    let rendered = page.text.replace("{IP}", &ip.to_string());
                    let document = markdown::parse(&rendered);
                    let message = document
                        .first_heading()
                        .unwrap_or("page d'instructions / instruction page shown")
                        .to_string();
                    let token = next_gate_token.fetch_add(1, Ordering::SeqCst) + 1;
                    let (confirmation, wake) = &**confirm;
                    let mut confirmation = confirmation.lock().unwrap_or_else(|e| e.into_inner());
                    confirmation.expected = Some(token);
                    console.push(Stream::Status, message.clone());
                    *status.lock().unwrap_or_else(|e| e.into_inner()) = Status::Waiting {
                        message,
                        token,
                        page: Some(rendered),
                    };
                    loop {
                        if stopped(stop) {
                            confirmation.expected = None;
                            confirmation.confirmed = None;
                            return Err("stopped".to_string());
                        }
                        if confirmation.confirmed == Some(token) {
                            confirmation.expected = None;
                            confirmation.confirmed = None;
                            break;
                        }
                        let (next, _) = wake
                            .wait_timeout(confirmation, POLL)
                            .unwrap_or_else(|e| e.into_inner());
                        confirmation = next;
                    }
                    drop(confirmation);
                    if stopped(stop) {
                        return Err("stopped".to_string());
                    }
                    *status.lock().unwrap_or_else(|e| e.into_inner()) = Status::Running {
                        script: script_label(script, command),
                        ip,
                    };
                    continue;
                }
            };
            let argv = command::render(command_line, ip)?;
            let command_start = console.snapshot().len();
            console.push(Stream::Status, format!("$ {command_line}"));
            // A line's own dir wins over the command's; neither means the
            // project root. Load-time validation keeps the join inside the
            // project tree.
            let cwd = project_dir.join(line_dir.or(command.dir.as_deref()).unwrap_or_default());
            let phase = exec::Phase { argv };
            let code = exec::run_phase(&phase, &cwd, &extra_paths, stop, console)?;
            let command_end = console.snapshot().len();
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
            previous_command = command_start..command_end;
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

    #[test]
    fn python_version_tuple_parses_pinned_and_plain_versions() {
        // The pinned build version carries a +date suffix; the plain
        // release form must parse the same way.
        assert_eq!(python_version_tuple("3.12.16+20261110"), Some((3, 12)));
        assert_eq!(python_version_tuple("3.12.16"), Some((3, 12)));
        assert_eq!(python_version_tuple("junk"), None);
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
    use config::{CmdSpec, Deps, Gate, Page, ScriptCommand, Source};
    use fetch::Fetched;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Arc, Condvar, Mutex};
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
        let line = |steps: &[&str]| {
            steps
                .iter()
                .map(|step| CmdSpec::Line(step.to_string()))
                .collect()
        };
        Script {
            id: "runner-test".to_string(),
            name: "Runner Test".to_string(),
            source: Source::Zip { url: URL.into() },
            deps: Deps::default(),
            commands: vec![ScriptCommand {
                name: None,
                dir: None,
                pre: line(pre),
                exec: line(exec),
                post: line(post),
            }],
            visible: true,
        }
    }

    fn command(exec: Vec<CmdSpec>) -> ScriptCommand {
        ScriptCommand {
            name: None,
            dir: None,
            pre: vec![],
            exec,
            post: vec![],
        }
    }

    fn gate_script(steps: Vec<CmdSpec>) -> Script {
        let mut script = script(&[], &[], &[]);
        script.commands = vec![command(steps)];
        script
    }

    fn wait_gate(confirm: Option<&str>, expect: Option<&str>, error: Option<&str>) -> CmdSpec {
        CmdSpec::Gate(Gate {
            confirm: confirm.map(str::to_string),
            expect: expect.map(str::to_string),
            error: error.map(str::to_string),
        })
    }

    fn page(text: &str) -> CmdSpec {
        CmdSpec::Page(Page {
            text: text.to_string(),
        })
    }

    /// One named command echoing `<marker>-PRE/EXEC/POST`, so the console
    /// proves exactly which command's phases ran.
    fn named(name: &str, marker: &str) -> ScriptCommand {
        let line = |phase: &str| CmdSpec::Line(format!("/bin/echo {marker}-{phase}"));
        ScriptCommand {
            name: Some(name.to_string()),
            dir: None,
            pre: vec![line("PRE")],
            exec: vec![line("EXEC")],
            post: vec![line("POST")],
        }
    }

    /// A script carrying two named commands, Alpha and Beta.
    fn two_commands() -> Script {
        Script {
            id: "runner-test".to_string(),
            name: "Runner Test".to_string(),
            source: Source::Zip { url: URL.into() },
            deps: Deps::default(),
            commands: vec![named("Alpha", "A"), named("Beta", "B")],
            visible: true,
        }
    }

    fn fetch() -> FakeFetch {
        let mut routes = HashMap::new();
        routes.insert(URL.to_string(), fake_zip());
        FakeFetch::new(routes)
    }

    fn launch_steps(runner: &Runner, data: &Path, steps: Vec<CmdSpec>) {
        runner
            .launch(
                gate_script(steps),
                None,
                Ipv4Addr::LOCALHOST,
                data.to_path_buf(),
                false,
                false,
                fetch(),
            )
            .unwrap();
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
    fn a_gate_passes_when_the_previous_line_printed_the_expected_text() {
        let data = scratch("gate-expected-stdout");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/echo You just Civ Sevened".into()),
                wait_gate(None, Some("You just Civ Sevened"), Some("boom")),
                CmdSpec::Line("/bin/echo done".into()),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let lines = runner.console().snapshot();
        assert!(
            lines.iter().any(|line| line.stream == Stream::Status
                && line.text == "attendu vu, suite / expected output seen, continuing"),
            "the successful gate must be logged: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "done"),
            "the command after the gate must run: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_gate_finds_the_expected_text_on_stderr() {
        let data = scratch("gate-expected-stderr");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c 'echo You just Civ Sevened 1>&2'".into()),
                wait_gate(None, Some("You just Civ Sevened"), Some("boom")),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_gate_fails_with_the_defined_error_when_the_text_is_missing() {
        let data = scratch("gate-missing-error");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c ':'".into()),
                wait_gate(None, Some("You just Civ Sevened"), Some("boom")),
                CmdSpec::Line("/bin/echo never".into()),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(
            status,
            Status::Failed {
                message: "boom".to_string()
            }
        );
        let lines = runner.console().snapshot();
        assert!(
            !lines.iter().any(|line| line.text.contains("never")),
            "a failed gate must skip the remaining commands: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_gate_scans_only_the_previous_line() {
        let data = scratch("gate-previous-line");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/echo MARK".into()),
                CmdSpec::Line("/bin/echo x".into()),
                wait_gate(None, Some("MARK"), Some("boom")),
                CmdSpec::Line("/bin/echo never".into()),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(
            status,
            Status::Failed {
                message: "boom".to_string()
            }
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn clearing_the_console_mid_command_makes_a_gate_miss() {
        let data = scratch("gate-console-clear");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c 'echo MARK; sleep 0.5'".into()),
                wait_gate(None, Some("MARK"), Some("boom")),
                CmdSpec::Line("/bin/echo never".into()),
            ],
        );
        wait_until(
            &runner,
            |_| {
                runner
                    .console()
                    .snapshot()
                    .iter()
                    .any(|line| line.stream == Stream::Out && line.text == "MARK")
            },
            Duration::from_secs(10),
        );

        // The shell is still sleeping, so this clear shrinks the console before
        // the command's ending span index is captured.
        runner.console().clear();
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(
            status,
            Status::Failed {
                message: "boom".to_string()
            }
        );
        let lines = runner.console().snapshot();
        assert!(
            !lines.iter().any(|line| line.text.contains("never")),
            "a cleared console must take the normal gate miss path: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_hybrid_gate_prompts_when_the_text_is_missing_and_confirm_resumes() {
        let data = scratch("gate-hybrid-confirm");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c ':'".into()),
                wait_gate(
                    Some("Wait for it"),
                    Some("You just Civ Sevened"),
                    Some("boom"),
                ),
                CmdSpec::Line("/bin/sh -c 'sleep 0.3'".into()),
                CmdSpec::Line("/bin/echo done".into()),
            ],
        );

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. }
                        | Status::Done { .. }
                        | Status::Stopped
                        | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting { message, token, .. } => {
                assert_eq!(message, "Wait for it");
                token
            }
            other => panic!("the gate must wait for confirmation: {other:?}"),
        };
        assert!(runner.active(), "a waiting gate keeps the run active");

        runner.confirm(token);
        let running = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Running { .. }
                        | Status::Done { .. }
                        | Status::Stopped
                        | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        assert_eq!(
            running,
            Status::Running {
                script: "Runner Test".to_string(),
                ip: Ipv4Addr::LOCALHOST,
            }
        );
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let lines = runner.console().snapshot();
        assert!(
            lines.iter().any(|line| line.stream == Stream::Status
                && line.text
                    == "attendu non vu, confirmation requise / expected output not seen, confirmation required"),
            "the missed expectation must be logged: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.stream == Stream::Status && line.text == "Wait for it"),
            "the confirm text must be logged verbatim: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "done"),
            "confirming must resume the chain: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn stopping_while_a_gate_waits_ends_the_run_stopped() {
        let data = scratch("gate-stop");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c ':'".into()),
                wait_gate(Some("Wait for it"), None, None),
                CmdSpec::Line("/bin/echo never".into()),
            ],
        );
        let waiting = wait_until(
            &runner,
            |status| matches!(status, Status::Waiting { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert!(
            matches!(&waiting, Status::Waiting { message, .. } if message == "Wait for it"),
            "the gate must wait before Stop: {waiting:?}"
        );

        runner.stop();
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Stopped | Status::Failed { .. }) && !runner.active(),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Stopped);
        assert!(!runner.active());
        assert!(
            !runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.text.contains("never")),
            "stopping a gate must skip the remaining commands"
        );

        runner
            .launch(
                script(&[], &["/bin/echo restarted"], &[]),
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_delayed_duplicate_confirm_cannot_release_the_next_gate() {
        let data = scratch("gate-delayed-duplicate");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/echo before-gates".into()),
                wait_gate(Some("Gate one"), None, None),
                CmdSpec::Line("/bin/echo between-gates".into()),
                wait_gate(Some("Gate two"), None, None),
                CmdSpec::Line("/bin/echo final-command-output".into()),
            ],
        );

        let first = wait_until(
            &runner,
            |status| matches!(status, Status::Waiting { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        let first_token = match first {
            Status::Waiting { message, token, .. } => {
                assert_eq!(message, "Gate one");
                token
            }
            other => panic!("the first gate must wait: {other:?}"),
        };
        runner.confirm(first_token);
        let second = wait_until(
            &runner,
            |status| {
                matches!(status, Status::Waiting { message, .. } if message == "Gate two")
                    || matches!(status, Status::Failed { .. })
            },
            Duration::from_secs(10),
        );
        let second_token = match second {
            Status::Waiting { message, token, .. } => {
                assert_eq!(message, "Gate two");
                token
            }
            other => panic!("the second gate must wait: {other:?}"),
        };
        assert_ne!(second_token, first_token, "each gate needs a new token");

        // A delayed duplicate of the first click arrives after gate two opened.
        runner.confirm(first_token);
        for _ in 0..20 {
            let status = runner.status();
            assert!(
                matches!(&status, Status::Waiting { message, token, .. } if message == "Gate two" && *token == second_token),
                "the stale duplicate released gate two: {status:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }

        runner.confirm(second_token);
        let status = wait_until(
            &runner,
            |status| {
                matches!(status, Status::Done { .. } | Status::Failed { .. }) && !runner.active()
            },
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        assert!(
            runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "final-command-output"),
            "the real second confirmation must run the final command"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_stray_confirm_never_passes_a_later_gate() {
        let data = scratch("gate-stray-confirm");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c 'sleep 0.5'".into()),
                wait_gate(Some("Wait for it"), None, None),
                CmdSpec::Line("/bin/echo done".into()),
            ],
        );
        runner.confirm(1);

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. } | Status::Done { .. } | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting { message, token, .. } => {
                assert_eq!(message, "Wait for it");
                token
            }
            other => panic!("a pre-entry stray confirm must be a no-op: {other:?}"),
        };

        runner.confirm(token);
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        assert!(
            runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "done"),
            "a real confirm must resume the chain"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn gate_texts_get_the_ip_substituted() {
        let data = scratch("gate-render-ip");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/echo 127.0.0.1".into()),
                wait_gate(None, Some("{IP}"), Some("boom")),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_gate_never_runs_after_a_failed_command() {
        let data = scratch("gate-after-failure");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                CmdSpec::Line("/bin/sh -c 'exit 3'".into()),
                wait_gate(None, Some("x"), Some("boom")),
            ],
        );

        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(
            status,
            Status::Failed {
                message: "exec command failed (exit 3): /bin/sh -c 'exit 3'".to_string()
            }
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_page_holds_the_chain_for_a_confirmation() {
        let data = scratch("page-confirm");
        let runner = Runner::new();
        let markdown = "# Read me\n\nFollow the steps.";
        launch_steps(
            &runner,
            &data,
            vec![page(markdown), CmdSpec::Line("/bin/echo done".into())],
        );

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. }
                        | Status::Done { .. }
                        | Status::Stopped
                        | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting {
                message,
                token,
                page,
            } => {
                assert_eq!(message, "Read me");
                assert_eq!(page.as_deref(), Some(markdown));
                token
            }
            other => panic!("the page must wait for confirmation: {other:?}"),
        };
        assert!(runner.active(), "a waiting page keeps the run active");
        thread::sleep(Duration::from_millis(100));
        assert!(
            matches!(runner.status(), Status::Waiting { token: current, .. } if current == token),
            "a page must not auto-continue"
        );
        assert!(
            !runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "done"),
            "the next command must wait for confirmation"
        );

        runner.confirm(token);
        let status = wait_until(
            &runner,
            |status| {
                matches!(status, Status::Done { .. } | Status::Failed { .. }) && !runner.active()
            },
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let lines = runner.console().snapshot();
        assert!(
            lines
                .iter()
                .any(|line| line.stream == Stream::Status && line.text == "Read me"),
            "the page one-liner must be logged: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "done"),
            "confirming must resume the chain: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_page_without_a_heading_shows_the_generic_line() {
        let data = scratch("page-without-heading");
        let runner = Runner::new();
        launch_steps(&runner, &data, vec![page("Just one paragraph.")]);

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. } | Status::Done { .. } | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting { message, token, .. } => {
                assert_eq!(message, "page d'instructions / instruction page shown");
                token
            }
            other => panic!("the page must wait for confirmation: {other:?}"),
        };
        runner.confirm(token);
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_page_as_the_first_step_runs_before_any_command() {
        let data = scratch("page-first-step");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![
                page("# First\n\nRead this."),
                CmdSpec::Line("/bin/echo after-page".into()),
            ],
        );

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. } | Status::Done { .. } | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting { token, .. } => token,
            other => panic!("the first step must be the waiting page: {other:?}"),
        };
        assert!(
            !runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "after-page"),
            "the command must not run before the page is confirmed"
        );

        runner.confirm(token);
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        assert!(
            runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.stream == Stream::Out && line.text == "after-page"),
            "the command must run after the page is confirmed"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_page_gets_the_ip_substituted() {
        let data = scratch("page-render-ip");
        let runner = Runner::new();
        launch_steps(&runner, &data, vec![page("## Node {IP}\n\nBody {IP}")]);

        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. } | Status::Done { .. } | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        let token = match waiting {
            Status::Waiting {
                message,
                token,
                page,
            } => {
                assert_eq!(message, "Node 127.0.0.1");
                assert_eq!(page.as_deref(), Some("## Node 127.0.0.1\n\nBody 127.0.0.1"));
                token
            }
            other => panic!("the page must wait for confirmation: {other:?}"),
        };
        runner.confirm(token);
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn stopping_while_a_page_waits_ends_the_run_stopped() {
        let data = scratch("page-stop");
        let runner = Runner::new();
        launch_steps(
            &runner,
            &data,
            vec![page("# Wait"), CmdSpec::Line("/bin/echo never".into())],
        );
        let waiting = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Waiting { .. }
                        | Status::Done { .. }
                        | Status::Stopped
                        | Status::Failed { .. }
                )
            },
            Duration::from_secs(10),
        );
        assert!(
            matches!(waiting, Status::Waiting { .. }),
            "the page must wait before Stop: {waiting:?}"
        );

        runner.stop();
        let status = wait_until(
            &runner,
            |status| {
                matches!(
                    status,
                    Status::Done { .. } | Status::Stopped | Status::Failed { .. }
                ) && !runner.active()
            },
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Stopped);
        assert!(!runner.active());
        assert!(
            !runner
                .console()
                .snapshot()
                .iter()
                .any(|line| line.text.contains("never")),
            "stopping a page must skip the remaining commands"
        );

        runner
            .launch(
                script(&[], &["/bin/echo restarted"], &[]),
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        let status = wait_until(
            &runner,
            |status| matches!(status, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(status, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn runs_pre_exec_post_in_order_and_finishes_done() {
        let data = scratch("order");
        let runner = Runner::new();
        let s = script(&["/bin/echo PRE"], &["/bin/echo EXEC"], &["/bin/echo POST"]);
        runner
            .launch(
                s,
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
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
    fn a_two_command_script_runs_only_the_chosen_command() {
        let data = scratch("choose-command");
        let runner = Runner::new();
        let s = two_commands();
        runner
            .launch(
                s,
                Some("Beta".into()),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();

        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });
        // Only Beta's phases ran: Alpha's markers are nowhere.
        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        assert_eq!(out, vec!["B-PRE", "B-EXEC", "B-POST"]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_running_status_carries_the_composite_label_for_a_named_command() {
        let data = scratch("label-command");
        let runner = Runner::new();
        let mut s = two_commands();
        // Hold the Running state long enough to read it back.
        s.commands[1].exec = vec![CmdSpec::Line("/bin/sh -c 'sleep 0.3'".into())];
        runner
            .launch(
                s,
                Some("Beta".into()),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        // Running is set synchronously by launch, before the thread runs.
        assert_eq!(
            runner.status(),
            Status::Running {
                script: "Runner Test - Beta".to_string(),
                ip: Ipv4Addr::LOCALHOST,
            }
        );
        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_flat_script_with_none_runs_as_today_and_keeps_its_plain_label() {
        let data = scratch("label-flat");
        let runner = Runner::new();
        let s = script(
            &["/bin/echo PRE"],
            &["/bin/sh -c 'sleep 0.3'"],
            &["/bin/echo POST"],
        );
        runner
            .launch(
                s,
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        // The flat script's label is its name alone, as before commands.
        assert_eq!(
            runner.status(),
            Status::Running {
                script: "Runner Test".to_string(),
                ip: Ipv4Addr::LOCALHOST,
            }
        );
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
        assert_eq!(out, vec!["PRE", "POST"]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn an_unknown_command_name_fails_the_run_immediately() {
        let data = scratch("unknown-command");
        let runner = Runner::new();
        let s = two_commands();
        runner
            .launch(
                s,
                Some("missing".into()),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();

        // The failure is synchronous: no Running state, nothing fetched or
        // provisioned, the slot already free.
        assert_eq!(
            runner.status(),
            Status::Failed {
                message: "unknown command 'missing'".to_string()
            }
        );
        assert!(!runner.active(), "the refused run must free the slot");
        let lines = runner.console().snapshot();
        assert!(
            lines
                .iter()
                .any(|l| l.stream == Stream::Status && l.text == "error: unknown command 'missing'"),
            "the failure must reach the console in the existing style: {lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.text == "provisioning project"),
            "an unknown command must provision nothing: {lines:?}"
        );
        // The runner is reusable at once.
        runner
            .launch(
                two_commands(),
                Some("Alpha".into()),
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

    #[test]
    fn none_on_a_nested_script_selects_the_first_command() {
        let data = scratch("none-first-command");
        let runner = Runner::new();
        let s = two_commands();
        runner
            .launch(
                s,
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();

        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });
        // The fallback the launch doc names: Alpha, the first command.
        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        assert_eq!(out, vec!["A-PRE", "A-EXEC", "A-POST"]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_line_runs_in_its_own_dir_the_command_dir_or_the_project_root() {
        let data = scratch("line-dirs");
        let runner = Runner::new();
        let project = data.join("projects").join("runner-test");
        let inside = ScriptCommand {
            name: Some("Inside".to_string()),
            dir: Some("tools".to_string()),
            // The mkdir line's own dir (".", the project root) overrides the
            // command's, creating the dirs the exec lines will run in.
            pre: vec![CmdSpec::WithDir {
                cmd: "mkdir -p tools sub".to_string(),
                dir: Some(".".to_string()),
            }],
            // pwd reports each line's cwd into the console.
            exec: vec![
                CmdSpec::Line("pwd".to_string()),
                CmdSpec::WithDir {
                    cmd: "pwd".to_string(),
                    dir: Some("sub".to_string()),
                },
            ],
            post: vec![],
        };
        let at_root = ScriptCommand {
            name: Some("Root".to_string()),
            dir: None,
            pre: vec![],
            exec: vec![
                CmdSpec::Line("pwd".to_string()),
                CmdSpec::WithDir {
                    cmd: "pwd".to_string(),
                    dir: Some("sub".to_string()),
                },
            ],
            post: vec![],
        };
        let s = Script {
            id: "runner-test".to_string(),
            name: "Runner Test".to_string(),
            source: Source::Zip { url: URL.into() },
            deps: Deps::default(),
            commands: vec![inside, at_root],
            visible: true,
        };
        runner
            .launch(
                s.clone(),
                Some("Inside".into()),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(
            done,
            Status::Done { code: 0 },
            "console: {:?}",
            runner.console().snapshot()
        );
        // pwd prints the physical path, so compare against canonicalized
        // expectations (temp dirs can be symlinked, e.g. macOS /tmp).
        let tools = std::fs::canonicalize(project.join("tools"))
            .unwrap()
            .display()
            .to_string();
        let sub = std::fs::canonicalize(project.join("sub"))
            .unwrap()
            .display()
            .to_string();
        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        // The command's dir applies when the line has none; the line's own
        // dir overrides it (the project's sub, not tools/sub).
        assert_eq!(out, vec![tools, sub.clone()]);

        runner
            .launch(
                s,
                Some("Root".into()),
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();
        let done = wait_until(
            &runner,
            |s| matches!(s, Status::Done { .. } | Status::Failed { .. }),
            Duration::from_secs(10),
        );
        assert_eq!(done, Status::Done { code: 0 });
        let root = std::fs::canonicalize(&project)
            .unwrap()
            .display()
            .to_string();
        let out: Vec<String> = runner
            .console()
            .snapshot()
            .into_iter()
            .filter(|l| l.stream == Stream::Out)
            .map(|l| l.text)
            .collect();
        // No command dir: the project root, and a line's dir still applies.
        assert_eq!(out, vec![root, sub]);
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
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
            .unwrap();

        let second = runner.launch(
            script(&[], &["/bin/echo hi"], &[]),
            None,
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
                None,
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
            .launch(
                s,
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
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
            .launch(
                s,
                None,
                Ipv4Addr::LOCALHOST,
                data.clone(),
                false,
                false,
                fetch(),
            )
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
                None,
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
                None,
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
                None,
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
            commands: vec![ScriptCommand {
                name: None,
                dir: None,
                pre: vec![],
                exec: vec![CmdSpec::Line("cat README".to_string())],
                post: vec![],
            }],
            visible: true,
        };
        runner
            .launch(
                s,
                None,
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

    /// A system Python probe with scripted answers, so the chain's Python
    /// resolution can be driven without a real interpreter on the host.
    struct FakeSystemPython {
        version: Option<(u32, u32)>,
        has_pip: bool,
        program: Option<String>,
    }

    impl SystemPython for FakeSystemPython {
        fn version(&self) -> Option<(u32, u32)> {
            self.version
        }
        fn has_pip(&self) -> bool {
            self.has_pip
        }
        fn program(&self) -> Option<String> {
            self.program.clone()
        }
    }

    /// Prove the stub is executable before the assertions run. The first
    /// exec of a freshly written script can transiently fail with ETXTBSY
    /// (a kernel write-count race under parallel fork/exec, reproduced
    /// under the parallel test threads), so retry briefly instead of
    /// letting a rare race flake the suite.
    fn warm_up(stub: &Path) {
        for _ in 0..5 {
            if std::process::Command::new(stub)
                .arg("-m")
                .arg("nx2-warmup")
                .output()
                .is_ok()
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the stub at {} never became executable", stub.display());
    }

    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    /// Write a "smart" python stub at `path`, the venv tests' technique at
    /// chain level. Given `-m venv <dir>` it creates `<dir>/bin/python` as
    /// a copy of itself (warmed up against the ETXTBSY exec race); `-m pip
    /// --version` answers with a version line; `-m nx2-path` prints the
    /// caller's PATH so a phase can prove the order the chain prepended;
    /// `--version` prints a banner; any other call reports the copy that
    /// ran plus its argv.
    fn write_python_stub(path: &Path) {
        let script = [
            "#!/bin/sh",
            "if [ \"$1\" = -m ] && [ \"$2\" = venv ]; then",
            "  mkdir -p \"$3/bin\"",
            "  cp \"$0\" \"$3/bin/python\"",
            "  chmod +x \"$3/bin/python\"",
            "  # Warm up the fresh copy: its first exec can transiently fail",
            "  # with ETXTBSY under parallel fork/exec load (126 = cannot exec).",
            "  i=0",
            "  while [ \"$i\" -lt 5 ]; do",
            "    \"$3/bin/python\" -m nx2-warmup 2>/dev/null",
            "    if [ \"$?\" -ne 126 ]; then",
            "      break",
            "    fi",
            "    sleep 0.01",
            "    i=$((i + 1))",
            "  done",
            "  exit 0",
            "fi",
            "if [ \"$1\" = -m ] && [ \"$2\" = pip ]; then",
            "  echo 'pip 24.0 (python 3.11)'",
            "  exit 0",
            "fi",
            "if [ \"$1\" = -m ] && [ \"$2\" = ensurepip ]; then",
            "  exit 0",
            "fi",
            "if [ \"$1\" = -m ] && [ \"$2\" = nx2-path ]; then",
            "  echo \"$PATH\"",
            "  exit 0",
            "fi",
            "if [ \"$1\" = --version ]; then",
            "  echo 'Python 3.12.16'",
            "  exit 0",
            "fi",
            "echo \"$0 $*\"",
            "exit 0",
        ]
        .join("\n");
        std::fs::write(path, script).unwrap();
        make_executable(path);
        warm_up(path);
    }

    /// Pre-install a fake "private Python" at the exact dir the pinned
    /// build would occupy, so the chain's provisioning takes its reuse
    /// fast path and hands out a stub interpreter. `ensure_python` checks
    /// the pinned SHA-256 of anything it downloads, so a fake archive
    /// cannot come through the fetch route; placing the stub at the final
    /// install dir gives the same outcome with no network at all.
    fn seed_private_python(data: &Path) -> PathBuf {
        let target = manifest::current_target().expect("supported host");
        let build = manifest::python_build(target).expect("pinned python build");
        let bin = data
            .join("runtimes")
            .join("python")
            .join(build.version)
            .join(format!("{}-{}", target.os, target.arch))
            .join(build.bin_subdir);
        std::fs::create_dir_all(&bin).unwrap();
        write_python_stub(&bin.join("python"));
        bin
    }

    /// The node twin of `seed_private_python`: a stub `node` printing a
    /// version, at the exact dir the pinned build would occupy.
    fn seed_private_node(data: &Path) -> PathBuf {
        let target = manifest::current_target().expect("supported host");
        let build = manifest::node_build(target).expect("pinned node build");
        let bin = data
            .join("runtimes")
            .join("node")
            .join(build.version)
            .join(format!("{}-{}", target.os, target.arch))
            .join(build.bin_subdir);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("node"), b"#!/bin/sh\necho v99.99.0-nx2\n").unwrap();
        make_executable(&bin.join("node"));
        warm_up(&bin.join("node"));
        bin
    }

    #[cfg(unix)]
    #[test]
    fn a_python_script_uses_the_system_python_and_a_fresh_venv() {
        let data = scratch("chain-py-system");
        let console = Console::default();
        // The "system python" is a stub script: the chain creates the venv
        // with it, and the exec phase then resolves `python` inside that
        // venv.
        let system_stub = data.join("system-python");
        write_python_stub(&system_stub);
        let system = FakeSystemPython {
            version: Some((3, 11)),
            has_pip: true,
            program: Some(system_stub.display().to_string()),
        };
        let mut s = script(&[], &["python {IP}"], &[]);
        s.deps.python = Some((3, 10));

        let code = run_chain_supported(
            &s,
            &s.commands[0],
            Ipv4Addr::LOCALHOST,
            &data,
            &fetch(),
            &no_stop(),
            &console,
            &Arc::new(Mutex::new(Status::Idle)),
            &Arc::new((Mutex::new(ConfirmState::default()), Condvar::new())),
            &AtomicU64::new(0),
            false,
            false,
            &system,
        )
        .unwrap();

        assert_eq!(code, 0);
        let lines = console.snapshot();
        assert!(
            lines.iter().any(|l| l.stream == Stream::Status
                && l.text == "Python systeme 3.11 / System Python 3.11"),
            "the chosen system runtime must be logged: {lines:?}"
        );
        // The exec phase resolved `python` inside the venv: the stub
        // reports the copy that ran (the venv python) plus its argv.
        let venv = venv::venv_dir(&data, &s.id);
        let venv_python = venv::python_exe(&venv);
        assert!(
            lines.iter().any(|l| l.stream == Stream::Out
                && l.text == format!("{} 127.0.0.1", venv_python.display())),
            "the exec must run the venv python: {lines:?}"
        );
        // No private download happened.
        assert!(
            !data.join("runtimes").join("python").exists(),
            "the system path must not provision a private runtime"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_venv_incapable_system_python_falls_back_to_the_private_build() {
        let data = scratch("chain-py-fallback");
        let console = Console::default();
        // The probes answer (3, 11) with pip, but the interpreter they
        // name does not exist: the venv creation fails and the chain must
        // fall back to the private build.
        let system = FakeSystemPython {
            version: Some((3, 11)),
            has_pip: true,
            program: Some("/nonexistent-nx2-python".to_string()),
        };
        seed_private_python(&data);
        let mut s = script(&[], &["python {IP}"], &[]);
        s.deps.python = Some((3, 10));

        let code = run_chain_supported(
            &s,
            &s.commands[0],
            Ipv4Addr::LOCALHOST,
            &data,
            &fetch(),
            &no_stop(),
            &console,
            &Arc::new(Mutex::new(Status::Idle)),
            &Arc::new((Mutex::new(ConfirmState::default()), Condvar::new())),
            &AtomicU64::new(0),
            false,
            false,
            &system,
        )
        .unwrap();

        assert_eq!(code, 0);
        let lines = console.snapshot();
        assert!(
            lines.iter().any(|l| l.stream == Stream::Status
                && l.text == "Python systeme inapte au venv, repli sur le runtime prive / System Python cannot create a venv, falling back"),
            "the fallback must be logged: {lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.stream == Stream::Status
                && l.text == "Python prive 3.12.16 / Private Python 3.12.16"),
            "the private runtime must be logged: {lines:?}"
        );
        // The venv marker names the private interpreter (the file name is
        // venv's documented on-disk contract).
        let venv = venv::venv_dir(&data, &s.id);
        let marker = std::fs::read_to_string(venv.join(".nx2-interpreter")).unwrap();
        assert_eq!(marker.trim(), "private:3.12.16+20261110");
        // The phase ran through the venv the private build created.
        let venv_python = venv::python_exe(&venv);
        assert!(
            lines.iter().any(|l| l.stream == Stream::Out
                && l.text == format!("{} 127.0.0.1", venv_python.display())),
            "the exec must run the venv python: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_python_minimum_above_the_pinned_build_is_refused() {
        let data = scratch("chain-py-refused");
        let console = Console::default();
        let system = FakeSystemPython {
            version: None,
            has_pip: false,
            program: None,
        };
        let fetch = CountingFetch::default();
        let mut s = script(&[], &["python {IP}"], &[]);
        s.deps.python = Some((4, 0));

        let err = run_chain_supported(
            &s,
            &s.commands[0],
            Ipv4Addr::LOCALHOST,
            &data,
            &fetch,
            &no_stop(),
            &console,
            &Arc::new(Mutex::new(Status::Idle)),
            &Arc::new((Mutex::new(ConfirmState::default()), Condvar::new())),
            &AtomicU64::new(0),
            false,
            false,
            &system,
        )
        .unwrap_err();

        assert!(
            err.contains("needs Python >= 4.0"),
            "the refusal must name the minimum: {err}"
        );
        assert_eq!(fetch.count(), 0, "the refusal must download nothing");
        assert!(
            !venv::venv_dir(&data, &s.id).exists(),
            "the refusal must not leave a venv"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_node_and_python_script_runs_with_both_runtimes() {
        let data = scratch("chain-both");
        let console = Console::default();
        // force_standalone pins both resolutions to the private builds,
        // so the host's real node/python cannot influence the outcome.
        let python_bin = seed_private_python(&data);
        let node_bin = seed_private_node(&data);
        let system = FakeSystemPython {
            version: None,
            has_pip: false,
            program: None,
        };
        let mut s = script(&[], &["python -m nx2-path", "node --version"], &[]);
        s.deps.node = Some(20);
        s.deps.python = Some((3, 10));

        let code = run_chain_supported(
            &s,
            &s.commands[0],
            Ipv4Addr::LOCALHOST,
            &data,
            &fetch(),
            &no_stop(),
            &console,
            &Arc::new(Mutex::new(Status::Idle)),
            &Arc::new((Mutex::new(ConfirmState::default()), Condvar::new())),
            &AtomicU64::new(0),
            false,
            true,
            &system,
        )
        .unwrap();

        assert_eq!(code, 0);
        let lines = console.snapshot();
        // The phase PATH carried the venv bin, then the private Python
        // bin, then the private Node bin, in that order.
        let venv = venv::venv_dir(&data, &s.id);
        let venv_s = venv::bin_dir(&venv).display().to_string();
        let python_s = python_bin.display().to_string();
        let node_s = node_bin.display().to_string();
        let path_line = lines
            .iter()
            .find(|l| l.stream == Stream::Out && l.text.contains(&venv_s))
            .expect("the stub python must print the phase PATH");
        let venv_pos = path_line.text.find(&venv_s).unwrap();
        let python_pos = path_line
            .text
            .find(&python_s)
            .expect("the private python bin must be on PATH");
        let node_pos = path_line
            .text
            .find(&node_s)
            .expect("the private node bin must be on PATH");
        assert_eq!(venv_pos, 0, "the venv bin must be first on PATH");
        assert!(
            venv_pos < python_pos && python_pos < node_pos,
            "PATH order must be venv, then python, then node: {}",
            path_line.text
        );
        assert!(
            lines
                .iter()
                .any(|l| l.stream == Stream::Out && l.text == "v99.99.0-nx2"),
            "the exec must run the provisioned node: {lines:?}"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Real end-to-end against the network: downloads the pinned astral
    /// build, provisions it, creates a real venv from it and proves pip
    /// answers inside. The extracted tree is large, so the data dir is
    /// cleaned up afterwards. Run once per platform with
    /// `cargo test --locked --bin nx2-station -- --ignored a_real_astral`.
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn a_real_astral_build_downloads_provisions_and_venvs() {
        use fetch::HttpClient;
        let data = scratch("real-astral");
        let target = manifest::current_target().expect("supported host");
        let build = manifest::python_build(target).expect("pinned build");
        let stop = no_stop();

        let bin = runtime::ensure_python(&data, target, &HttpClient::new(), &stop)
            .expect("the pinned astral build must download and install");

        // The provisioned interpreter answers --version.
        let version = std::process::Command::new(bin.join("python"))
            .arg("--version")
            .output()
            .expect("the provisioned python must run");
        assert!(
            version.status.success(),
            "python --version failed: {}",
            String::from_utf8_lossy(&version.stderr)
        );

        // A real venv from the private build, with pip inside it.
        let interpreter = venv::Interpreter {
            label: format!("private:{}", build.version),
            exe: bin.join("python").into_os_string(),
        };
        let venv_bin = venv::ensure_venv(&data, "realscript", &interpreter, &stop)
            .expect("the private build must create a venv");
        let venv = venv::venv_dir(&data, "realscript");
        assert_eq!(venv_bin, venv::bin_dir(&venv));
        let probe = std::process::Command::new(venv::python_exe(&venv))
            .args(["-m", "pip", "--version"])
            .output()
            .expect("the venv python must run");
        assert!(
            probe.status.success(),
            "the venv's pip must answer: {}",
            String::from_utf8_lossy(&probe.stderr)
        );

        let _ = std::fs::remove_dir_all(&data);
    }
}
