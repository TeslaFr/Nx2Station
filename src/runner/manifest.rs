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

/// The host target, or `None` where no Node build is pinned yet (Linux only for now).
#[cfg_attr(not(test), expect(dead_code))]
pub fn current_target() -> Option<Target> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    (std::env::consts::OS == "linux").then_some(Target { os: "linux", arch })
}

/// The pinned Node build for `target`, if any.
#[cfg_attr(not(test), expect(dead_code))]
pub fn node_build(target: Target) -> Option<&'static NodeBuild> {
    match (target.os, target.arch) {
        ("linux", "x86_64") => Some(&NODE_LINUX_X64),
        ("linux", "aarch64") => Some(&NODE_LINUX_ARM64),
        _ => None,
    }
}

/// Lowercase hex SHA-256 of `bytes`.
#[cfg_attr(not(test), expect(dead_code))]
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether an installed Node major version meets an optional minimum.
#[cfg_attr(not(test), expect(dead_code))]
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
    fn the_host_target_has_a_pinned_build_on_linux() {
        if cfg!(target_os = "linux") {
            let target = current_target().expect("linux x86_64/aarch64 host");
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
