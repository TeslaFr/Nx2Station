//! Pinned private Node and Python runtime builds, target detection and checksums.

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

/// One pinned, checksummed Python archive (python-build-standalone cpython).
#[cfg_attr(not(test), expect(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub struct PythonBuild {
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// Path from the extracted archive root to the directory holding `python`.
    pub bin_subdir: &'static str,
}

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_VERSION: &str = "3.12.16+20261110";

// The Python interpreter sits in `python/bin` on Unix; the Windows archive
// places `python.exe` at the `python/` root, so `bin_subdir` is just `python`.
#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_LINUX_X64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-x86_64-unknown-linux-gnu-install_only.tar.gz",
    sha256: "c2f87d4b4e8db3abddb0f116c6ccfc503d0cbdbb9ee8faacddad1b679ec12e99",
    bin_subdir: "python/bin",
};

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_LINUX_ARM64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-aarch64-unknown-linux-gnu-install_only.tar.gz",
    sha256: "4792f81750282597fb2a3389fe18b945ed2ba6aad5e45ad406d122c58cb33081",
    bin_subdir: "python/bin",
};

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_MACOS_X64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-x86_64-apple-darwin-install_only.tar.gz",
    sha256: "83f2922437e6d546d0fcdb8c11f150a8e52787e8d9ea8651b1974e20908eb1bc",
    bin_subdir: "python/bin",
};

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_MACOS_ARM64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-aarch64-apple-darwin-install_only.tar.gz",
    sha256: "e956e60bc9465d577ef8062059aa05cd3a2665b4b8678a2ed24e432368330b8f",
    bin_subdir: "python/bin",
};

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_WINDOWS_X64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-x86_64-pc-windows-msvc-install_only.tar.gz",
    sha256: "e23fe5b16926de1d81661b1a97352e89fb167549c55a6825796ccd0f32ec7f1b",
    bin_subdir: "python",
};

#[cfg_attr(not(test), expect(dead_code))]
const PYTHON_WINDOWS_ARM64: PythonBuild = PythonBuild {
    version: PYTHON_VERSION,
    url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-3.12.16+20261110-aarch64-pc-windows-msvc-install_only.tar.gz",
    sha256: "7122bf62a0cf601527ba62e19ca715d64db86b269765da23937e9ac7f968f39c",
    bin_subdir: "python",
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

/// The pinned Python build for `target`, if any.
#[cfg_attr(not(test), expect(dead_code))]
pub fn python_build(target: Target) -> Option<&'static PythonBuild> {
    match (target.os, target.arch) {
        ("linux", "x86_64") => Some(&PYTHON_LINUX_X64),
        ("linux", "aarch64") => Some(&PYTHON_LINUX_ARM64),
        ("macos", "x86_64") => Some(&PYTHON_MACOS_X64),
        ("macos", "aarch64") => Some(&PYTHON_MACOS_ARM64),
        ("windows", "x86_64") => Some(&PYTHON_WINDOWS_X64),
        ("windows", "aarch64") => Some(&PYTHON_WINDOWS_ARM64),
        _ => None,
    }
}

/// Whether an installed Python (major, minor) version meets an optional minimum.
#[cfg_attr(not(test), expect(dead_code))]
pub fn satisfies_python(installed: (u32, u32), minimum: Option<(u32, u32)>) -> bool {
    minimum.is_none_or(|min| installed >= min)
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

    #[test]
    fn a_python_build_is_pinned_for_every_supported_target() {
        let cases = [
            (
                Target {
                    os: "linux",
                    arch: "x86_64",
                },
                "python/bin",
            ),
            (
                Target {
                    os: "linux",
                    arch: "aarch64",
                },
                "python/bin",
            ),
            (
                Target {
                    os: "macos",
                    arch: "x86_64",
                },
                "python/bin",
            ),
            (
                Target {
                    os: "macos",
                    arch: "aarch64",
                },
                "python/bin",
            ),
            (
                Target {
                    os: "windows",
                    arch: "x86_64",
                },
                "python",
            ),
            (
                Target {
                    os: "windows",
                    arch: "aarch64",
                },
                "python",
            ),
        ];
        for (target, bin_subdir) in cases {
            let build = python_build(target).unwrap();
            assert!(build.url.starts_with(
                "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/"
            ));
            assert!(build.url.ends_with("-install_only.tar.gz"));
            assert!(build.url.contains(build.version));
            assert_eq!(build.sha256.len(), 64);
            assert_eq!(build.bin_subdir, bin_subdir);
        }
        assert!(
            python_build(Target {
                os: "plan9",
                arch: "x86_64"
            })
            .is_none()
        );
    }

    #[test]
    fn a_python_build_is_pinned_to_exact_urls_and_checksums() {
        let cases = [
            (
                "x86_64-unknown-linux-gnu",
                "c2f87d4b4e8db3abddb0f116c6ccfc503d0cbdbb9ee8faacddad1b679ec12e99",
            ),
            (
                "aarch64-unknown-linux-gnu",
                "4792f81750282597fb2a3389fe18b945ed2ba6aad5e45ad406d122c58cb33081",
            ),
            (
                "x86_64-apple-darwin",
                "83f2922437e6d546d0fcdb8c11f150a8e52787e8d9ea8651b1974e20908eb1bc",
            ),
            (
                "aarch64-apple-darwin",
                "e956e60bc9465d577ef8062059aa05cd3a2665b4b8678a2ed24e432368330b8f",
            ),
            (
                "x86_64-pc-windows-msvc",
                "e23fe5b16926de1d81661b1a97352e89fb167549c55a6825796ccd0f32ec7f1b",
            ),
            (
                "aarch64-pc-windows-msvc",
                "7122bf62a0cf601527ba62e19ca715d64db86b269765da23937e9ac7f968f39c",
            ),
        ];
        for (triplet, sha256) in cases {
            let target = Target {
                os: match triplet.contains("linux") {
                    true => "linux",
                    false if triplet.contains("darwin") => "macos",
                    _ => "windows",
                },
                arch: if triplet.starts_with("x86_64") {
                    "x86_64"
                } else {
                    "aarch64"
                },
            };
            let build = python_build(target).unwrap();
            let url = format!(
                "https://github.com/astral-sh/python-build-standalone/releases/download/20261110/cpython-{}-{triplet}-install_only.tar.gz",
                build.version
            );
            assert_eq!(build.url, url);
            assert_eq!(build.sha256, sha256);
        }
    }

    #[test]
    fn python_minimum_is_a_major_minor_floor() {
        assert!(satisfies_python((3, 12), Some((3, 10))));
        assert!(satisfies_python((3, 10), Some((3, 10))));
        assert!(satisfies_python((3, 12), None));
        assert!(!satisfies_python((3, 9), Some((3, 10))));
        assert!(!satisfies_python((2, 7), Some((3, 0))));
    }
}
