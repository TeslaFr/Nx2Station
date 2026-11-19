//! The per-project Python venv: created beside the project tree with the
//! chosen interpreter, remembered by a marker file, and reused on later
//! runs with the same interpreter.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The interpreter a venv is created with.
pub struct Interpreter {
    /// Identifies the creator in the venv's marker file, e.g. `system:3.11`
    /// or `private:3.12.16+20261110`. A venv is recreated whenever the
    /// marker names a different label.
    pub label: String,
    /// The command to run: a program name for a system Python, an absolute
    /// path for the private one.
    pub exe: OsString,
}

/// The venv directory for `script_id`. It lives BESIDE the project tree so
/// the Update action (which re-extracts `projects/<script-id>/`) cannot
/// destroy it.
pub fn venv_dir(data_dir: &Path, script_id: &str) -> PathBuf {
    data_dir.join("projects").join(format!("{script_id}.venv"))
}

/// The venv's executables directory: `bin` on Unix, `Scripts` on Windows.
pub fn bin_dir(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts")
    } else {
        venv.join("bin")
    }
}

/// The venv's Python executable: `python.exe` on Windows, `python` on Unix.
pub fn python_exe(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        bin_dir(venv).join("python.exe")
    } else {
        bin_dir(venv).join("python")
    }
}

/// The marker remembering which interpreter created the venv: a file inside
/// the venv holding the creator's label.
fn marker_path(venv: &Path) -> PathBuf {
    venv.join(".nx2-interpreter")
}

/// Ensure the per-project venv for `script_id` exists and was created by
/// `interpreter`, returning the venv's bin dir.
///
/// The venv is reused when its marker names `interpreter` and its python
/// answers `-m pip --version`; otherwise it is recreated with
/// `interpreter -m venv`, validated the same way (with one ensurepip repair
/// when the fresh venv's pip does not answer) and marked. A failed creation
/// leaves no partial venv behind.
pub fn ensure_venv(
    data_dir: &Path,
    script_id: &str,
    interpreter: &Interpreter,
    stop: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let venv = venv_dir(data_dir, script_id);
    if reusable(&venv, interpreter) {
        return Ok(bin_dir(&venv));
    }
    // Checked once before starting the creation, not polled during: the
    // venv children are short-lived.
    if super::stopped(stop) {
        return Err("stopped".to_string());
    }
    create_venv(&venv, interpreter)?;
    Ok(bin_dir(&venv))
}

/// True when the existing venv can be used as-is: its marker names
/// `interpreter` and its python answers `-m pip --version`.
fn reusable(venv: &Path, interpreter: &Interpreter) -> bool {
    let marker = match std::fs::read_to_string(marker_path(venv)) {
        Ok(marker) => marker,
        Err(_) => return false,
    };
    marker.trim() == interpreter.label && pip_answers(&python_exe(venv))
}

/// True when `python -m pip --version` runs and exits successfully; a
/// missing or broken python answers false, so its venv is recreated.
fn pip_answers(python: &Path) -> bool {
    run_module(python, "pip", &["--version"])
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// (Re)create the venv with `interpreter`: remove any existing directory,
/// run `interpreter -m venv`, prove that pip answers inside it, then write
/// the marker naming the creator. A stale directory that cannot be removed
/// aborts the creation (a missing one is fine: nothing to wipe yet), and
/// any later failure removes the directory again so no partial venv
/// survives.
fn create_venv(venv: &Path, interpreter: &Interpreter) -> Result<(), String> {
    let result = (|| -> Result<(), String> {
        // A stale or broken venv is wiped first so the new one starts
        // clean. A failed wipe must be the run's error: creating into a
        // directory we could not clean would leave a partial venv the
        // failure cleanup below would likely fail to remove the same
        // way. Only a missing directory is tolerated: the venv did not
        // exist yet.
        match std::fs::remove_dir_all(venv) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove {}: {e}", venv.display())),
        }

        let mut cmd = Command::new(&interpreter.exe);
        cmd.arg("-m").arg("venv").arg(venv);
        no_window(&mut cmd);
        let created = cmd
            .output()
            .map_err(|e| format!("cannot run {}: {e}", interpreter.exe.to_string_lossy()))?;
        if !created.status.success() {
            return Err(format!(
                "creating the venv failed (status {}): {}",
                created.status,
                output_text(&created)
            ));
        }

        // Validate: the fresh venv's python must answer pip.
        let python = python_exe(venv);
        if !pip_answers(&python) {
            // It does not (an interpreter may create a venv without pip):
            // repair once with ensurepip, then retry the validation.
            let repair = run_module(&python, "ensurepip", &["--upgrade"])?;
            if !repair.status.success() {
                return Err(format!(
                    "pip does not answer in the venv and ensurepip failed (status {}): {}",
                    repair.status,
                    output_text(&repair)
                ));
            }
            let probed = run_module(&python, "pip", &["--version"])?;
            if !probed.status.success() {
                return Err(format!(
                    "pip does not answer in the venv after ensurepip: {}",
                    output_text(&probed)
                ));
            }
        }

        // Remember the creator so a later run with the same interpreter
        // reuses the venv as-is.
        std::fs::write(marker_path(venv), interpreter.label.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", marker_path(venv).display()))
    })();
    if result.is_err() {
        // A failed creation leaves no partial venv behind.
        let _ = std::fs::remove_dir_all(venv);
    }
    result
}

/// Run `<python> -m <module> <extra...>` capturing its output. Every
/// venv-related child runs without a console window on Windows, like the
/// runtime validations.
fn run_module(python: &Path, module: &str, extra: &[&str]) -> Result<Output, String> {
    let mut cmd = Command::new(python);
    cmd.arg("-m").arg(module).args(extra);
    no_window(&mut cmd);
    cmd.output()
        .map_err(|e| format!("cannot run {}: {e}", python.display()))
}

/// A captured command's stdout and stderr, trimmed and joined, for error
/// messages. Empty when the command printed nothing.
fn output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&stderr);
    }
    text
}

/// Apply `CREATE_NO_WINDOW` on Windows so spawning the console `python.exe`
/// from this GUI process does not flash a console window. A no-op on other
/// platforms. Mirrors `runtime::no_window`.
#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn venv_paths_follow_the_platform_layout() {
        let venv = venv_dir(Path::new("/data"), "myscript");
        assert!(venv.ends_with("projects/myscript.venv"));
        #[cfg(unix)]
        assert!(bin_dir(&venv).ends_with("bin"));
        #[cfg(windows)]
        assert!(bin_dir(&venv).ends_with("Scripts"));
        #[cfg(unix)]
        assert!(python_exe(&venv).ends_with("bin/python"));
        #[cfg(windows)]
        assert!(python_exe(&venv).ends_with("Scripts/python.exe"));
    }

    // The remaining tests drive `ensure_venv` through a "smart stub"
    // interpreter: a shell script that, when called with `-m venv <dir>`,
    // creates `<dir>/bin/python` as a copy of itself, and that copy then
    // answers any `-m pip --version` probe with exit 0 and a version line.
    // The full marker/recreation logic therefore runs without a real
    // Python, so these tests are Unix-only like the runner tests in
    // `mod.rs`.

    #[cfg(unix)]
    fn no_stop() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wnx-venv-{name}-{}-{:p}",
            std::process::id(),
            &name
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Write the interpreter stub at `path`. With `repair_state` set, the
    /// created venv python refuses `-m pip --version` (exit 1) until an
    /// `-m ensurepip` call creates the state file: a venv whose pip is
    /// broken until ensurepip repairs it. The healthy stub's ensurepip arm
    /// is a plain `exit 0`, so a spurious pip-probe hiccup inside a test is
    /// absorbed by the repair path instead of failing the creation.
    #[cfg(unix)]
    fn write_python_stub(path: &Path, repair_state: Option<&Path>) {
        let (pip_arm, ensurepip_arm): (String, String) = match repair_state {
            Some(state) => {
                let path = state.display().to_string();
                (
                    [
                        "if [ -f \"@STATE@\" ]; then",
                        "  echo 'pip 24.0 (python 3.11)'",
                        "  exit 0",
                        "fi",
                        "echo 'no pip module' >&2",
                        "exit 1",
                    ]
                    .join("\n")
                    .replace("@STATE@", &path),
                    [
                        "if [ \"$1\" = -m ] && [ \"$2\" = ensurepip ]; then",
                        "  : > \"@STATE@\"",
                        "  exit 0",
                        "fi",
                    ]
                    .join("\n")
                    .replace("@STATE@", &path),
                )
            }
            None => (
                ["  echo 'pip 24.0 (python 3.11)'", "  exit 0"].join("\n"),
                [
                    "if [ \"$1\" = -m ] && [ \"$2\" = ensurepip ]; then",
                    "  exit 0",
                    "fi",
                ]
                .join("\n"),
            ),
        };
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
            ensurepip_arm.as_str(),
            "if [ \"$1\" = -m ] && [ \"$2\" = pip ]; then",
            pip_arm.as_str(),
            "fi",
            "exit 1",
        ]
        .join("\n");
        std::fs::write(path, script).unwrap();
        make_executable(path);
        warm_up(path);
    }

    /// Prove the stub is executable before the assertions run. The first
    /// exec of a freshly written script can transiently fail with ETXTBSY
    /// (a kernel write-count race under parallel fork/exec, reproduced
    /// under the parallel test threads), so retry briefly instead of
    /// letting a rare race flake the suite. `-m nx2-warmup` matches no stub
    /// arm: the probe has no side effects.
    #[cfg(unix)]
    fn warm_up(stub: &Path) {
        for _ in 0..5 {
            if Command::new(stub)
                .arg("-m")
                .arg("nx2-warmup")
                .output()
                .is_ok()
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the stub at {} never became executable", stub.display());
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    /// Set or clear a directory's own write bits: removing a file needs
    /// write access to its parent directory, so a read-only directory
    /// cannot be emptied by `remove_dir_all`.
    #[cfg(unix)]
    fn set_dir_writable(dir: &Path, writable: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(dir).unwrap().permissions();
        permissions.set_mode(if writable { 0o755 } else { 0o555 });
        std::fs::set_permissions(dir, permissions).unwrap();
    }

    /// The trimmed content of the venv's interpreter marker.
    #[cfg(unix)]
    fn marker_content(venv: &Path) -> String {
        std::fs::read_to_string(marker_path(venv))
            .unwrap()
            .trim()
            .to_string()
    }

    #[cfg(unix)]
    #[test]
    fn a_matching_venv_is_reused_and_a_mismatched_or_broken_one_recreated() {
        let data = scratch("reuse");
        let stub = data.join("stub-python");
        write_python_stub(&stub, None);
        let venv = venv_dir(&data, "myscript");

        // 1. A fresh creation through the public function.
        let first = Interpreter {
            label: "system:3.11".to_string(),
            exe: stub.clone().into_os_string(),
        };
        let bin = ensure_venv(&data, "myscript", &first, &no_stop()).unwrap();
        assert_eq!(bin, bin_dir(&venv));
        assert!(python_exe(&venv).is_file());
        assert_eq!(marker_content(&venv), "system:3.11");

        // 2. The same interpreter reuses it: a sentinel placed inside the
        // venv survives (a recreation would wipe the whole directory).
        let sentinel = venv.join("nx2-sentinel");
        std::fs::write(&sentinel, b"keep").unwrap();
        ensure_venv(&data, "myscript", &first, &no_stop()).unwrap();
        assert!(sentinel.is_file(), "a matching venv must be reused");

        // 3. A different label recreates it (the label alone drives the
        // decision, not the exe): the sentinel is gone and the marker now
        // names the new interpreter.
        let second = Interpreter {
            label: "system:3.12".to_string(),
            exe: stub.into_os_string(),
        };
        ensure_venv(&data, "myscript", &second, &no_stop()).unwrap();
        assert!(!sentinel.exists(), "a mismatched venv must be recreated");
        assert_eq!(marker_content(&venv), "system:3.12");

        // 4. A broken venv (its python is gone, the marker still matches)
        // is recreated and works again.
        std::fs::remove_file(python_exe(&venv)).unwrap();
        ensure_venv(&data, "myscript", &second, &no_stop()).unwrap();
        assert!(
            python_exe(&venv).is_file(),
            "a broken venv must be recreated"
        );

        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_interpreter_leaves_no_partial_venv() {
        let data = scratch("failing");
        let interpreter = Interpreter {
            label: "system:3.11".to_string(),
            exe: OsString::from("/nonexistent-nx2-python"),
        };
        let err = ensure_venv(&data, "myscript", &interpreter, &no_stop()).unwrap_err();
        assert!(
            err.contains("nonexistent-nx2-python"),
            "the error must name the spawn failure: {err}"
        );
        assert!(
            !venv_dir(&data, "myscript").exists(),
            "a failed creation must leave no venv"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_venv_command_reports_its_stderr_and_leaves_no_venv() {
        let data = scratch("venv-nonzero");
        // A stub whose venv arm starts building the venv, then exits 1
        // with a stderr line: the creation must fail carrying that
        // stderr, and the half-built directory must not survive.
        let stub = data.join("stub-python");
        let script = [
            "#!/bin/sh",
            "if [ \"$1\" = -m ] && [ \"$2\" = venv ]; then",
            "  mkdir -p \"$3/bin\"",
            "  echo 'the venv arm refused to build' >&2",
            "  exit 1",
            "fi",
            "exit 1",
        ]
        .join("\n");
        std::fs::write(&stub, script).unwrap();
        make_executable(&stub);
        warm_up(&stub);

        let interpreter = Interpreter {
            label: "system:3.11".to_string(),
            exe: stub.into_os_string(),
        };
        let venv = venv_dir(&data, "myscript");
        let err = ensure_venv(&data, "myscript", &interpreter, &no_stop()).unwrap_err();
        assert!(
            err.contains("creating the venv failed"),
            "the error must report the failed creation: {err}"
        );
        assert!(
            err.contains("the venv arm refused to build"),
            "the error must carry the interpreter's stderr: {err}"
        );
        assert!(
            !venv.exists(),
            "a failed creation must leave no partial venv"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_stale_venv_that_cannot_be_wiped_fails_the_run() {
        let data = scratch("wipe-fails");
        let stub = data.join("stub-python");
        write_python_stub(&stub, None);
        let venv = venv_dir(&data, "myscript");

        // The stale venv: a read-only subdirectory holding a file.
        // Removing a file needs write access to its parent directory,
        // so `remove_dir_all` cannot empty the subdirectory: the wipe
        // fails with EACCES.
        let blocked = venv.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::write(blocked.join("leftover"), b"stale").unwrap();
        set_dir_writable(&blocked, false);

        // An environment that ignores permission bits (running as root,
        // say) wipes the stale venv anyway; the path under test cannot
        // be exercised there, so skip instead of asserting a wipe that
        // will succeed.
        if std::fs::remove_dir_all(&venv).is_ok() {
            let _ = std::fs::remove_dir_all(&data);
            return;
        }

        let interpreter = Interpreter {
            label: "system:3.11".to_string(),
            exe: stub.into_os_string(),
        };
        let err = ensure_venv(&data, "myscript", &interpreter, &no_stop()).unwrap_err();
        assert!(
            err.contains(&format!("cannot remove {}", venv.display())),
            "a failed wipe must be the run's error, not a silent recreate: {err}"
        );
        assert!(
            !marker_path(&venv).is_file(),
            "a failed wipe must not fall through to a creation"
        );

        // Restore writability so the scratch teardown can remove the tree.
        set_dir_writable(&blocked, true);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn ensurepip_fallback_repairs_a_stub_venv_without_pip() {
        let data = scratch("ensurepip");
        let state = data.join("pip-repaired");
        let stub = data.join("stub-python");
        // The stub's venv python refuses pip probes until ensurepip flips
        // the state file: the creation must succeed through the repair.
        write_python_stub(&stub, Some(&state));
        let interpreter = Interpreter {
            label: "system:3.11".to_string(),
            exe: stub.into_os_string(),
        };

        let venv = venv_dir(&data, "myscript");
        let bin = ensure_venv(&data, "myscript", &interpreter, &no_stop()).unwrap();
        assert!(state.exists(), "the ensurepip repair must have run");
        assert!(python_exe(&venv).is_file());
        assert_eq!(bin, bin_dir(&venv));

        // The repaired venv is then reusable without another recreation.
        let sentinel = venv.join("nx2-sentinel");
        std::fs::write(&sentinel, b"keep").unwrap();
        ensure_venv(&data, "myscript", &interpreter, &no_stop()).unwrap();
        assert!(sentinel.is_file(), "the repaired venv must be reused");

        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_stop_before_creation_refuses_to_start_it() {
        let data = scratch("stopped");
        let stub = data.join("stub-python");
        write_python_stub(&stub, None);
        let interpreter = Interpreter {
            label: "system:3.11".to_string(),
            exe: stub.into_os_string(),
        };
        let stop = Arc::new(AtomicBool::new(true));
        let err = ensure_venv(&data, "myscript", &interpreter, &stop).unwrap_err();
        assert_eq!(err, "stopped");
        assert!(
            !venv_dir(&data, "myscript").exists(),
            "a stopped run must not start a creation"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Real end-to-end: the host Python creates a real venv whose pip
    /// answers, and a second call reuses it without recreating. Gated on a
    /// usable host Python: one that answers `--version` and ships the
    /// ensurepip module the venv bootstrap needs (Debian-family pythons
    /// lack it until `python3-venv` is installed). The CI runners all
    /// ship one; when none answers the test returns.
    #[cfg(unix)]
    #[test]
    fn a_real_host_python_creates_a_real_reusable_venv() {
        let program = ["python3", "python"].into_iter().find(|program| {
            let version = Command::new(program).arg("--version").output();
            let ensurepip = Command::new(program)
                .args(["-m", "ensurepip", "--version"])
                .output();
            version.is_ok_and(|o| o.status.success()) && ensurepip.is_ok_and(|o| o.status.success())
        });
        let Some(program) = program else {
            return;
        };

        let data = scratch("real");
        let interpreter = Interpreter {
            label: format!("system:{program}"),
            exe: OsString::from(program),
        };
        let venv = venv_dir(&data, "realscript");
        let bin = ensure_venv(&data, "realscript", &interpreter, &no_stop()).unwrap();
        assert_eq!(bin, bin_dir(&venv));

        // The venv's own python answers pip.
        let probe = Command::new(python_exe(&venv))
            .args(["-m", "pip", "--version"])
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "the real venv's pip must answer: {}",
            String::from_utf8_lossy(&probe.stderr)
        );

        // A second call with the same interpreter reuses it.
        let sentinel = venv.join("nx2-sentinel");
        std::fs::write(&sentinel, b"keep").unwrap();
        ensure_venv(&data, "realscript", &interpreter, &no_stop()).unwrap();
        assert!(
            sentinel.is_file(),
            "a good venv must be reused, not recreated"
        );

        let _ = std::fs::remove_dir_all(&data);
    }
}
