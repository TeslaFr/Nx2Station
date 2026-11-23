//! Script configuration model, parsed from a `scripts.yaml` document.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub source: Source,
    pub deps: Deps,
    /// The flat form's phases, as written; a script that uses `commands:`
    /// has none. A flat script's phases also live in its one command.
    pub pre: Vec<String>,
    pub exec: Vec<String>,
    pub post: Vec<String>,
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

/// One line of a command's phase: a plain command, or a mapping naming
/// its working directory. `parts()` gives the line to run and that
/// directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdSpec {
    Line(String),
    WithDir { cmd: String, dir: Option<String> },
}

impl CmdSpec {
    pub fn parts(&self) -> (&str, Option<&str>) {
        match self {
            CmdSpec::Line(cmd) => (cmd, None),
            CmdSpec::WithDir { cmd, dir } => (cmd, dir.as_deref()),
        }
    }
}

/// The label every surface shows for one command of a script: the script's
/// name and the command's, joined by " - ". The implicit command of a flat
/// script is the script's name alone.
#[cfg_attr(not(test), expect(dead_code))]
pub fn script_label(script: &Script, command: &ScriptCommand) -> String {
    match &command.name {
        Some(name) => format!("{} - {}", script.name, name),
        None => script.name.clone(),
    }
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

/// One phase of a named command: a single line or a list, each line either
/// a plain command or a `{ cmd, dir }` mapping. The list comes first: a
/// sequence must never reach the mapping variant, which would read it
/// positionally (`[a, b]` as `cmd: a, dir: b`).
#[derive(Deserialize)]
#[serde(untagged)]
enum RawCmdSteps {
    Many(Vec<RawCmdSpec>),
    One(RawCmdSpec),
}

impl RawCmdSteps {
    fn into_vec(self) -> Vec<CmdSpec> {
        let one = |spec: RawCmdSpec| match spec {
            RawCmdSpec::Line(line) => CmdSpec::Line(line),
            RawCmdSpec::Map(RawCmdDir { cmd, dir }) => CmdSpec::WithDir { cmd, dir },
        };
        match self {
            RawCmdSteps::One(spec) => vec![one(spec)],
            RawCmdSteps::Many(specs) => specs.into_iter().map(one).collect(),
        }
    }
}

/// A command line, either written as the line itself or as a mapping that
/// names its working directory.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawCmdSpec {
    Line(String),
    Map(RawCmdDir),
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
    commands: Option<Vec<RawCommand>>,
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
    let flat_phases = raw.pre.is_some() || raw.exec.is_some() || raw.post.is_some();
    let (pre, exec, post, commands) = match raw.commands {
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
            let commands = entries
                .into_iter()
                .map(|entry| convert_command(&name, entry, &mut names))
                .collect::<Result<Vec<_>, _>>()?;
            (Vec::new(), Vec::new(), Vec::new(), commands)
        }
        None => {
            // Flat form: the same rules and messages as before, with the
            // phases carried by one implicit command.
            let exec = raw.exec.map(Steps::into_vec).unwrap_or_default();
            if exec.is_empty() {
                return Err(format!("Script '{name}': missing 'exec'"));
            }
            let pre = raw.pre.map(Steps::into_vec).unwrap_or_default();
            let post = raw.post.map(Steps::into_vec).unwrap_or_default();
            for (phase, steps) in [("pre-exec", &pre), ("exec", &exec), ("post-exec", &post)] {
                if steps.iter().any(|step| step.trim().is_empty()) {
                    return Err(format!("Script '{name}': blank command in '{phase}'"));
                }
            }
            let command = ScriptCommand {
                name: None,
                dir: None,
                pre: lines(&pre),
                exec: lines(&exec),
                post: lines(&post),
            };
            (pre, exec, post, vec![command])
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
        pre,
        exec,
        post,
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
        if let Some(dir) = spec.parts().1 {
            check_dir(script_name, &name, dir)?;
        }
    }
    for (phase, specs) in [("pre-exec", &pre), ("exec", &exec), ("post-exec", &post)] {
        if specs.iter().any(|spec| spec.parts().0.trim().is_empty()) {
            return Err(format!(
                "Script '{script_name}' : commande vide dans '{phase}' de '{name}'."
            ));
        }
    }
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

/// The flat form's phases, as the implicit command's lines.
fn lines(steps: &[String]) -> Vec<CmdSpec> {
    steps
        .iter()
        .map(|step| CmdSpec::Line(step.clone()))
        .collect()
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
        assert_eq!(s.pre, ["a", "b"]);
        assert_eq!(s.exec, ["c", "d"]);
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
        // A nested script has no flat phases, and the label names the command.
        assert!(s.pre.is_empty() && s.exec.is_empty() && s.post.is_empty());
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
        ] {
            assert!(
                one(body).unwrap_err().contains("Invalid scripts.yaml"),
                "{body}"
            );
        }
    }
}
