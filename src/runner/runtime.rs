//! Provisions the pinned private Node and Python runtimes: download, verify,
//! validate, and atomically install under `runtimes/<node|python>/<version>/<target>/`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::archive;
use super::fetch::{Fetch, Fetched};
use super::manifest::{self, NodeBuild, PythonBuild, Target};

/// The Node executable's file name on the host (`node.exe` on Windows).
#[cfg(windows)]
const NODE_EXE: &str = "node.exe";
#[cfg(not(windows))]
const NODE_EXE: &str = "node";

/// The Python executable's file name on the host (`python.exe` on Windows).
#[cfg(windows)]
const PYTHON_EXE: &str = "python.exe";
#[cfg(not(windows))]
const PYTHON_EXE: &str = "python";

/// Short slug naming the OS/arch pair inside the runtime path.
fn target_slug(target: Target) -> String {
    format!("{}-{}", target.os, target.arch)
}

/// The final install directory for a given build and target.
fn final_dir(data_dir: &Path, build: &NodeBuild, target: Target) -> PathBuf {
    data_dir
        .join("runtimes")
        .join("node")
        .join(build.version)
        .join(target_slug(target))
}

/// The final install directory for a given Python build and target.
fn final_python_dir(data_dir: &Path, build: &PythonBuild, target: Target) -> PathBuf {
    data_dir
        .join("runtimes")
        .join("python")
        .join(build.version)
        .join(target_slug(target))
}

/// Run `f` while holding an exclusive, per-runtime lock so two concurrent
/// installs (threads or processes) cannot race on the same destination.
#[cfg(unix)]
fn with_runtime_lock<T>(
    lock_path: &Path,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    use std::os::unix::io::AsRawFd;
    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(|e| format!("cannot open lock {}: {e}", lock_path.display()))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        return Err(format!(
            "cannot lock {}: {}",
            lock_path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let result = f();
    // The lock is released when `file` is dropped (closing the fd).
    drop(file);
    result
}

#[cfg(not(unix))]
fn with_runtime_lock<T>(
    _lock_path: &Path,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    use std::sync::{Mutex, OnceLock};
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    f()
}

/// Ensure the pinned Node runtime for `target` is installed, returning its
/// `bin` directory. Reuses an existing validated copy, otherwise downloads,
/// verifies the SHA-256, extracts, validates `node --version` and atomically
/// installs it. Leaves no partial install on any failure.
pub fn ensure_node(
    data_dir: &Path,
    target: Target,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let build = manifest::node_build(target)
        .ok_or_else(|| format!("no pinned Node build for {}", target_slug(target)))?;
    install_node(data_dir, target, build, fetch, stop)
}

/// Core of [`ensure_node`], parameterised by the exact [`NodeBuild`] so tests
/// can drive it with a fake archive whose checksum they control.
fn install_node(
    data_dir: &Path,
    target: Target,
    build: &NodeBuild,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let dest = final_dir(data_dir, build, target);
    let bin_dir = dest.join(build.bin_subdir);
    // Fast path: a completed install is always whole (it is renamed into place
    // atomically), so the node binary being present means it is ready.
    if bin_dir.join(NODE_EXE).exists() {
        return Ok(bin_dir);
    }

    let node_root = data_dir.join("runtimes").join("node");
    std::fs::create_dir_all(&node_root).map_err(|e| e.to_string())?;
    let lock_path = node_root.join(format!("{}-{}.lock", build.version, target_slug(target)));

    with_runtime_lock(&lock_path, || {
        // Another installer may have finished while we waited for the lock.
        if bin_dir.join(NODE_EXE).exists() {
            return Ok(bin_dir.clone());
        }

        let bytes = match fetch.get(build.url, None, stop)? {
            Fetched::Body { bytes, .. } => bytes,
            Fetched::NotModified => {
                return Err(format!("unexpected 304 for {}", build.url));
            }
        };
        let digest = manifest::sha256_hex(&bytes);
        if !digest.eq_ignore_ascii_case(build.sha256) {
            return Err(format!(
                "checksum mismatch for {}: expected {}, got {digest}",
                build.url, build.sha256
            ));
        }

        // Extract into a fresh temp dir, validate, then rename into place so a
        // crash mid-install never leaves a half-written runtime behind.
        let temp = node_root.join(format!(
            ".tmp-{}-{}-{}",
            build.version,
            target_slug(target),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp);

        // Windows Node ships as a `.zip`; every other target ships as `.tar.gz`.
        let extract: fn(&[u8], &Path) -> Result<(), String> = if build.url.ends_with(".zip") {
            archive::extract_zip
        } else {
            archive::extract_tar_gz
        };
        let result = (|| -> Result<(), String> {
            extract(&bytes, &temp)?;
            validate_node(&temp.join(build.bin_subdir))?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&temp, &dest)
                .map_err(|e| format!("cannot install runtime into {}: {e}", dest.display()))
        })();

        if result.is_err() {
            let _ = std::fs::remove_dir_all(&temp);
            // `dest` is only created by the atomic rename, so a failure before
            // it cannot leave a partial install there.
            return result.map(|_| bin_dir.clone());
        }
        Ok(bin_dir.clone())
    })
}

/// Apply `CREATE_NO_WINDOW` on Windows so spawning the console `node.exe` from
/// this GUI process (`windows_subsystem = "windows"`) does not flash a console
/// window. A no-op on other platforms. Mirrors `exec::build_command`.
#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

/// Validate a freshly extracted runtime by running its `node --version`.
fn validate_node(bin_dir: &Path) -> Result<(), String> {
    let node = bin_dir.join(NODE_EXE);
    let mut cmd = Command::new(&node);
    cmd.arg("--version");
    no_window(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| format!("cannot run {}: {e}", node.display()))?;
    if !output.status.success() {
        return Err(format!(
            "node --version failed with status {}",
            output.status
        ));
    }
    if output.stdout.is_empty() {
        return Err("node --version printed nothing".to_string());
    }
    Ok(())
}

/// Ensure the pinned Python runtime for `target` is installed, returning its
/// `bin` directory (the extracted `bin_subdir`). Reuses an existing validated
/// copy, otherwise downloads, verifies the SHA-256, extracts, validates
/// `python --version` and atomically installs it. Leaves no partial install on
/// any failure.
#[cfg_attr(not(test), expect(dead_code))] // consumed by a later stage-3 task
pub fn ensure_python(
    data_dir: &Path,
    target: Target,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let build = manifest::python_build(target)
        .ok_or_else(|| format!("no pinned Python build for {}", target_slug(target)))?;
    install_python(data_dir, target, build, fetch, stop)
}

/// Core of [`ensure_python`], parameterised by the exact [`PythonBuild`] so
/// tests can drive it with a fake archive whose checksum they control.
fn install_python(
    data_dir: &Path,
    target: Target,
    build: &PythonBuild,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let dest = final_python_dir(data_dir, build, target);
    let bin_dir = dest.join(build.bin_subdir);
    // Fast path: a completed install is always whole (it is renamed into place
    // atomically), so the python binary being present means it is ready.
    if bin_dir.join(PYTHON_EXE).exists() {
        return Ok(bin_dir);
    }

    let python_root = data_dir.join("runtimes").join("python");
    std::fs::create_dir_all(&python_root).map_err(|e| e.to_string())?;
    let lock_path = python_root.join(format!("{}-{}.lock", build.version, target_slug(target)));

    with_runtime_lock(&lock_path, || {
        // Another installer may have finished while we waited for the lock.
        if bin_dir.join(PYTHON_EXE).exists() {
            return Ok(bin_dir.clone());
        }

        let bytes = match fetch.get(build.url, None, stop)? {
            Fetched::Body { bytes, .. } => bytes,
            Fetched::NotModified => {
                return Err(format!("unexpected 304 for {}", build.url));
            }
        };
        let digest = manifest::sha256_hex(&bytes);
        if !digest.eq_ignore_ascii_case(build.sha256) {
            return Err(format!(
                "checksum mismatch for {}: expected {}, got {digest}",
                build.url, build.sha256
            ));
        }

        // Extract into a fresh temp dir, validate, then rename into place so a
        // crash mid-install never leaves a half-written runtime behind.
        let temp = python_root.join(format!(
            ".tmp-{}-{}-{}",
            build.version,
            target_slug(target),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp);

        // Every pinned Python build ships as a `.tar.gz`, but the archive
        // format selection mirrors `install_node` for symmetry.
        let extract: fn(&[u8], &Path) -> Result<(), String> = if build.url.ends_with(".zip") {
            archive::extract_zip
        } else {
            archive::extract_tar_gz
        };
        let result = (|| -> Result<(), String> {
            extract(&bytes, &temp)?;
            validate_python(&temp.join(build.bin_subdir))?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&temp, &dest)
                .map_err(|e| format!("cannot install runtime into {}: {e}", dest.display()))
        })();

        if result.is_err() {
            let _ = std::fs::remove_dir_all(&temp);
            // `dest` is only created by the atomic rename, so a failure before
            // it cannot leave a partial install there.
            return result.map(|_| bin_dir.clone());
        }
        Ok(bin_dir.clone())
    })
}

/// Validate a freshly extracted Python runtime by running its `python --version`.
fn validate_python(bin_dir: &Path) -> Result<(), String> {
    let python = bin_dir.join(PYTHON_EXE);
    let mut cmd = Command::new(&python);
    cmd.arg("--version");
    no_window(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| format!("cannot run {}: {e}", python.display()))?;
    if !output.status.success() {
        return Err(format!(
            "python --version failed with status {}",
            output.status
        ));
    }
    if output.stdout.is_empty() {
        return Err("python --version printed nothing".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    /// Fetcher backed by an in-memory URL -> bytes table. Returns a body (with
    /// an ETag) for a routed URL and a 304 whenever a conditional ETag is sent.
    #[derive(Clone)]
    struct FakeFetch {
        routes: Arc<HashMap<String, Vec<u8>>>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl FakeFetch {
        fn new(routes: HashMap<String, Vec<u8>>) -> Self {
            FakeFetch {
                routes: Arc::new(routes),
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }
        // Only the unix-gated install/reuse test reads this; on Windows the
        // fake node cannot run, so that test (and this helper) is unix-only.
        #[cfg(unix)]
        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    impl Fetch for FakeFetch {
        fn get(
            &self,
            url: &str,
            etag: Option<&str>,
            _stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
            self.calls.lock().unwrap().push(url.to_string());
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

    fn no_stop() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    /// A gzip-compressed tar carrying a single executable `node` shell script
    /// (printing a version) at `<bin_subdir>/node`.
    fn fake_node_targz(bin_subdir: &str) -> Vec<u8> {
        let script = b"#!/bin/sh\necho v99.99.0\n";
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, format!("{bin_subdir}/node"), &script[..])
            .unwrap();
        let tar_bytes = tar.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn fake_python_targz(bin_subdir: &str) -> Vec<u8> {
        let script = b"#!/bin/sh\necho 3.12.16\n";
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, format!("{bin_subdir}/python"), &script[..])
            .unwrap();
        let tar_bytes = tar.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wnx-runtime-{name}-{}-{:p}",
            std::process::id(),
            &name
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const TARGET: Target = Target {
        os: "linux",
        arch: "x86_64",
    };

    fn fake_build(sha256: &'static str) -> NodeBuild {
        NodeBuild {
            version: "v0.0.0-fake",
            url: "test://node.tar.gz",
            sha256,
            bin_subdir: "fakenode/bin",
        }
    }

    fn fake_python_build(sha256: &'static str) -> PythonBuild {
        PythonBuild {
            version: "3.12.16+20261110-fake",
            url: "test://python.tar.gz",
            sha256,
            bin_subdir: "fakepython/bin",
        }
    }

    // Installing runs the extracted `node --version` to validate the runtime;
    // the fake archive carries a `#!/bin/sh` stub, so this exercise is Unix-only.
    #[cfg(unix)]
    #[test]
    fn installs_once_then_reuses_without_redownloading() {
        let data = scratch("reuse");
        let archive = fake_node_targz("fakenode/bin");
        let sha: &'static str = Box::leak(manifest::sha256_hex(&archive).into_boxed_str());
        let build = fake_build(sha);
        let mut routes = HashMap::new();
        routes.insert(build.url.to_string(), archive);
        let fetch = FakeFetch::new(routes);

        let first = install_node(&data, TARGET, &build, &fetch, &no_stop()).unwrap();
        assert!(first.join("node").exists());
        assert_eq!(fetch.call_count(), 1);

        let second = install_node(&data, TARGET, &build, &fetch, &no_stop()).unwrap();
        assert_eq!(first, second);
        assert_eq!(fetch.call_count(), 1, "second call must not re-download");

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn checksum_mismatch_leaves_no_partial_install() {
        let data = scratch("badsha");
        let archive = fake_node_targz("fakenode/bin");
        let build = fake_build("0000000000000000000000000000000000000000000000000000000000000000");
        let mut routes = HashMap::new();
        routes.insert(build.url.to_string(), archive);
        let fetch = FakeFetch::new(routes);

        let err = install_node(&data, TARGET, &build, &fetch, &no_stop()).unwrap_err();
        assert!(err.contains("checksum mismatch"), "{err}");
        let dest = final_dir(&data, &build, TARGET);
        assert!(!dest.exists(), "a partial install was left at {dest:?}");

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn missing_route_fails_cleanly() {
        let data = scratch("noroute");
        let archive = fake_node_targz("fakenode/bin");
        let sha: &'static str = Box::leak(manifest::sha256_hex(&archive).into_boxed_str());
        let build = fake_build(sha);
        let fetch = FakeFetch::new(HashMap::new());
        assert!(install_node(&data, TARGET, &build, &fetch, &no_stop()).is_err());
        assert!(!final_dir(&data, &build, TARGET).exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn ensure_python_reports_an_unpinned_target() {
        let data = scratch("py-unpinned");
        let target = Target {
            os: "plan9",
            arch: "x86_64",
        };
        let err =
            ensure_python(&data, target, &FakeFetch::new(HashMap::new()), &no_stop()).unwrap_err();
        assert!(err.contains("no pinned Python build"), "{err}");
        let _ = std::fs::remove_dir_all(&data);
    }

    // Installing runs the extracted `python --version` to validate the runtime;
    // the fake archive carries a `#!/bin/sh` stub, so this exercise is Unix-only.
    #[cfg(unix)]
    #[test]
    fn installs_python_once_then_reuses_without_redownloading() {
        let data = scratch("py-reuse");
        let archive = fake_python_targz("fakepython/bin");
        let sha: &'static str = Box::leak(manifest::sha256_hex(&archive).into_boxed_str());
        let build = fake_python_build(sha);
        let mut routes = HashMap::new();
        routes.insert(build.url.to_string(), archive);
        let fetch = FakeFetch::new(routes);

        let first = install_python(&data, TARGET, &build, &fetch, &no_stop()).unwrap();
        assert!(first.join("python").exists());
        assert_eq!(fetch.call_count(), 1);

        let second = install_python(&data, TARGET, &build, &fetch, &no_stop()).unwrap();
        assert_eq!(first, second);
        assert_eq!(fetch.call_count(), 1, "second call must not re-download");

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_python_checksum_mismatch_leaves_no_partial_install() {
        let data = scratch("py-badsha");
        let archive = fake_python_targz("fakepython/bin");
        let build =
            fake_python_build("0000000000000000000000000000000000000000000000000000000000000000");
        let mut routes = HashMap::new();
        routes.insert(build.url.to_string(), archive);
        let fetch = FakeFetch::new(routes);

        let err = install_python(&data, TARGET, &build, &fetch, &no_stop()).unwrap_err();
        assert!(err.contains("checksum mismatch"), "{err}");
        let dest = final_python_dir(&data, &build, TARGET);
        assert!(!dest.exists(), "a partial install was left at {dest:?}");

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_missing_python_route_fails_cleanly() {
        let data = scratch("py-noroute");
        let archive = fake_python_targz("fakepython/bin");
        let sha: &'static str = Box::leak(manifest::sha256_hex(&archive).into_boxed_str());
        let build = fake_python_build(sha);
        let fetch = FakeFetch::new(HashMap::new());
        assert!(install_python(&data, TARGET, &build, &fetch, &no_stop()).is_err());
        assert!(!final_python_dir(&data, &build, TARGET).exists());
        let _ = std::fs::remove_dir_all(&data);
    }
}
