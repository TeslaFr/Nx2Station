//! Script configuration model, parsed from a `scripts.yaml` document.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub source: Source,
    pub deps: Deps,
    pub pre: Vec<String>,
    pub exec: Vec<String>,
    pub post: Vec<String>,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Repo { url: String, reference: String },
    Zip { url: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deps {
    pub node: Option<u32>,
    // Parsed but intentionally unused until Python support lands.
    pub python: Option<(u32, u32)>,
}

/// One command or a list of commands, as written in the YAML.
#[derive(Deserialize)]
#[serde(untagged)]
enum Steps {
    One(String),
    Many(Vec<String>),
}

impl Steps {
    fn into_vec(self) -> Vec<String> {
        match self {
            Steps::One(step) => vec![step],
            Steps::Many(steps) => steps,
        }
    }
}

/// A version written either as a string ("3.11") or a bare number (3.11).
#[derive(Deserialize)]
#[serde(untagged)]
enum Version {
    Text(String),
    Number(f64),
}

#[derive(Deserialize)]
struct RawScript {
    name: String,
    repo: Option<String>,
    #[serde(rename = "ref")]
    reference: Option<String>,
    zip: Option<String>,
    node: Option<u32>,
    python: Option<Version>,
    #[serde(rename = "pre-exec")]
    pre: Option<Steps>,
    exec: Option<Steps>,
    #[serde(rename = "post-exec")]
    post: Option<Steps>,
    visible: Option<bool>,
}

#[derive(Deserialize)]
struct RawDocument {
    scripts: Vec<RawScript>,
}

/// Reference used when a repo entry does not name one.
const DEFAULT_REF: &str = "HEAD";

pub fn load_scripts(yaml: &str) -> Result<Vec<Script>, String> {
    let document: RawDocument =
        serde_norway::from_str(yaml).map_err(|error| format!("Invalid scripts.yaml: {error}"))?;
    document.scripts.into_iter().map(convert).collect()
}

fn convert(raw: RawScript) -> Result<Script, String> {
    let name = raw.name;
    let source = match (raw.repo, raw.zip) {
        (Some(url), None) => Source::Repo {
            url,
            reference: raw.reference.unwrap_or_else(|| DEFAULT_REF.to_owned()),
        },
        (None, Some(url)) => Source::Zip { url },
        (Some(_), Some(_)) => {
            return Err(format!(
                "Script '{name}': use either 'repo' or 'zip', not both"
            ));
        }
        (None, None) => return Err(format!("Script '{name}': missing 'repo' or 'zip'")),
    };
    let exec = raw.exec.map(Steps::into_vec).unwrap_or_default();
    if exec.is_empty() {
        return Err(format!("Script '{name}': missing 'exec'"));
    }
    let python = match raw.python {
        None => None,
        Some(version) => Some(parse_python(&name, version)?),
    };
    Ok(Script {
        id: script_id(&source),
        name,
        source,
        deps: Deps {
            node: raw.node,
            python,
        },
        pre: raw.pre.map(Steps::into_vec).unwrap_or_default(),
        exec,
        post: raw.post.map(Steps::into_vec).unwrap_or_default(),
        visible: raw.visible.unwrap_or(true),
    })
}

fn parse_python(name: &str, version: Version) -> Result<(u32, u32), String> {
    let text = match version {
        Version::Text(text) => text,
        Version::Number(number) => number.to_string(),
    };
    let invalid = || format!("Script '{name}': invalid python version '{text}'");
    let (major, minor) = text.split_once('.').unwrap_or((text.as_str(), "0"));
    match (major.trim().parse(), minor.trim().parse()) {
        (Ok(major), Ok(minor)) => Ok((major, minor)),
        _ => Err(invalid()),
    }
}

/// Stable, filesystem-safe id (`[a-z0-9-]`) derived from the source: a readable
/// slug of the URL plus a hash of the exact source so near-identical URLs
/// (or different refs) never collide.
fn script_id(source: &Source) -> String {
    let (url, key) = match source {
        Source::Repo { url, reference } => (url, format!("repo\n{url}\n{reference}")),
        Source::Zip { url } => (url, format!("zip\n{url}")),
    };
    let mut slug = String::new();
    for c in url.to_lowercase().chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if c != '-' || !slug.ends_with('-') {
            slug.push(c);
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(40).collect();
    let slug = slug.trim_end_matches('-');
    format!("{slug}-{:016x}", fnv1a64(key.as_bytes()))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub fn visible(scripts: &[Script]) -> impl Iterator<Item = &Script> {
    scripts.iter().filter(|script| script.visible)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
scripts:
  - name: CivSwitchFS
    repo: https://github.com/ItsNerisma/CivSwitchFS
    ref: main
    node: 20
    pre-exec: npm install
    exec: npm run send -- {IP}
  - name: kaiHEN
    repo: https://github.com/s8n/CivSwitchFS-kaiHEN
    ref: slop
    node: 20
    pre-exec: npm install
    exec: npm run send -- {IP}
    post-exec: node tools/kaihen.mjs {IP}
    visible: false
";

    #[test]
    fn parses_the_sample_scripts_with_defaults() {
        let scripts = load_scripts(SAMPLE).unwrap();
        assert_eq!(scripts.len(), 2);
        let first = &scripts[0];
        assert_eq!(first.name, "CivSwitchFS");
        assert!(matches!(&first.source, Source::Repo { reference, .. } if reference == "main"));
        assert_eq!(first.deps.node, Some(20));
        assert_eq!(first.pre, ["npm install"]);
        assert_eq!(first.exec, ["npm run send -- {IP}"]);
        assert!(first.post.is_empty());
        assert!(first.visible);
        assert!(!scripts[1].visible);
        assert_eq!(visible(&scripts).count(), 1);
        // Same source always yields the same id.
        assert_eq!(scripts[0].id, load_scripts(SAMPLE).unwrap()[0].id);
        assert_ne!(scripts[0].id, scripts[1].id);
    }

    #[test]
    fn a_zip_source_and_a_missing_exec_are_handled() {
        let ok = load_scripts(
            "scripts:\n  - name: Z\n    zip: https://x/y.zip\n    exec: node run.js\n",
        )
        .unwrap();
        assert!(matches!(ok[0].source, Source::Zip { .. }));
        let err = load_scripts("scripts:\n  - name: N\n    repo: https://x\n    ref: main\n")
            .unwrap_err();
        assert!(err.to_lowercase().contains("exec"));
    }

    #[test]
    fn malformed_yaml_is_an_error_not_a_panic() {
        assert!(load_scripts("scripts: [ : : :").is_err());
        assert!(load_scripts("not a mapping").is_err());
        assert_eq!(load_scripts("scripts: []").unwrap().len(), 0);
    }
}
