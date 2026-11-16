//! Provisions a script's project tree: download (or conditionally refresh via a
//! stored ETag) the source archive and extract it under `projects/<id>/`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::archive;
use super::config::Source;
use super::fetch::{Fetch, Fetched};

/// Directory holding the extracted project for `id`.
fn project_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("projects").join(id)
}

/// Sidecar file storing the last archive ETag for `id`.
fn etag_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("projects").join(format!("{id}.etag"))
}

/// The download URL for a source. For a GitHub repo we use the generic
/// `/<owner>/<repo>/archive/<ref>.zip` form, which GitHub resolves for a
/// branch, tag or commit alike (so the ref kind need not be known here).
fn archive_url(source: &Source) -> String {
    match source {
        Source::Zip { url } => url.clone(),
        Source::Repo { url, reference } => {
            let base = url.trim_end_matches('/').trim_end_matches(".git");
            format!("{base}/archive/{reference}.zip")
        }
    }
}

/// Ensure the project for `id` is present under `projects/<id>/`.
///
/// With `update` false an existing install is kept as-is and nothing is
/// fetched. With `update` true the stored ETag is sent; a `NotModified`
/// response keeps the existing files, while a new body replaces them.
pub fn ensure(
    data_dir: &Path,
    id: &str,
    source: &Source,
    fetch: &dyn Fetch,
    stop: &Arc<AtomicBool>,
    update: bool,
) -> Result<PathBuf, String> {
    let dir = project_dir(data_dir, id);
    let installed = dir.is_dir();
    if installed && !update {
        return Ok(dir);
    }

    // Only a present install may be conditionally refreshed. A missing project
    // dir must be (re)fetched unconditionally, even with `update`, so a stale
    // ETag sidecar can never yield a `NotModified` for files that are not there.
    let stored = if update && installed {
        std::fs::read_to_string(etag_path(data_dir, id))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let url = archive_url(source);
    match fetch.get(&url, stored.as_deref(), stop)? {
        Fetched::NotModified => {
            // The server confirmed the stored copy is current; keep the files,
            // but only if they are actually present.
            if dir.is_dir() {
                Ok(dir)
            } else {
                Err(format!(
                    "server reported {} unchanged, but the project is missing",
                    dir.display()
                ))
            }
        }
        Fetched::Body { bytes, etag } => {
            install_zip(data_dir, id, &bytes)?;
            let etag_file = etag_path(data_dir, id);
            match etag {
                Some(tag) => {
                    std::fs::write(&etag_file, tag).map_err(|e| e.to_string())?;
                }
                None => {
                    let _ = std::fs::remove_file(&etag_file);
                }
            }
            Ok(dir)
        }
    }
}

/// Extract `bytes` (a zip) into a fresh temp dir, flatten a single top-level
/// directory (as GitHub archives nest one), then swap it into `projects/<id>/`.
fn install_zip(data_dir: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    let projects = data_dir.join("projects");
    std::fs::create_dir_all(&projects).map_err(|e| e.to_string())?;
    let temp = projects.join(format!(".tmp-{id}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);

    let dir = project_dir(data_dir, id);
    let result = (|| -> Result<(), String> {
        archive::extract_zip(bytes, &temp)?;
        let root = single_child_dir(&temp)?.unwrap_or_else(|| temp.clone());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&root, &dir)
            .map_err(|e| format!("cannot install project into {}: {e}", dir.display()))?;
        Ok(())
    })();

    let _ = std::fs::remove_dir_all(&temp);
    result
}

/// If `dir` contains exactly one entry and it is a directory, return it.
fn single_child_dir(dir: &Path) -> Result<Option<PathBuf>, String> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        entries.push(entry.map_err(|e| e.to_string())?.path());
    }
    if entries.len() == 1 && entries[0].is_dir() {
        Ok(Some(entries.remove(0)))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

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

    /// A zip with a single top-level directory `top/` holding `package.json`
    /// (mimicking a GitHub source archive).
    fn fake_zip(top: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file(format!("{top}/package.json"), opts).unwrap();
        w.write_all(b"{\"name\":\"fake\"}").unwrap();
        w.finish().unwrap().into_inner()
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wnx-project-{name}-{}-{:p}",
            std::process::id(),
            &name
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn github_url_is_the_generic_archive_form() {
        let url = archive_url(&Source::Repo {
            url: "https://github.com/o/r".into(),
            reference: "main".into(),
        });
        assert_eq!(url, "https://github.com/o/r/archive/main.zip");
    }

    #[test]
    fn installs_and_flattens_single_top_level_dir() {
        let data = scratch("flatten");
        let source = Source::Zip {
            url: "test://proj.zip".into(),
        };
        let mut routes = HashMap::new();
        routes.insert("test://proj.zip".to_string(), fake_zip("proj-main"));
        let fetch = FakeFetch::new(routes);

        let dir = ensure(&data, "scriptid", &source, &fetch, &no_stop(), false).unwrap();
        assert!(
            dir.join("package.json").is_file(),
            "top-level dir was not flattened"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn update_false_after_install_does_not_refetch() {
        let data = scratch("noupdate");
        let source = Source::Zip {
            url: "test://proj.zip".into(),
        };
        let mut routes = HashMap::new();
        routes.insert("test://proj.zip".to_string(), fake_zip("proj-main"));
        let fetch = FakeFetch::new(routes);

        ensure(&data, "sid", &source, &fetch, &no_stop(), false).unwrap();
        assert_eq!(fetch.call_count(), 1);
        ensure(&data, "sid", &source, &fetch, &no_stop(), false).unwrap();
        assert_eq!(fetch.call_count(), 1, "update:false must not refetch");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn update_true_with_missing_dir_refetches_unconditionally() {
        let data = scratch("missingdir");
        let source = Source::Zip {
            url: "test://proj.zip".into(),
        };
        let mut routes = HashMap::new();
        routes.insert("test://proj.zip".to_string(), fake_zip("proj-main"));
        let fetch = FakeFetch::new(routes);

        // A stale ETag sidecar exists but the project dir does not: the request
        // must go out unconditionally, so the fake returns a body (not a 304).
        std::fs::create_dir_all(data.join("projects")).unwrap();
        std::fs::write(etag_path(&data, "sid"), "\"stale\"").unwrap();
        assert!(!project_dir(&data, "sid").exists());

        let dir = ensure(&data, "sid", &source, &fetch, &no_stop(), true).unwrap();
        assert!(
            dir.join("package.json").is_file(),
            "a missing dir must be refetched even with a stale ETag"
        );
        assert_eq!(fetch.call_count(), 1);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn update_true_not_modified_keeps_files() {
        let data = scratch("keep");
        let source = Source::Zip {
            url: "test://proj.zip".into(),
        };
        let mut routes = HashMap::new();
        routes.insert("test://proj.zip".to_string(), fake_zip("proj-main"));
        let fetch = FakeFetch::new(routes);

        let dir = ensure(&data, "sid", &source, &fetch, &no_stop(), false).unwrap();
        assert!(dir.join("package.json").is_file());
        assert_eq!(fetch.call_count(), 1);

        // update:true sends the stored ETag; the fake answers 304.
        let again = ensure(&data, "sid", &source, &fetch, &no_stop(), true).unwrap();
        assert_eq!(again, dir);
        assert_eq!(fetch.call_count(), 2, "update:true must send a request");
        assert!(
            again.join("package.json").is_file(),
            "NotModified must keep the existing files"
        );
        let _ = std::fs::remove_dir_all(&data);
    }
}
