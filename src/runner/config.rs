//! Script configuration model, parsed from a `scripts.yaml` document.

use serde::Deserialize;
use std::{collections::HashSet, io, path::Path};

use crate::runner::markdown;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub source: Source,
    pub deps: Deps,
    /// The script's commands: a flat script has exactly one, implicit,
    /// carrying its phases; a `commands:` script has one named entry each.
    pub commands: Vec<ScriptCommand>,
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
    // Minimum Python (major, minor); drives runtime resolution and
    // the per-project venv.
    pub python: Option<(u32, u32)>,
}

/// One named command of a script, with its own phase chain. `name: None`
/// marks the implicit command a flat script deserializes to; a command of
/// the `commands:` form requires a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptCommand {
    pub name: Option<String>,
    /// Working directory of the command's lines, relative to the project;
    /// a line's own `dir` overrides it.
    pub dir: Option<String>,
    pub pre: Vec<CmdSpec>,
    pub exec: Vec<CmdSpec>,
    pub post: Vec<CmdSpec>,
}

/// A pause between two command lines, checked against the previous
/// command's output or confirmed by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub confirm: Option<String>,
    pub expect: Option<String>,
    pub error: Option<String>,
}

/// An instruction page shown between command lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub text: String,
}

/// One line of a command's phase: a plain command, a mapping naming its
/// working directory, a wait gate, or an instruction page. `parts()` is
/// only meaningful for command lines; gates and pages are matched on the
/// variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdSpec {
    Line(String),
    WithDir { cmd: String, dir: Option<String> },
    Gate(Gate),
    Page(Page),
}

impl CmdSpec {
    pub fn parts(&self) -> (&str, Option<&str>) {
        match self {
            CmdSpec::Line(cmd) => (cmd, None),
            CmdSpec::WithDir { cmd, dir } => (cmd, dir.as_deref()),
            CmdSpec::Gate(_) | CmdSpec::Page(_) => {
                panic!("parts() is only meaningful for command lines")
            }
        }
    }
}

/// The label every surface shows for one command of a script: the script's
/// name and the command's, joined by " - ". The implicit command of a flat
/// script is the script's name alone.
pub fn script_label(script: &Script, command: &ScriptCommand) -> String {
    match &command.name {
        Some(name) => format!("{} - {}", script.name, name),
        None => script.name.clone(),
    }
}

/// One phase of a flat script: a single step or a list, each step either
/// a plain command string or a wait gate. A `{ cmd, dir }` mapping stays
/// a generic deserialization error in this form.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawSteps {
    One(RawFlatStep),
    Many(Vec<RawFlatStep>),
}

impl RawSteps {
    fn into_vec(self) -> Vec<CmdSpec> {
        match self {
            RawSteps::One(step) => vec![step.into()],
            RawSteps::Many(steps) => steps.into_iter().map(Into::into).collect(),
        }
    }
}

/// A single step of a flat phase, as written in the YAML.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawFlatStep {
    Line(String),
    Gate(RawGate),
    Page(RawPage),
}

impl From<RawFlatStep> for CmdSpec {
    fn from(step: RawFlatStep) -> Self {
        match step {
            RawFlatStep::Line(line) => CmdSpec::Line(line),
            RawFlatStep::Gate(gate) => CmdSpec::Gate(gate.into()),
            RawFlatStep::Page(page) => CmdSpec::Page(page.into()),
        }
    }
}

/// A wait gate as written in the YAML.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGate {
    confirm: Option<String>,
    expect: Option<String>,
    error: Option<String>,
}

impl From<RawGate> for Gate {
    fn from(gate: RawGate) -> Self {
        Self {
            confirm: gate.confirm,
            expect: gate.expect,
            error: gate.error,
        }
    }
}

/// An instruction page as written in the YAML.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPage {
    page: String,
}

impl From<RawPage> for Page {
    fn from(page: RawPage) -> Self {
        Self { text: page.page }
    }
}

/// One phase of a named command: a single line or a list, each entry either
/// a plain command, a `{ cmd, dir }` mapping, or a wait gate. The list comes
/// first: a sequence must never reach the mapping variant, which would read
/// it positionally (`[a, b]` as `cmd: a, dir: b`).
#[derive(Deserialize)]
#[serde(untagged)]
enum RawCmdSteps {
    Many(Vec<RawCmdSpec>),
    One(RawCmdSpec),
}

impl RawCmdSteps {
    fn into_vec(self) -> Vec<CmdSpec> {
        match self {
            RawCmdSteps::One(spec) => vec![spec.into()],
            RawCmdSteps::Many(specs) => specs.into_iter().map(Into::into).collect(),
        }
    }
}

/// A command line, a wait gate, or an instruction page, as written in a
/// named command's phase.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawCmdSpec {
    Line(String),
    Map(RawCmdDir),
    Gate(RawGate),
    Page(RawPage),
}

impl From<RawCmdSpec> for CmdSpec {
    fn from(spec: RawCmdSpec) -> Self {
        match spec {
            RawCmdSpec::Line(line) => CmdSpec::Line(line),
            RawCmdSpec::Map(RawCmdDir { cmd, dir }) => CmdSpec::WithDir { cmd, dir },
            RawCmdSpec::Gate(gate) => CmdSpec::Gate(gate.into()),
            RawCmdSpec::Page(page) => CmdSpec::Page(page.into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCmdDir {
    cmd: String,
    dir: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCommand {
    name: Option<String>,
    dir: Option<String>,
    #[serde(rename = "pre-exec")]
    pre: Option<RawCmdSteps>,
    exec: Option<RawCmdSteps>,
    #[serde(rename = "post-exec")]
    post: Option<RawCmdSteps>,
}

/// A version written as a string ("3.11"); a bare number is rejected with a hint.
#[derive(Deserialize)]
#[serde(untagged)]
enum Version {
    Text(String),
    Number(f64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScript {
    id: Option<String>,
    name: String,
    repo: Option<String>,
    #[serde(rename = "ref")]
    reference: Option<String>,
    zip: Option<String>,
    node: Option<u32>,
    python: Option<Version>,
    #[serde(rename = "pre-exec")]
    pre: Option<RawSteps>,
    exec: Option<RawSteps>,
    #[serde(rename = "post-exec")]
    post: Option<RawSteps>,
    commands: Option<Vec<RawCommand>>,
    visible: Option<bool>,
}

#[derive(Deserialize)]
struct RawDocument {
    #[serde(default)]
    scripts: Vec<RawScript>,
    #[serde(default)]
    disabled: HashSet<String>,
}

const BUILTIN: &str = include_str!("../../scripts.example.yaml");
const LEGACY: &str = include_str!("../../assets/legacy-script-examples.yaml");

fn parse_document(yaml: &str) -> Result<RawDocument, String> {
    serde_norway::from_str(yaml).map_err(|error| format!("Invalid scripts.yaml: {error}"))
}

fn definitions(
    scripts: Vec<RawScript>,
) -> impl Iterator<Item = Result<(Option<String>, Script), String>> {
    scripts.into_iter().map(|mut raw| {
        let id = raw.id.take();
        convert(raw).map(|script| (id, script))
    })
}

/// The catalog is shipped with the binary. A broken local file leaves the
/// shipped entries usable and returns an error for the startup interface.
pub fn load_catalog(path: Option<&Path>) -> (Vec<Script>, Option<String>) {
    let builtin = parse_document(BUILTIN).expect("valid embedded script catalog");
    let builtin: Vec<_> = definitions(builtin.scripts)
        .collect::<Result<_, _>>()
        .expect("valid embedded script definitions");
    let local = path
        .map(std::fs::read_to_string)
        .transpose()
        .or_else(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(format!("Lecture de scripts.yaml : {error}"))
            }
        });
    let error = match local {
        Ok(Some(yaml)) => match merge_catalog(&builtin, &yaml) {
            Ok(scripts) => return (scripts, None),
            Err(error) => Some(format!("scripts.yaml illisible : {error}")),
        },
        Ok(None) => None,
        Err(error) => Some(error),
    };
    (
        builtin.into_iter().map(|(_, script)| script).collect(),
        error,
    )
}

fn merge_catalog(builtin: &[(Option<String>, Script)], yaml: &str) -> Result<Vec<Script>, String> {
    let RawDocument {
        scripts: local,
        disabled,
    } = parse_document(yaml)?;
    let legacy: Vec<_> = definitions(
        parse_document(LEGACY)
            .expect("valid legacy examples")
            .scripts,
    )
    .collect::<Result<_, _>>()
    .expect("valid legacy script definitions");
    let mut scripts = builtin.to_vec();
    let mut replacements = HashSet::new();
    for local in definitions(local) {
        let (id, script) = local?;
        let index = if let Some(id) = &id {
            builtin.iter().position(|(key, _)| key.as_ref() == Some(id))
        } else {
            // Compare parsed definitions so comments and YAML formatting
            // do not turn an old example into a local replacement.
            if builtin
                .iter()
                .chain(&legacy)
                .any(|(_, known)| *known == script)
            {
                continue;
            }
            builtin
                .iter()
                .position(|(_, shipped)| shipped.source == script.source)
        };
        if let Some(index) = index {
            if !replacements.insert(index) {
                return Err(format!(
                    "Multiple replacements for '{}'",
                    scripts[index].1.name
                ));
            }
            scripts[index].1 = script;
        } else {
            scripts.push((id, script));
        }
    }
    let mut ids = HashSet::new();
    scripts
        .into_iter()
        .filter(|(id, _)| id.as_ref().is_none_or(|id| !disabled.contains(id)))
        .map(|(_, script)| {
            if !ids.insert(script.id.clone()) {
                return Err(format!(
                    "Multiple definitions for the source of '{}'",
                    script.name
                ));
            }
            Ok(script)
        })
        .collect()
}

/// Reference used when a repo entry does not name one.
const DEFAULT_REF: &str = "HEAD";

#[cfg(test)]
pub fn load_scripts(yaml: &str) -> Result<Vec<Script>, String> {
    definitions(parse_document(yaml)?.scripts)
        .map(|entry| entry.map(|(_, script)| script))
        .collect()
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
    let flat_phases = raw.pre.is_some() || raw.exec.is_some() || raw.post.is_some();
    let commands = match raw.commands {
        Some(entries) => {
            if flat_phases {
                return Err(format!(
                    "Script '{name}' : définir soit 'commands', soit les phases à plat, pas les deux."
                ));
            }
            if entries.is_empty() {
                return Err(format!(
                    "Script '{name}' : 'commands' ne peut pas être vide."
                ));
            }
            let mut names = Vec::new();
            entries
                .into_iter()
                .map(|entry| convert_command(&name, entry, &mut names))
                .collect::<Result<Vec<_>, _>>()?
        }
        None => {
            // Flat form: the same rules and messages as before, with the
            // phases carried by one implicit command.
            let exec = raw.exec.map(RawSteps::into_vec).unwrap_or_default();
            if exec.is_empty() {
                return Err(format!("Script '{name}': missing 'exec'"));
            }
            let pre = raw.pre.map(RawSteps::into_vec).unwrap_or_default();
            let post = raw.post.map(RawSteps::into_vec).unwrap_or_default();
            for (phase, steps) in [("pre-exec", &pre), ("exec", &exec), ("post-exec", &post)] {
                if steps.iter().any(|spec| match spec {
                    CmdSpec::Line(cmd) | CmdSpec::WithDir { cmd, .. } => cmd.trim().is_empty(),
                    CmdSpec::Gate(_) | CmdSpec::Page(_) => false,
                }) {
                    return Err(format!("Script '{name}': blank command in '{phase}'"));
                }
            }
            check_gates(&name, None, &pre, &exec, &post)?;
            vec![ScriptCommand {
                name: None,
                dir: None,
                pre,
                exec,
                post,
            }]
        }
    };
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
        commands,
        visible: raw.visible.unwrap_or(true),
    })
}

/// One entry of `commands:`: a named command whose `dir` and every line's
/// `dir` stay inside the project tree.
fn convert_command(
    script_name: &str,
    raw: RawCommand,
    names: &mut Vec<String>,
) -> Result<ScriptCommand, String> {
    let name = match raw.name {
        Some(name) if !name.trim().is_empty() => name,
        _ => return Err(format!("Script '{script_name}' : nom de commande vide.")),
    };
    if names.contains(&name) {
        return Err(format!(
            "Script '{script_name}' : commande dupliquée '{name}'."
        ));
    }
    names.push(name.clone());
    let pre = raw.pre.map(RawCmdSteps::into_vec).unwrap_or_default();
    let exec = raw.exec.map(RawCmdSteps::into_vec).unwrap_or_default();
    let post = raw.post.map(RawCmdSteps::into_vec).unwrap_or_default();
    if exec.is_empty() {
        return Err(format!(
            "Script '{script_name}' : la commande '{name}' doit définir 'exec'."
        ));
    }
    // The command's own dir first, then every line's, in phase order.
    if let Some(dir) = &raw.dir {
        check_dir(script_name, &name, dir)?;
    }
    for spec in pre.iter().chain(&exec).chain(&post) {
        if let CmdSpec::Line(_) | CmdSpec::WithDir { .. } = spec
            && let Some(dir) = spec.parts().1
        {
            check_dir(script_name, &name, dir)?;
        }
    }
    for (phase, specs) in [("pre-exec", &pre), ("exec", &exec), ("post-exec", &post)] {
        if specs.iter().any(|spec| match spec {
            CmdSpec::Line(cmd) | CmdSpec::WithDir { cmd, .. } => cmd.trim().is_empty(),
            CmdSpec::Gate(_) | CmdSpec::Page(_) => false,
        }) {
            return Err(format!(
                "Script '{script_name}' : commande vide dans '{phase}' de '{name}'."
            ));
        }
    }
    check_gates(script_name, Some(&name), &pre, &exec, &post)?;
    Ok(ScriptCommand {
        name: Some(name),
        dir: raw.dir,
        pre,
        exec,
        post,
    })
}

/// Whether a command's `dir` stays inside the project tree: a relative
/// path with no `..` component, no leading slash, no Windows drive prefix
/// and no empty component. A single `.` (the project root) is allowed; the
/// empty string is not.
fn valid_dir(dir: &str) -> bool {
    if dir.is_empty() {
        return false;
    }
    // A Windows drive prefix ("C:") would make a later join absolute.
    if matches!(dir.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic()) {
        return false;
    }
    dir.split(['/', '\\'])
        .all(|component| !component.is_empty() && component != "..")
}

fn check_dir(script_name: &str, command_name: &str, dir: &str) -> Result<(), String> {
    if valid_dir(dir) {
        Ok(())
    } else {
        Err(format!(
            "Script '{script_name}' : dossier '{dir}' invalide pour '{command_name}' (relatif, sans '..')."
        ))
    }
}

/// Walks the concatenated phase sequence of one command and enforces the
/// gate placement rule, the per-gate content rules, and the instruction-page
/// rules. Flat scripts report in English; named commands report in French so
/// the interface can translate.
fn check_gates(
    script_name: &str,
    command_name: Option<&str>,
    pre: &[CmdSpec],
    exec: &[CmdSpec],
    post: &[CmdSpec],
) -> Result<(), String> {
    let mut previous_was_command = false;
    for spec in pre.iter().chain(exec).chain(post) {
        match spec {
            CmdSpec::Gate(gate) => {
                if !previous_was_command {
                    return Err(match command_name {
                        Some(command) => format!(
                            "Script '{script_name}' : l'étape d'attente doit suivre une commande dans '{command}'."
                        ),
                        None => {
                            format!("Script '{script_name}': the wait step must follow a command.")
                        }
                    });
                }
                let has_confirm = gate.confirm.is_some();
                let has_expect = gate.expect.is_some();
                if !has_confirm && !has_expect {
                    return Err(match command_name {
                        Some(command) => format!(
                            "Script '{script_name}' : l'étape d'attente de '{command}' doit définir 'confirm' ou 'expect'."
                        ),
                        None => format!(
                            "Script '{script_name}': the wait step must define 'confirm' or 'expect'."
                        ),
                    });
                }
                let confirm_blank = gate
                    .confirm
                    .as_ref()
                    .is_some_and(|text| text.trim().is_empty());
                let expect_blank = gate
                    .expect
                    .as_ref()
                    .is_some_and(|text| text.trim().is_empty());
                if confirm_blank || expect_blank {
                    return Err(match command_name {
                        Some(command) => format!(
                            "Script '{script_name}' : texte vide dans une étape d'attente de '{command}'."
                        ),
                        None => {
                            format!("Script '{script_name}': blank text in a wait step.")
                        }
                    });
                }
                if has_expect && gate.confirm.is_none() && gate.error.is_none() {
                    return Err(match command_name {
                        Some(command) => format!(
                            "Script '{script_name}' : 'expect' sans 'confirm' doit définir 'error' dans '{command}'."
                        ),
                        None => format!(
                            "Script '{script_name}': 'expect' without 'confirm' must define 'error'."
                        ),
                    });
                }
                previous_was_command = false;
            }
            CmdSpec::Page(page) => {
                if page.text.trim().is_empty() {
                    return Err(match command_name {
                        Some(command) => format!(
                            "Script '{script_name}' : texte vide dans une page d'instructions de '{command}'."
                        ),
                        None => {
                            format!("Script '{script_name}': blank text in an instruction page.")
                        }
                    });
                }
                for url in markdown::parse(&page.text).urls() {
                    if !is_http_url(url) {
                        return Err(match command_name {
                            Some(command) => format!(
                                "Script '{script_name}' : lien non-http '{url}' dans une page d'instructions de '{command}'."
                            ),
                            None => format!(
                                "Script '{script_name}': non-http link '{url}' in an instruction page."
                            ),
                        });
                    }
                }
                previous_was_command = false;
            }
            _ => previous_was_command = true,
        }
    }
    Ok(())
}

/// Whether a URL starts with http:// or https://, case-insensitively.
/// Compared on bytes so multi-byte characters in the host cannot panic.
fn is_http_url(url: &str) -> bool {
    let bytes = url.as_bytes();
    bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://")
        || bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://")
}

fn parse_python(name: &str, version: Version) -> Result<(u32, u32), String> {
    let text = match version {
        Version::Text(text) => text,
        Version::Number(number) => {
            return Err(format!(
                "Script '{name}': python version {number} must be quoted, e.g. python: \"{number}\" (an unquoted 3.10 would read as 3.1)"
            ));
        }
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

    #[test]
    fn legacy_examples_use_new_catalog_content_and_keep_local_edits() {
        let builtin = definitions(parse_document(BUILTIN).unwrap().scripts)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let official: Vec<_> = builtin.iter().map(|(_, script)| script.clone()).collect();
        assert_eq!(merge_catalog(&builtin, LEGACY).unwrap(), official);

        let local = r#"scripts:
  - name: My edited script
    repo: https://github.com/s8n/CivSwitchFS-kaiHEN
    ref: slop
    exec: echo custom
"#;
        let updated = merge_catalog(&builtin, local).unwrap();
        assert_eq!(updated.len(), official.len());
        assert_eq!(updated[0], official[0]);
        assert_eq!(updated[1], load_scripts(local).unwrap()[0]);
    }

    #[test]
    fn the_shipped_catalog_has_unique_keys_and_sources() {
        let mut keys = HashSet::new();
        let mut sources = HashSet::new();
        for entry in definitions(parse_document(BUILTIN).unwrap().scripts) {
            let (key, script) = entry.unwrap();
            let key = key.expect("each shipped script has a stable key");
            assert!(!key.is_empty() && keys.insert(key));
            assert!(sources.insert(script.id));
        }
    }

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
        let first_command = &first.commands[0];
        assert!(first_command.name.is_none());
        assert_eq!(first_command.pre, [CmdSpec::Line("npm install".into())]);
        assert_eq!(
            first_command.exec,
            [CmdSpec::Line("npm run send -- {IP}".into())]
        );
        assert!(first_command.post.is_empty());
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

    fn one(body: &str) -> Result<Script, String> {
        load_scripts(&format!("scripts:\n  - name: T\n{body}")).map(|mut v| v.remove(0))
    }

    fn repo(url: &str, reference: &str) -> Script {
        one(&format!(
            "    repo: {url}\n    ref: {reference}\n    exec: x\n"
        ))
        .unwrap()
    }

    #[test]
    fn ids_are_filesystem_safe_and_distinguish_sources() {
        let hostile = repo("'https://Ex.com/\u{fc}/../a b?x=1'", "main");
        assert!(!hostile.id.is_empty());
        assert!(
            hostile
                .id
                .chars()
                .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '-'))
        );
        assert_ne!(
            repo("https://x/a", "main").id,
            repo("https://x/a", "dev").id
        );
        let zip = one("    zip: https://x/a\n    exec: x\n").unwrap();
        assert_ne!(zip.id, repo("https://x/a", "main").id);
        let repo_only = one("    repo: https://x/a\n    exec: x\n").unwrap();
        assert!(matches!(&repo_only.source, Source::Repo { reference, .. } if reference == "HEAD"));
    }

    #[test]
    fn steps_may_be_lists() {
        let s = one("    repo: https://x\n    pre-exec: [a, b]\n    exec:\n      - c\n      - d\n")
            .unwrap();
        let command = &s.commands[0];
        assert_eq!(
            command.pre,
            [CmdSpec::Line("a".into()), CmdSpec::Line("b".into())]
        );
        assert_eq!(
            command.exec,
            [CmdSpec::Line("c".into()), CmdSpec::Line("d".into())]
        );
    }

    #[test]
    fn python_must_be_a_quoted_string() {
        let ok = one("    repo: https://x\n    python: \"3.10\"\n    exec: x\n").unwrap();
        assert_eq!(ok.deps.python, Some((3, 10)));
        let err = one("    repo: https://x\n    python: 3.10\n    exec: x\n").unwrap_err();
        assert!(err.contains("quoted"));
    }

    #[test]
    fn source_must_be_exactly_one_of_repo_or_zip() {
        let both = one("    repo: https://x\n    zip: https://y\n    exec: x\n").unwrap_err();
        assert!(both.contains("not both"));
        let neither = one("    exec: x\n").unwrap_err();
        assert!(neither.contains("missing 'repo' or 'zip'"));
    }

    #[test]
    fn blank_commands_are_rejected() {
        for body in [
            "    repo: https://x\n    exec: \"\"\n",
            "    repo: https://x\n    exec: [\"\"]\n",
            "    repo: https://x\n    exec: x\n    pre-exec: \"  \"\n",
            "    repo: https://x\n    exec: x\n    post-exec: [a, \"\"]\n",
        ] {
            assert!(one(body).unwrap_err().contains("blank"), "{body}");
        }
    }

    #[test]
    fn shipped_example_scripts_yaml_parses() {
        // The documented example must stay valid as the format evolves.
        let yaml = include_str!("../../scripts.example.yaml");
        let scripts = load_scripts(yaml).unwrap();
        assert_eq!(scripts.len(), 2);
        assert_eq!(visible(&scripts).count(), 1);

        let kaihen = &scripts[1];
        assert_eq!(kaihen.name, "kaiHEN");
        assert!(!kaihen.visible);
        assert_eq!(kaihen.commands.len(), 3);
        assert_eq!(
            kaihen
                .commands
                .iter()
                .map(|c| c.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Persist chain", "Send payload", "Boot kaiHEN manually"]
        );
        for cmd in kaihen.commands.iter().take(2) {
            assert!(
                matches!(&cmd.exec[0], CmdSpec::Line(line) if line.starts_with("npm ")),
                "{cmd:?}"
            );
        }

        let boot = &kaihen.commands[2];
        assert_eq!(boot.exec.len(), 4);
        let page = match &boot.exec[0] {
            CmdSpec::Page(page) => page,
            other => panic!("expected page, got {other:?}"),
        };
        assert!(page.text.contains("SD card preparation"));
        assert!(
            page.text
                .contains("https://github.com/s8n/CivSwitchFS-kaiHEN")
        );
        assert!(
            page.text
                .contains("[CivSwitchFS-kaiHEN](https://github.com/s8n/CivSwitchFS-kaiHEN)")
        );
        assert_eq!(boot.exec[1], CmdSpec::Line("npm run send -- {IP}".into()));
        let gate = match &boot.exec[2] {
            CmdSpec::Gate(gate) => gate,
            other => panic!("expected gate, got {other:?}"),
        };
        assert!(gate.confirm.as_deref().unwrap().starts_with("Wait for"));
        assert_eq!(gate.expect.as_deref(), Some("You just Civ Sevened"));
        assert_eq!(
            boot.exec[3],
            CmdSpec::Line("node tools/kaihen.mjs {IP} --dir ../kaiHEN-20261117.1".into())
        );
    }

    #[test]
    fn unknown_keys_are_reported() {
        let err = one("    repo: https://x\n    exec: x\n    pre_exec: y\n").unwrap_err();
        assert!(err.contains("pre_exec"));
    }

    #[test]
    fn nested_commands_parse_with_dirs_and_mixed_lines() {
        let s = one(
            "    repo: https://x\n    commands:\n      - name: Permanent\n        dir: tools\n        pre-exec: npm install\n        exec:\n          - npm run build\n          - cmd: npm run send\n            dir: sub\n      - name: Temporary\n        exec: node clean.js\n",
        )
        .unwrap();
        assert_eq!(s.commands.len(), 2);
        let first = &s.commands[0];
        assert_eq!(first.name.as_deref(), Some("Permanent"));
        assert_eq!(first.dir.as_deref(), Some("tools"));
        assert_eq!(first.pre, [CmdSpec::Line("npm install".into())]);
        assert_eq!(
            first.exec,
            [
                CmdSpec::Line("npm run build".into()),
                CmdSpec::WithDir {
                    cmd: "npm run send".into(),
                    dir: Some("sub".into())
                },
            ]
        );
        assert!(first.post.is_empty());
        let second = &s.commands[1];
        assert_eq!(second.name.as_deref(), Some("Temporary"));
        assert!(second.dir.is_none());
        assert_eq!(second.exec, [CmdSpec::Line("node clean.js".into())]);
        // A nested script has no implicit command, and the label names the
        // command.
        assert_eq!(script_label(&s, first), "T - Permanent");
        assert_eq!(script_label(&s, second), "T - Temporary");
    }

    #[test]
    fn a_flat_script_is_one_implicit_command() {
        let s =
            one("    repo: https://x\n    pre-exec: a\n    exec: b\n    post-exec: c\n").unwrap();
        assert_eq!(s.commands.len(), 1);
        let command = &s.commands[0];
        assert!(command.name.is_none());
        assert!(command.dir.is_none());
        assert_eq!(command.pre, [CmdSpec::Line("a".into())]);
        assert_eq!(command.exec, [CmdSpec::Line("b".into())]);
        assert_eq!(command.post, [CmdSpec::Line("c".into())]);
        // The implicit command is labelled by the script's name alone.
        assert_eq!(script_label(&s, command), "T");
    }

    #[test]
    fn commands_and_flat_phases_cannot_be_mixed() {
        let both = "Script 'T' : définir soit 'commands', soit les phases à plat, pas les deux.";
        // Every flat phase counts, alone or with the others.
        for extra in [
            "    exec: x\n",
            "    pre-exec: x\n    exec: y\n",
            "    post-exec: z\n",
        ] {
            let body = format!(
                "    repo: https://x\n    commands:\n      - name: A\n        exec: y\n{extra}"
            );
            assert_eq!(one(&body).unwrap_err(), both, "{extra}");
        }
    }

    #[test]
    fn an_empty_commands_list_is_an_error() {
        let err = one("    repo: https://x\n    commands: []\n").unwrap_err();
        assert_eq!(err, "Script 'T' : 'commands' ne peut pas être vide.");
    }

    #[test]
    fn a_command_needs_a_name() {
        for body in [
            "    repo: https://x\n    commands:\n      - exec: x\n",
            "    repo: https://x\n    commands:\n      - name: \"\"\n        exec: x\n",
            "    repo: https://x\n    commands:\n      - name: \"  \"\n        exec: x\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T' : nom de commande vide.",
                "{body}"
            );
        }
    }

    #[test]
    fn duplicate_command_names_are_rejected() {
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec: a\n      - name: build\n        exec: b\n",
        )
        .unwrap_err();
        assert_eq!(err, "Script 'T' : commande dupliquée 'build'.");
    }

    #[test]
    fn a_command_must_define_exec() {
        let err =
            one("    repo: https://x\n    commands:\n      - name: build\n        pre-exec: a\n")
                .unwrap_err();
        assert_eq!(err, "Script 'T' : la commande 'build' doit définir 'exec'.");
    }

    #[test]
    fn command_dirs_must_stay_inside_the_project() {
        for bad in [
            "../x", "..", "a/../b", "/abs", "C:\\x", "c:x", "a//b", "sub/", "",
        ] {
            let body = format!(
                "    repo: https://x\n    commands:\n      - name: build\n        dir: {bad:?}\n        exec: x\n"
            );
            assert_eq!(
                one(&body).unwrap_err(),
                format!("Script 'T' : dossier '{bad}' invalide pour 'build' (relatif, sans '..')."),
                "{bad}"
            );
        }
        // A single dot is the project root and stays allowed.
        for good in [".", "sub", "a/b", "a/./b"] {
            let body = format!(
                "    repo: https://x\n    commands:\n      - name: build\n        dir: {good:?}\n        exec: x\n"
            );
            assert!(one(&body).is_ok(), "{good}");
        }
        // A per-line dir goes through the same rule.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - cmd: x\n            dir: ../escape\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : dossier '../escape' invalide pour 'build' (relatif, sans '..')."
        );
    }

    #[test]
    fn a_blank_line_in_a_named_command_names_the_command() {
        for (phase, body) in [
            (
                "pre-exec",
                "    repo: https://x\n    commands:\n      - name: build\n        exec: x\n        pre-exec: [\"\"]\n",
            ),
            (
                "exec",
                "    repo: https://x\n    commands:\n      - name: build\n        exec: \"\"\n",
            ),
            (
                "post-exec",
                "    repo: https://x\n    commands:\n      - name: build\n        exec: x\n        post-exec: [a, \"\"]\n",
            ),
            (
                "exec",
                "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - cmd: \"\"\n            dir: sub\n",
            ),
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                format!("Script 'T' : commande vide dans '{phase}' de 'build'."),
                "{phase}"
            );
        }
    }

    #[test]
    fn a_command_is_validated_name_duplicate_exec_dirs_then_lines() {
        // The empty name wins over the later faults of the same command.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: \"\"\n        dir: /abs\n        exec: [\"\"]\n",
        )
        .unwrap_err();
        assert_eq!(err, "Script 'T' : nom de commande vide.");
        // A duplicate is reported before the second command's own faults.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: a\n        exec: x\n      - name: a\n        exec: [\"\"]\n",
        )
        .unwrap_err();
        assert_eq!(err, "Script 'T' : commande dupliquée 'a'.");
        // A missing exec wins over a bad dir.
        let err = one("    repo: https://x\n    commands:\n      - name: a\n        dir: /abs\n")
            .unwrap_err();
        assert_eq!(err, "Script 'T' : la commande 'a' doit définir 'exec'.");
        // A bad dir wins over a blank line, the command-level dir first.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: a\n        dir: /abs\n        exec: [\"\"]\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : dossier '/abs' invalide pour 'a' (relatif, sans '..')."
        );
        let err = one(
            "    repo: https://x\n    commands:\n      - name: a\n        dir: /abs\n        exec:\n          - cmd: x\n            dir: ../y\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : dossier '/abs' invalide pour 'a' (relatif, sans '..')."
        );
    }

    #[test]
    fn unknown_keys_inside_commands_are_reported() {
        for body in [
            "    repo: https://x\n    commands:\n      - nam: A\n        exec: x\n",
            "    repo: https://x\n    commands:\n      - name: A\n        exec: x\n        unknown: y\n",
            "    repo: https://x\n    commands:\n      - name: A\n        exec:\n          - cmd: x\n            dur: y\n",
            "    repo: https://x\n    commands:\n      - name: A\n        exec:\n          - confirm: x\n            oops: y\n",
        ] {
            assert!(
                one(body).unwrap_err().contains("Invalid scripts.yaml"),
                "{body}"
            );
        }
    }

    #[test]
    fn gates_parse_in_both_forms() {
        let flat = one(
            "    repo: https://x\n    exec:\n      - echo start\n      - confirm: Wait\n        expect: You just Civ Sevened\n        error: boom\n",
        )
        .unwrap();
        let gate = match &flat.commands[0].exec[1] {
            CmdSpec::Gate(gate) => gate,
            other => panic!("expected gate, got {other:?}"),
        };
        assert_eq!(gate.confirm.as_deref(), Some("Wait"));
        assert_eq!(gate.expect.as_deref(), Some("You just Civ Sevened"));
        assert_eq!(gate.error.as_deref(), Some("boom"));

        let named = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo start\n          - confirm: Wait\n            expect: You just Civ Sevened\n            error: boom\n",
        )
        .unwrap();
        let gate = match &named.commands[0].exec[1] {
            CmdSpec::Gate(gate) => gate,
            other => panic!("expected gate, got {other:?}"),
        };
        assert_eq!(gate.confirm.as_deref(), Some("Wait"));
        assert_eq!(gate.expect.as_deref(), Some("You just Civ Sevened"));
        assert_eq!(gate.error.as_deref(), Some("boom"));
    }

    #[test]
    fn a_gate_must_follow_a_command() {
        // Flat form: gate as the first step of the chain.
        let err = one("    repo: https://x\n    exec:\n      - confirm: Wait\n").unwrap_err();
        assert_eq!(err, "Script 'T': the wait step must follow a command.");
        // Flat form: gate directly after another gate.
        let err = one(
            "    repo: https://x\n    exec:\n      - echo a\n      - confirm: Wait\n      - confirm: Again\n",
        )
        .unwrap_err();
        assert_eq!(err, "Script 'T': the wait step must follow a command.");
        // Flat form: valid phase boundary (pre-exec carried command lines).
        let ok =
            one("    repo: https://x\n    pre-exec: echo pre\n    exec:\n      - confirm: Wait\n")
                .unwrap();
        assert!(matches!(ok.commands[0].exec[0], CmdSpec::Gate(_)));

        // Commands form: gate as the first step of the chain.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        pre-exec:\n          - confirm: Wait\n        exec: echo a\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : l'étape d'attente doit suivre une commande dans 'build'."
        );
        // Commands form: gate directly after another gate.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - confirm: Wait\n          - confirm: Again\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : l'étape d'attente doit suivre une commande dans 'build'."
        );
        // Commands form: valid phase boundary.
        let ok = one(
            "    repo: https://x\n    commands:\n      - name: build\n        pre-exec: echo pre\n        exec:\n          - confirm: Wait\n",
        )
        .unwrap();
        assert!(matches!(ok.commands[0].exec[0], CmdSpec::Gate(_)));
    }

    #[test]
    fn a_gate_needs_confirm_or_expect() {
        for body in [
            "    repo: https://x\n    exec:\n      - echo a\n      - confirm: ~\n",
            "    repo: https://x\n    exec:\n      - echo a\n      - {}\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T': the wait step must define 'confirm' or 'expect'.",
                "{body}"
            );
        }
        for body in [
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - confirm: ~\n",
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - {}\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T' : l'étape d'attente de 'build' doit définir 'confirm' ou 'expect'.",
                "{body}"
            );
        }
    }

    #[test]
    fn expect_without_confirm_needs_error() {
        let err = one("    repo: https://x\n    exec:\n      - echo a\n      - expect: found\n")
            .unwrap_err();
        assert_eq!(
            err,
            "Script 'T': 'expect' without 'confirm' must define 'error'."
        );
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - expect: found\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : 'expect' sans 'confirm' doit définir 'error' dans 'build'."
        );
    }

    #[test]
    fn blank_gate_texts_are_rejected() {
        for body in [
            "    repo: https://x\n    exec:\n      - echo a\n      - confirm: \"\"\n",
            "    repo: https://x\n    exec:\n      - echo a\n      - expect: \"  \"\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T': blank text in a wait step.",
                "{body}"
            );
        }
        for body in [
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - confirm: \"\"\n",
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - expect: \"  \"\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T' : texte vide dans une étape d'attente de 'build'.",
                "{body}"
            );
        }
    }

    #[test]
    fn flat_cmd_dir_mappings_stay_invalid() {
        let err =
            one("    repo: https://x\n    exec:\n      - cmd: x\n        dir: y\n").unwrap_err();
        assert!(err.contains("Invalid scripts.yaml"), "{err}");
    }

    #[test]
    fn pages_parse_in_both_forms() {
        let flat = one(
            "    repo: https://x\n    exec:\n      - echo start\n      - page: \"# Title\\nbody\"\n",
        )
        .unwrap();
        let page = match &flat.commands[0].exec[1] {
            CmdSpec::Page(page) => page,
            other => panic!("expected page, got {other:?}"),
        };
        assert_eq!(page.text, "# Title\nbody");

        let named = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo start\n          - page: \"# Title\\nbody\"\n",
        )
        .unwrap();
        let page = match &named.commands[0].exec[1] {
            CmdSpec::Page(page) => page,
            other => panic!("expected page, got {other:?}"),
        };
        assert_eq!(page.text, "# Title\nbody");
    }

    #[test]
    fn a_blank_page_is_rejected() {
        for body in [
            "    repo: https://x\n    exec:\n      - page: \"\"\n",
            "    repo: https://x\n    exec:\n      - page: \"   \"\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T': blank text in an instruction page.",
                "{body}"
            );
        }
        for body in [
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"\"\n",
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"   \"\n",
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                "Script 'T' : texte vide dans une page d'instructions de 'build'.",
                "{body}"
            );
        }
    }

    #[test]
    fn non_http_links_are_rejected() {
        for (url, body) in [
            (
                "ftp://bad",
                "    repo: https://x\n    exec:\n      - page: \"[x](ftp://bad)\"\n",
            ),
            (
                "javascript:alert",
                "    repo: https://x\n    exec:\n      - page: \"[x](javascript:alert)\"\n",
            ),
            (
                "example.com",
                "    repo: https://x\n    exec:\n      - page: \"[x](example.com)\"\n",
            ),
            (
                "ftp://☃",
                "    repo: https://x\n    exec:\n      - page: \"[x](ftp://☃)\"\n",
            ),
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                format!("Script 'T': non-http link '{url}' in an instruction page."),
                "{body}"
            );
        }
        for (url, body) in [
            (
                "ftp://bad",
                "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"[x](ftp://bad)\"\n",
            ),
            (
                "file:///etc/passwd",
                "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"[x](file:///etc/passwd)\"\n",
            ),
        ] {
            assert_eq!(
                one(body).unwrap_err(),
                format!(
                    "Script 'T' : lien non-http '{url}' dans une page d'instructions de 'build'."
                ),
                "{body}"
            );
        }
    }

    #[test]
    fn http_links_pass() {
        for url in [
            "http://ok",
            "https://ok",
            "HTTP://OK",
            "HTTPS://OK",
            "http://中文.com",
            "https://中文.com",
        ] {
            let body = format!("    repo: https://x\n    exec:\n      - page: \"[x]({url})\"\n");
            assert!(one(&body).is_ok(), "{body}");
            let body = format!(
                "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"[x]({url})\"\n"
            );
            assert!(one(&body).is_ok(), "{body}");
        }
    }

    #[test]
    fn a_gate_directly_after_a_page_is_rejected() {
        // Flat form: gate directly after a page.
        let err =
            one("    repo: https://x\n    exec:\n      - page: \"x\"\n      - confirm: Wait\n")
                .unwrap_err();
        assert_eq!(err, "Script 'T': the wait step must follow a command.");
        // Flat form: command, page, gate.
        let err = one(
            "    repo: https://x\n    exec:\n      - echo a\n      - page: \"x\"\n      - confirm: Wait\n",
        )
        .unwrap_err();
        assert_eq!(err, "Script 'T': the wait step must follow a command.");

        // Commands form: gate directly after a page.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: \"x\"\n          - confirm: Wait\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : l'étape d'attente doit suivre une commande dans 'build'."
        );
        // Commands form: command, page, gate.
        let err = one(
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - echo a\n          - page: \"x\"\n          - confirm: Wait\n",
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Script 'T' : l'étape d'attente doit suivre une commande dans 'build'."
        );
    }

    #[test]
    fn consecutive_pages_and_pages_first_are_allowed() {
        // First step is a page, followed by another page.
        let ok = one(
            "    repo: https://x\n    exec:\n      - page: \"a\"\n      - page: \"b\"\n      - echo c\n",
        )
        .unwrap();
        assert!(matches!(ok.commands[0].exec[0], CmdSpec::Page(_)));
        assert!(matches!(ok.commands[0].exec[1], CmdSpec::Page(_)));
        // Page after a gate is allowed.
        let ok = one(
            "    repo: https://x\n    exec:\n      - echo a\n      - confirm: Wait\n      - page: \"x\"\n",
        )
        .unwrap();
        assert!(matches!(ok.commands[0].exec[2], CmdSpec::Page(_)));
    }

    #[test]
    fn unknown_keys_inside_pages_are_reported() {
        for body in [
            "    repo: https://x\n    exec:\n      - page: x\n        oops: y\n",
            "    repo: https://x\n    commands:\n      - name: build\n        exec:\n          - page: x\n            oops: y\n",
        ] {
            assert!(
                one(body).unwrap_err().contains("Invalid scripts.yaml"),
                "{body}"
            );
        }
    }
}
