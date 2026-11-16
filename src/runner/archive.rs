//! Slip-safe extraction of `.tar.gz` and `.zip` archives.
//!
//! Every entry path is validated before anything is written: absolute paths
//! and any `..` component make the whole extraction fail.

use std::path::{Component, Path, PathBuf};

/// Validate an entry path: relative, no `..`, no root/prefix. Returns the
/// path joined under `dest`.
fn safe_join(dest: &Path, raw: &str) -> Result<PathBuf, String> {
    let p = Path::new(raw);
    let mut out = dest.to_path_buf();
    for c in p.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return Err(format!("unsafe archive entry path: {raw}")),
        }
    }
    // Also treat backslash as a separator, as Windows extraction would.
    if raw.split(['/', '\\']).any(|s| s == "..") {
        return Err(format!("unsafe archive entry path: {raw}"));
    }
    Ok(out)
}

fn write_file(path: &Path, data: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if let Some(m) = mode {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(m & 0o777))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// Extract a gzip-compressed tar archive into `dest`.
///
/// All entry paths are validated before any file is written. Links and other
/// special entries are rejected.
#[cfg_attr(not(test), expect(dead_code))]
pub fn extract_tar_gz(bytes: &[u8], dest: &Path) -> Result<(), String> {
    use std::io::Read;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .read_to_end(&mut raw)
        .map_err(|e| format!("gzip: {e}"))?;

    // Pass 1: validate everything. Pass 2: write.
    for pass in 0..2 {
        let mut ar = tar::Archive::new(raw.as_slice());
        for entry in ar.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let name = entry
                .path()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let target = safe_join(dest, &name)?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                if pass == 1 {
                    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                }
            } else if kind.is_file() {
                if pass == 1 {
                    let mode = entry.header().mode().ok();
                    let mut data = Vec::new();
                    entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
                    write_file(&target, &data, mode)?;
                }
            } else if matches!(
                kind,
                tar::EntryType::XGlobalHeader
                    | tar::EntryType::XHeader
                    | tar::EntryType::GNULongName
                    | tar::EntryType::GNULongLink
            ) {
                // Metadata records, handled by the tar crate.
            } else {
                return Err(format!("unsupported archive entry type for {name}"));
            }
        }
    }
    Ok(())
}

/// Extract a zip archive into `dest`.
///
/// All entry paths are validated before any file is written. Symlinks are
/// rejected.
#[cfg_attr(not(test), expect(dead_code))]
pub fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    use std::io::Read;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut ar = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut targets = Vec::new();
    for i in 0..ar.len() {
        let f = ar.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.into_owned();
        let target = safe_join(dest, &name)?;
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(format!("symlink in archive: {name}"));
        }
        targets.push(target);
    }
    for (i, target) in targets.into_iter().enumerate() {
        let mut f = ar.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        let mode = f.unix_mode();
        let mut data = Vec::new();
        f.read_to_end(&mut data).map_err(|e| e.to_string())?;
        write_file(&target, &data, mode)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wnx-archive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Build a tar.gz; header paths are written raw so `..`/absolute work.
    fn build_tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        for (path, data, mode) in entries {
            let mut h = [0u8; 512];
            h[..path.len()].copy_from_slice(path.as_bytes());
            h[100..108].copy_from_slice(format!("{:07o}\0", mode).as_bytes());
            h[108..116].copy_from_slice(b"0000000\0");
            h[116..124].copy_from_slice(b"0000000\0");
            h[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
            h[136..148].copy_from_slice(b"00000000000\0");
            h[148..156].copy_from_slice(b"        ");
            h[156] = b'0';
            h[257..263].copy_from_slice(b"ustar\0");
            h[263..265].copy_from_slice(b"00");
            let sum: u32 = h.iter().map(|b| *b as u32).sum();
            h[148..156].copy_from_slice(format!("{:06o}\0 ", sum).as_bytes());
            tar_bytes.extend_from_slice(&h);
            tar_bytes.extend_from_slice(data);
            tar_bytes.resize(tar_bytes.len().div_ceil(512) * 512, 0);
        }
        tar_bytes.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn build_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (path, data, mode) in entries {
            let opts = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
            w.start_file(*path, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn check_tree(dest: &Path) {
        assert_eq!(std::fs::read(dest.join("a/b.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(dest.join("bin/node")).unwrap(), b"#!x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(dest.join("bin/node"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(m & 0o111, 0o111, "exec bit lost: {m:o}");
            let m = std::fs::metadata(dest.join("a/b.txt"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(m & 0o111, 0, "plain file became executable");
        }
    }

    const GOOD: &[(&str, &[u8], u32)] =
        &[("a/b.txt", b"hello", 0o644), ("bin/node", b"#!x", 0o755)];

    #[test]
    fn tar_gz_extracts_tree_and_exec_bit() {
        let root = scratch("tgz-ok");
        let dest = root.join("out");
        extract_tar_gz(&build_tar_gz(GOOD), &dest).unwrap();
        check_tree(&dest);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zip_extracts_tree_and_exec_bit() {
        let root = scratch("zip-ok");
        let dest = root.join("out");
        extract_zip(&build_zip(GOOD), &dest).unwrap();
        check_tree(&dest);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn assert_untouched(root: &Path, dest: &Path) {
        let names: Vec<_> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            names,
            vec![dest.file_name().unwrap().to_owned()],
            "stray files in parent"
        );
    }

    #[test]
    fn tar_gz_rejects_traversal_and_absolute() {
        for bad in ["../evil", "x/../../evil", "/tmp/wnx-abs-evil"] {
            let root = scratch("tgz-bad");
            let dest = root.join("out");
            let a = build_tar_gz(&[("ok.txt", b"1", 0o644), (bad, b"x", 0o644)]);
            assert!(extract_tar_gz(&a, &dest).is_err(), "{bad}");
            assert_untouched(&root, &dest);
            assert!(!Path::new("/tmp/wnx-abs-evil").exists());
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn zip_rejects_traversal_and_absolute() {
        for bad in ["../evil", "x/../../evil", "/tmp/wnx-abs-evil"] {
            let root = scratch("zip-bad");
            let dest = root.join("out");
            let a = build_zip(&[("ok.txt", b"1", 0o644), (bad, b"x", 0o644)]);
            assert!(extract_zip(&a, &dest).is_err(), "{bad}");
            assert_untouched(&root, &dest);
            assert!(!Path::new("/tmp/wnx-abs-evil").exists());
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
