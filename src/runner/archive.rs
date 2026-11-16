//! Slip-safe extraction of `.tar.gz` and `.zip` archives.
//!
//! Every entry path is validated before anything is written: absolute paths
//! and any `..` component make the whole extraction fail.

use std::collections::HashSet;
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

/// Tracks validated entries so symlinks cannot be abused.
///
/// Invariants enforced (all lexical, no filesystem access):
/// - no entry is ever written at or beneath a symlink entry of the same
///   archive, so every real parent directory equals its lexical one;
/// - a symlink target is relative, may only climb with LEADING `..`
///   components (never `..` after a normal component, which could step out
///   through another symlink), and must not climb above `dest` from the
///   link's own parent directory.
#[derive(Default)]
struct Guard {
    symlinks: HashSet<PathBuf>,
    seen: Vec<PathBuf>,
}

impl Guard {
    /// Register a non-link entry (file or directory) at `target`.
    fn entry(&mut self, target: &Path) -> Result<(), String> {
        if target.ancestors().any(|a| self.symlinks.contains(a)) {
            return Err(format!(
                "entry written through a symlink: {}",
                target.display()
            ));
        }
        self.seen.push(target.to_path_buf());
        Ok(())
    }

    /// Register a symlink at `target` (path inside dest) with link text
    /// `link`. `dest` is the extraction root.
    fn symlink(&mut self, dest: &Path, target: &Path, link: &str) -> Result<(), String> {
        if target.ancestors().any(|a| self.symlinks.contains(a))
            || self.seen.iter().any(|p| p.starts_with(target))
        {
            return Err(format!(
                "symlink conflicts with another entry: {}",
                target.display()
            ));
        }
        // Depth of the link's parent directory below dest.
        let rel = target.strip_prefix(dest).map_err(|e| e.to_string())?;
        let mut depth = rel.components().count().saturating_sub(1);
        let bad = || format!("unsafe symlink target: {} -> {link}", target.display());
        if link.is_empty() || link.starts_with('/') || link.starts_with('\\') {
            return Err(bad());
        }
        let mut seen_normal = false;
        for part in link.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    if seen_normal || depth == 0 {
                        return Err(bad());
                    }
                    depth -= 1;
                }
                n => {
                    // A Windows drive prefix such as `C:` is not relative.
                    if n.len() == 2 && n.ends_with(':') {
                        return Err(bad());
                    }
                    seen_normal = true;
                }
            }
        }
        if !seen_normal {
            // Pointing at an ancestor directory itself is never needed.
            return Err(bad());
        }
        self.symlinks.insert(target.to_path_buf());
        Ok(())
    }
}

#[cfg(unix)]
fn write_symlink(path: &Path, link: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::os::unix::fs::symlink(link, path).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_symlink(_path: &Path, _link: &str) -> Result<(), String> {
    Err("symlinks are not supported on this platform".into())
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
/// All entry paths and symlink targets are validated before any file is
/// written. Contained relative symlinks are allowed; hardlinks and other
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
        let mut guard = Guard::default();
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
            if kind.is_symlink() {
                let link = entry
                    .link_name()
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("symlink without target: {name}"))?
                    .to_string_lossy()
                    .into_owned();
                guard.symlink(dest, &target, &link)?;
                if pass == 1 {
                    write_symlink(&target, &link)?;
                }
            } else if kind.is_dir() {
                guard.entry(&target)?;
                if pass == 1 {
                    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                }
            } else if kind.is_file() {
                guard.entry(&target)?;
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
/// All entry paths and symlink targets are validated before any file is
/// written. Contained relative symlinks are allowed.
#[cfg_attr(not(test), expect(dead_code))]
pub fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    use std::io::Read;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut ar = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    // Pass 1: validate every entry. Each plan item is (path, symlink text).
    let mut guard = Guard::default();
    let mut plan: Vec<(PathBuf, Option<String>)> = Vec::new();
    for i in 0..ar.len() {
        let mut f = ar.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.into_owned();
        let target = safe_join(dest, &name)?;
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            let mut link = String::new();
            f.read_to_string(&mut link)
                .map_err(|e| format!("symlink target of {name}: {e}"))?;
            guard.symlink(dest, &target, &link)?;
            plan.push((target, Some(link)));
        } else {
            guard.entry(&target)?;
            plan.push((target, None));
        }
    }
    // Pass 2: write.
    for (i, (target, link)) in plan.into_iter().enumerate() {
        if let Some(link) = link {
            write_symlink(&target, &link)?;
            continue;
        }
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
    use std::io::{Read, Write};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wnx-archive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Build a tar.gz; header paths are written raw so `..`/absolute work.
    fn build_tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let v: Vec<_> = entries
            .iter()
            .map(|(p, d, m)| (*p, *d, *m, b'0', ""))
            .collect();
        build_tar_raw(&v)
    }

    /// Entries are (path, data, mode, typeflag, linkname).
    fn build_tar_raw(entries: &[(&str, &[u8], u32, u8, &str)]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        for (path, data, mode, flag, link) in entries {
            let mut h = [0u8; 512];
            h[157..157 + link.len()].copy_from_slice(link.as_bytes());
            h[..path.len()].copy_from_slice(path.as_bytes());
            h[100..108].copy_from_slice(format!("{:07o}\0", mode).as_bytes());
            h[108..116].copy_from_slice(b"0000000\0");
            h[116..124].copy_from_slice(b"0000000\0");
            h[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
            h[136..148].copy_from_slice(b"00000000000\0");
            h[148..156].copy_from_slice(b"        ");
            h[156] = *flag;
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

    /// A zip with a regular file `b/file` plus the given symlink entries.
    fn build_zip_links(links: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default().unix_permissions(0o644);
        w.start_file("b/file", opts).unwrap();
        w.write_all(b"data").unwrap();
        for (name, target) in links {
            w.add_symlink(*name, *target, opts).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn tar_links(links: &[(&str, &str)]) -> Vec<u8> {
        let mut v: Vec<(&str, &[u8], u32, u8, &str)> = vec![("b/file", b"data", 0o644, b'0', "")];
        for (name, target) in links {
            v.push((*name, b"", 0o777, b'2', *target));
        }
        build_tar_raw(&v)
    }

    fn dir_is_empty(d: &Path) -> bool {
        std::fs::read_dir(d).unwrap().next().is_none()
    }

    #[cfg(unix)]
    fn assert_link_ok(dest: &Path) {
        let l = dest.join("a/link");
        assert!(std::fs::symlink_metadata(&l).unwrap().is_symlink());
        assert_eq!(std::fs::read(&l).unwrap(), b"data");
    }

    #[cfg(unix)]
    #[test]
    fn tar_gz_allows_contained_symlink() {
        let root = scratch("tgz-link");
        let dest = root.join("out");
        extract_tar_gz(&tar_links(&[("a/link", "../b/file")]), &dest).unwrap();
        assert_link_ok(&dest);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn zip_allows_contained_symlink() {
        let root = scratch("zip-link");
        let dest = root.join("out");
        extract_zip(&build_zip_links(&[("a/link", "../b/file")]), &dest).unwrap();
        assert_link_ok(&dest);
        let _ = std::fs::remove_dir_all(&root);
    }

    const BAD_LINKS: &[&str] = &[
        "/etc/passwd",
        "../../../../etc/passwd",
        "../../etc/passwd",
        "../b/../../x",
        "C:/x",
        "..",
    ];

    #[test]
    fn symlinks_with_unsafe_targets_are_rejected_without_writing() {
        for bad in BAD_LINKS {
            // `a/link` sits one level below dest, so `../../` escapes.
            let root = scratch("link-bad");
            let dest = root.join("out");
            assert!(
                extract_tar_gz(&tar_links(&[("a/link", bad)]), &dest).is_err(),
                "tar {bad}"
            );
            assert!(dir_is_empty(&dest), "tar wrote for {bad}");
            assert_untouched(&root, &dest);
            let _ = std::fs::remove_dir_all(&root);

            let root = scratch("link-bad-zip");
            let dest = root.join("out");
            assert!(
                extract_zip(&build_zip_links(&[("a/link", bad)]), &dest).is_err(),
                "zip {bad}"
            );
            assert!(dir_is_empty(&dest), "zip wrote for {bad}");
            assert_untouched(&root, &dest);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn entries_through_a_symlink_and_hardlinks_are_rejected() {
        let root = scratch("link-through");
        let dest = root.join("out");
        let a = build_tar_raw(&[
            ("d/l", b"", 0o777, b'2', "../x/y"),
            ("d/l/f", b"1", 0o644, b'0', ""),
        ]);
        assert!(extract_tar_gz(&a, &dest).is_err());
        assert!(dir_is_empty(&dest));
        let a = build_tar_raw(&[("h", b"", 0o644, b'1', "b/file")]);
        assert!(extract_tar_gz(&a, &dest).is_err());
        assert!(dir_is_empty(&dest));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "downloads the real pinned Node tarball"]
    fn real_node_tarball_extracts_with_npm_symlink() {
        let target = crate::runner::manifest::current_target().expect("target");
        let build = crate::runner::manifest::node_build(target).expect("build");
        let mut body = Vec::new();
        ureq::get(build.url)
            .call()
            .unwrap()
            .into_body()
            .into_reader()
            .read_to_end(&mut body)
            .unwrap();
        assert_eq!(crate::runner::manifest::sha256_hex(&body), build.sha256);
        let root = scratch("real-node");
        let dest = root.join("out");
        extract_tar_gz(&body, &dest).unwrap();
        let top = std::fs::read_dir(&dest)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let npm = top.join("bin/npm");
        assert!(std::fs::symlink_metadata(&npm).unwrap().is_symlink());
        let real = std::fs::canonicalize(&npm).unwrap();
        assert!(real.starts_with(std::fs::canonicalize(&dest).unwrap()));
        assert!(top.join("bin/node").exists());
        let _ = std::fs::remove_dir_all(&root);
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
