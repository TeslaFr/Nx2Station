//! Pinned private Node runtime builds, target detection and checksums.

use sha2::{Digest, Sha256};

/// An operating system and CPU architecture a Node build exists for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub os: &'static str,
    pub arch: &'static str,
}

/// One pinned, checksummed Node archive.
#[derive(Debug, PartialEq, Eq)]
pub struct NodeBuild {
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// Path from the extracted archive root to the directory holding `node`.
    pub bin_subdir: &'static str,
}

const NODE_LINUX_X64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-linux-x64.tar.gz",
    sha256: "061ec3e3062115705b56b51fa9cc330ab50d34b6969387d4e4b1a50c6809acc2",
    bin_subdir: "node-v24.22.3-linux-x64/bin",
};

const NODE_LINUX_ARM64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-linux-arm64.tar.gz",
    sha256: "261af2af250dfd7e9f25cf151d1b2713a0adf8f10a9ad116c4947f68627affe8",
    bin_subdir: "node-v24.22.3-linux-arm64/bin",
};

const NODE_MACOS_X64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-darwin-x64.tar.gz",
    sha256: "977614af0504c81045e7fd85596dbca0e5f951b96681516dadafedcca8c447f7",
    bin_subdir: "node-v24.22.3-darwin-x64/bin",
};

const NODE_MACOS_ARM64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-darwin-arm64.tar.gz",
    sha256: "ff6e17d4874b76d272212b908cc020d6e815fba5a6c7eaaa06add725840307fd",
    bin_subdir: "node-v24.22.3-darwin-arm64/bin",
};

// Windows Node ships as a `.zip` whose root folder holds `node.exe` and
// `npm.cmd` directly (no `bin/` subdir), so `bin_subdir` is that root folder.
const NODE_WINDOWS_X64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-win-x64.zip",
    sha256: "e612af99f626ab415ea225af6bce5c971feb448cb5cae250bb1c3fa50c5f7d9f",
    bin_subdir: "node-v24.22.3-win-x64",
};

const NODE_WINDOWS_ARM64: NodeBuild = NodeBuild {
    version: "v24.22.3",
    url: "https://nodejs.org/dist/v24.22.3/node-v24.22.3-win-arm64.zip",
    sha256: "b3cc74a295b39d4f273271e96f58c06dd2b35757ca12abec64c7d0598b434f14",
    bin_subdir: "node-v24.22.3-win-arm64",
};

/// The host target, or `None` where no Node build is pinned yet.
pub fn current_target() -> Option<Target> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        "windows" => "windows",
        _ => return None,
    };
    Some(Target { os, arch })
}

/// The pinned Node build for `target`, if any.
pub fn node_build(target: Target) -> Option<&'static NodeBuild> {
    match (target.os, target.arch) {
        ("linux", "x86_64") => Some(&NODE_LINUX_X64),
        ("linux", "aarch64") => Some(&NODE_LINUX_ARM64),
        ("macos", "x86_64") => Some(&NODE_MACOS_X64),
        ("macos", "aarch64") => Some(&NODE_MACOS_ARM64),
        ("windows", "x86_64") => Some(&NODE_WINDOWS_X64),
        ("windows", "aarch64") => Some(&NODE_WINDOWS_ARM64),
        _ => None,
    }
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether an installed Node major version meets an optional minimum.
pub fn satisfies(installed_major: u32, minimum: Option<u32>) -> bool {
    minimum.is_none_or(|min| installed_major >= min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_a_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_linux_node_build_is_pinned_and_consistent() {
        for arch in ["x86_64", "aarch64"] {
            let build = node_build(Target { os: "linux", arch }).unwrap();
            assert!(build.url.ends_with(".tar.gz"));
            assert_eq!(build.sha256.len(), 64);
            assert!(build.url.contains(build.version));
            let node_arch = if arch == "x86_64" { "x64" } else { "arm64" };
            assert_eq!(
                build.bin_subdir,
                format!("node-{}-linux-{node_arch}/bin", build.version)
            );
            assert!(build.url.ends_with(&format!("-linux-{node_arch}.tar.gz")));
        }
    }

    #[test]
    fn a_macos_node_build_is_pinned_and_consistent() {
        for arch in ["x86_64", "aarch64"] {
            let build = node_build(Target { os: "macos", arch }).unwrap();
            assert!(build.url.ends_with(".tar.gz"));
            assert_eq!(build.sha256.len(), 64);
            assert!(build.url.contains(build.version));
            let node_arch = if arch == "x86_64" { "x64" } else { "arm64" };
            assert_eq!(
                build.bin_subdir,
                format!("node-{}-darwin-{node_arch}/bin", build.version)
            );
            assert!(build.url.ends_with(&format!("-darwin-{node_arch}.tar.gz")));
        }
    }

    #[test]
    fn a_windows_node_build_is_pinned_and_consistent() {
        for arch in ["x86_64", "aarch64"] {
            let build = node_build(Target {
                os: "windows",
                arch,
            })
            .unwrap();
            assert!(build.url.ends_with(".zip"));
            assert_eq!(build.sha256.len(), 64);
            assert!(build.url.contains(build.version));
            let node_arch = if arch == "x86_64" { "x64" } else { "arm64" };
            // The Windows bin_subdir is the extracted root folder itself (no /bin).
            assert_eq!(
                build.bin_subdir,
                format!("node-{}-win-{node_arch}", build.version)
            );
            assert!(build.url.ends_with(&format!("-win-{node_arch}.zip")));
        }
    }

    #[test]
    fn the_host_target_has_a_pinned_build() {
        if cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )) {
            let target = current_target().expect("supported x86_64/aarch64 host");
            assert!(node_build(target).is_some());
        }
    }

    #[test]
    fn minimum_node_version_is_a_floor() {
        assert!(satisfies(22, Some(20)));
        assert!(satisfies(20, None));
        assert!(!satisfies(18, Some(20)));
    }
}
