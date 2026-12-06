//! The web build's own tests: the request parser, the two access
//! checks, and the actions of the page against a scratch settings file.

use crate::http::{Request, authorized, query_value, read_request, respond, same_origin};
use crate::i18n::{Language, Settings};
use crate::runner::{
    Status,
    config::{Deps, Script, ScriptCommand, Source as ScriptSource},
    exec::Console,
};
use crate::state::{Core, ScriptRunner};
use serde_json::{Value, json};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nx2-web-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("settings.json")
}
fn core(tag: &str) -> Core {
    Core::with(Some(scratch(tag)), Settings::default(), None)
}
fn request(method: &str, target: &str, body: &str) -> Request {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Request {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        host: "station.lan:8080".into(),
        origin: None,
        authorization: None,
        body: body.as_bytes().to_vec(),
    }
}
fn answer(core: &Mutex<Core>, method: &str, target: &str, body: &str) -> Value {
    let response = respond(&request(method, target, body), core, None);
    serde_json::from_slice(response.body()).unwrap()
}

#[test]
fn a_request_is_read_with_its_headers_and_body() {
    let raw = b"POST /api/add_rule?lang=fr HTTP/1.1\r\nHost: station.lan:8080\r\nOrigin: http://station.lan:8080\r\nContent-Length: 7\r\n\r\n{\"a\":1}trailing";
    let request = read_request(&mut &raw[..]).unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/api/add_rule");
    assert_eq!(request.query, "lang=fr");
    assert_eq!(request.host, "station.lan:8080");
    assert_eq!(request.body, b"{\"a\":1}");
    // Garbage, a missing end of head and an oversized body are refused.
    assert!(read_request(&mut &b"nonsense"[..]).is_none());
    assert!(read_request(&mut &b"GET / HTTP/1.1\r\nHost: x"[..]).is_none());
    let huge = b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n";
    assert!(read_request(&mut &huge[..]).is_none());
}

#[test]
fn query_values_are_decoded() {
    assert_eq!(
        query_value("lang=fr&q=a%2Eb+c", "q").as_deref(),
        Some("a.b c")
    );
    assert_eq!(query_value("lang=fr", "lang").as_deref(), Some("fr"));
    assert_eq!(query_value("lang=fr", "q"), None);
    // A stray percent sign is kept, never a panic.
    assert_eq!(query_value("q=100%", "q").as_deref(), Some("100%"));
    assert_eq!(query_value("q=%zz", "q").as_deref(), Some("%zz"));
}

#[test]
fn the_password_is_asked_for_when_one_is_set() {
    let mut request = request("GET", "/", "");
    assert!(authorized(&request, None));
    assert!(!authorized(&request, Some("secret")));
    // "admin:secret" and "anyone:secret" both carry the password.
    request.authorization = Some("Basic YWRtaW46c2VjcmV0".into());
    assert!(authorized(&request, Some("secret")));
    request.authorization = Some("Basic YW55b25lOnNlY3JldA==".into());
    assert!(authorized(&request, Some("secret")));
    // "admin:wrong", and something that is not Basic at all.
    request.authorization = Some("Basic YWRtaW46d3Jvbmc=".into());
    assert!(!authorized(&request, Some("secret")));
    request.authorization = Some("Bearer secret".into());
    assert!(!authorized(&request, Some("secret")));
    // Without it the page itself is refused, with a challenge.
    let core = Mutex::new(core("auth"));
    let refused = respond(&request, &core, Some("secret"));
    assert_eq!(refused.status(), "401 Unauthorized");
}

#[test]
fn another_site_cannot_drive_the_services() {
    let mut request = request("POST", "/api/stop", "{}");
    assert!(same_origin(&request));
    request.origin = Some("http://station.lan:8080".into());
    assert!(same_origin(&request));
    request.origin = Some("http://evil.example".into());
    assert!(!same_origin(&request));
    let core = Mutex::new(core("origin"));
    assert_eq!(respond(&request, &core, None).status(), "403 Forbidden");
    // Reading is harmless and stays open; unknown paths are not found.
    request.method = "GET".into();
    request.path = "/api/state".into();
    assert_eq!(respond(&request, &core, None).status(), "200 OK");
    request.path = "/etc/passwd".into();
    assert_eq!(respond(&request, &core, None).status(), "404 Not Found");
}

#[test]
fn the_page_and_every_language_file_are_served() {
    let core = Mutex::new(core("static"));
    let page = respond(&request("GET", "/", ""), &core, None);
    assert_eq!(page.status(), "200 OK");
    assert!(
        std::str::from_utf8(page.body())
            .unwrap()
            .contains("NX2 Station")
    );
    for language in Language::ALL {
        let file = answer(&core, "GET", &format!("/lang/{}.json", language.code()), "");
        assert!(file.get("Close").is_some(), "{}", language.code());
    }
    let missing = respond(&request("GET", "/lang/xx.json", ""), &core, None);
    assert_eq!(missing.status(), "404 Not Found");
    // Arabic comes exactly as its file writes it: the browser orders
    // right-to-left text, not the server.
    let filed: Value = serde_json::from_str(Language::Ar.file()).unwrap();
    assert_eq!(answer(&core, "GET", "/lang/ar.json", ""), filed);
}

#[test]
fn devices_are_added_named_and_removed_and_saved() {
    let path = scratch("devices");
    let core = Mutex::new(Core::with(Some(path.clone()), Settings::default(), None));
    let post = |action: &str, body: Value| {
        answer(
            &core,
            "POST",
            &format!("/api/{action}?lang=fr"),
            &body.to_string(),
        )
    };
    assert_eq!(
        post(
            "add_device",
            json!({"ip": "192.168.1.60", "name": " Salon "})
        ),
        json!({"ok": true})
    );
    // The refusals come in the page's language.
    assert_eq!(
        post("add_device", json!({"ip": "192.168.1.60"}))["error"],
        "Cet équipement est déjà ajouté."
    );
    assert_eq!(
        answer(&core, "POST", "/api/add_device?lang=en", r#"{"ip":"nope"}"#)["error"],
        "Invalid device IPv4 address."
    );
    let state = answer(&core, "GET", "/api/state?lang=fr", "");
    assert_eq!(state["devices"][0]["name"], "Salon");
    assert_eq!(state["devices"][0]["added"], true);
    let saved: Settings = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.devices.len(), 1);
    post(
        "name_device",
        json!({"ip": "192.168.1.60", "name": "Chambre"}),
    );
    assert_eq!(
        answer(&core, "GET", "/api/state", "")["devices"][0]["name"],
        "Chambre"
    );
    post("remove_device", json!({"ip": "192.168.1.60"}));
    assert_eq!(answer(&core, "GET", "/api/state", "")["devices"], json!([]));
    assert_eq!(
        post("launch_missiles", json!({}))["error"],
        "Action inconnue."
    );
}

#[test]
fn rules_and_hidden_domains_are_edited_and_saved() {
    let path = scratch("rules");
    let core = Mutex::new(Core::with(Some(path.clone()), Settings::default(), None));
    let post = |action: &str, body: Value| {
        answer(
            &core,
            "POST",
            &format!("/api/{action}?lang=en"),
            &body.to_string(),
        )
    };
    assert_eq!(
        post(
            "add_rule",
            json!({"pattern": "example.org", "subdomains": true})
        ),
        json!({"ok": true})
    );
    assert_eq!(
        post(
            "add_rule",
            json!({"pattern": "example.org", "subdomains": true})
        )["error"],
        "This rule already exists."
    );
    assert_eq!(
        post("add_rule", json!({"pattern": "not a domain"}))["error"],
        "Invalid DNS rule."
    );
    // A wildcard ignores the flag, as in the window.
    post(
        "add_rule",
        json!({"pattern": "*.x.com", "subdomains": true}),
    );
    let state = answer(&core, "GET", "/api/state", "");
    assert_eq!(
        state["rules"][1],
        json!({"pattern": "*.x.com", "subdomains": false})
    );
    post(
        "remove_rule",
        json!({"pattern": "example.org", "subdomains": true}),
    );
    assert_eq!(
        answer(&core, "GET", "/api/state", "")["rules"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    post("hide_domain", json!({"pattern": "a.example"}));
    post("hide_domain", json!({"pattern": "b.example"}));
    assert_eq!(
        post("hide_domain", json!({"pattern": "a.example"}))["error"],
        "This domain is already hidden."
    );
    // An edit replaces its row in place, and may keep its own name.
    assert_eq!(
        post(
            "hide_domain",
            json!({"pattern": "c.example", "replaces": {"pattern": "a.example"}})
        ),
        json!({"ok": true})
    );
    assert_eq!(
        post(
            "hide_domain",
            json!({"pattern": "c.example", "subdomains": true, "replaces": {"pattern": "c.example"}})
        ),
        json!({"ok": true})
    );
    let hidden = answer(&core, "GET", "/api/state", "")["hidden"].clone();
    assert_eq!(
        hidden,
        json!([{"pattern": "c.example", "subdomains": true}, {"pattern": "b.example", "subdomains": false}])
    );
    post(
        "unhide_domain",
        json!({"pattern": "b.example", "subdomains": false}),
    );
    post("set_hide_banned", json!({"value": false}));
    let saved: Settings = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.hidden_domains.len(), 1);
    assert!(saved.show_banned_traffic);
    assert_eq!(saved.dns_rules.len(), 1);
}

#[test]
fn network_settings_are_checked_and_the_desktop_fields_survive() {
    let path = scratch("config");
    // A file the desktop window wrote, with fields the page never shows.
    let desktop: Settings = serde_json::from_str(
        r#"{"listen":"0.0.0.0","answer":"192.168.1.27","zoom":1.25,"close_action":"hide","hide_hinted":true}"#,
    )
    .unwrap();
    let core = Mutex::new(Core::with(Some(path.clone()), desktop, None));
    let post = |action: &str, body: Value| {
        answer(
            &core,
            "POST",
            &format!("/api/{action}?lang=en"),
            &body.to_string(),
        )
    };
    assert_eq!(
        post(
            "set_config",
            json!({"answer": "10.0.0.5", "listen": "0.0.0.0"})
        ),
        json!({"ok": true})
    );
    assert!(
        post(
            "set_config",
            json!({"answer": "0.0.0.0", "listen": "0.0.0.0"})
        )["error"]
            .is_string()
    );
    assert_eq!(
        post(
            "set_config",
            json!({"answer": "10.0.0.5", "listen": "224.0.0.1"})
        )["error"],
        "Invalid IPv4 listen address."
    );
    assert_eq!(
        post("set_upstream", json!({"value": "not an address"}))["error"],
        "Invalid upstream DNS address."
    );
    assert_eq!(
        post("set_upstream", json!({"value": "9.9.9.9:53"})),
        json!({"ok": true})
    );
    post(
        "set_settings",
        json!({"language": "de", "theme": "dark", "force_standalone": true}),
    );
    let state = answer(&core, "GET", "/api/state", "");
    assert_eq!(state["answer"], "10.0.0.5");
    assert_eq!(state["upstream"], "9.9.9.9:53");
    assert_eq!(
        (&state["language"], &state["theme"]),
        (&json!("de"), &json!("dark"))
    );
    // null returns to the browser's language.
    post("set_settings", json!({"language": null}));
    assert_eq!(
        answer(&core, "GET", "/api/state", "")["language"],
        Value::Null
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(saved["zoom"], 1.25);
    assert_eq!(saved["close_action"], "hide");
    assert_eq!(saved["hide_hinted"], true);
    assert_eq!(saved["answer"], "10.0.0.5");
}

#[test]
fn first_start_exposes_the_embedded_scripts() {
    let core = Mutex::new(core("embedded-scripts"));
    let state = answer(&core, "GET", "/api/state", "");
    assert!(
        state["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|script| script["name"] == "CivSwitchFS")
    );
    assert_eq!(state["run"]["status"], "idle");
}

#[test]
fn the_catalog_merges_local_changes_and_survives_invalid_yaml() {
    let path = scratch("catalog-overrides");
    let dir = path.parent().unwrap();
    let local = dir.join("scripts.yaml");
    std::fs::create_dir_all(dir).unwrap();
    let startup = || Mutex::new(Core::with(Some(path.clone()), Settings::default(), None));
    let state = || answer(&startup(), "GET", "/api/state", "");
    let baseline = state()["scripts"].clone();
    assert!(
        baseline
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "CivSwitchFS")
    );

    let yaml = r#"scripts:
  - id: civswitchfs
    name: My Replacement
    zip: https://example.com/replacement.zip
    exec: echo replacement
  - name: My Tool
    zip: https://example.com/tool.zip
    exec: echo tool
"#;
    std::fs::write(&local, yaml).unwrap();
    let customized = state();
    let names: Vec<_> = customized["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|script| script["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"My Replacement"));
    assert!(names.contains(&"My Tool"));
    assert!(!names.contains(&"CivSwitchFS"));
    for entry in baseline.as_array().unwrap() {
        if entry["name"] != "CivSwitchFS" {
            assert!(customized["scripts"].as_array().unwrap().contains(entry));
        }
    }
    assert_eq!(std::fs::read_to_string(&local).unwrap(), yaml);
    assert_eq!(customized["run"]["status"], "idle");

    std::fs::write(&local, "disabled: [civswitchfs]\n").unwrap();
    let remaining: Vec<_> = baseline
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["name"] != "CivSwitchFS")
        .cloned()
        .collect();
    assert_eq!(state()["scripts"], json!(remaining));

    std::fs::write(&local, "scripts: [").unwrap();
    let invalid = state();
    assert_eq!(invalid["scripts"], baseline);
    assert!(invalid["error"].is_string());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unconfirmed_script_source_never_runs() {
    let core = Mutex::new(core("scripts"));
    // An unknown ID must never start a script.
    let refused = answer(
        &core,
        "POST",
        "/api/run_script?lang=en",
        r#"{"id":"x","ip":"192.168.1.60"}"#,
    );
    assert!(refused["error"].is_string());
    assert_eq!(
        answer(&core, "GET", "/api/state", "")["run"]["status"],
        "idle"
    );
}

/// A flat script: one implicit command, as the flat YAML form reads.
fn flat_script(id: &str, name: &str, url: &str) -> Script {
    Script {
        id: id.into(),
        name: name.into(),
        source: ScriptSource::Repo {
            url: url.into(),
            reference: "main".into(),
        },
        deps: Deps::default(),
        commands: vec![ScriptCommand {
            name: None,
            dir: None,
            pre: Vec::new(),
            exec: Vec::new(),
            post: Vec::new(),
        }],
        visible: true,
    }
}

/// A script of named commands, as a `commands:` block reads.
fn command_script(id: &str, name: &str, url: &str, commands: &[&str]) -> Script {
    let named = |command: &str| ScriptCommand {
        name: Some(command.into()),
        dir: None,
        pre: Vec::new(),
        exec: Vec::new(),
        post: Vec::new(),
    };
    let mut script = flat_script(id, name, url);
    script.commands = commands.iter().map(|command| named(command)).collect();
    script
}

/// One launch the fake recorded: what the action decided.
#[derive(Debug, PartialEq, Eq)]
struct Launch {
    script: String,
    command: Option<String>,
    ip: Ipv4Addr,
    update: bool,
}

/// A runner that records the launches the actions make and runs
/// nothing: these tests check what the page decides, not what a real
/// run would do.
struct FakeRunner {
    launches: Mutex<Vec<Launch>>,
    confirms: Mutex<Vec<u64>>,
    status: Mutex<Status>,
    console: Console,
}
impl Default for FakeRunner {
    fn default() -> Self {
        FakeRunner {
            launches: Mutex::new(Vec::new()),
            confirms: Mutex::new(Vec::new()),
            status: Mutex::new(Status::Idle),
            console: Console::default(),
        }
    }
}
impl ScriptRunner for FakeRunner {
    fn launch(
        &self,
        script: Script,
        command: Option<String>,
        ip: Ipv4Addr,
        _data_dir: PathBuf,
        update: bool,
        _force_standalone: bool,
    ) -> Result<(), String> {
        self.launches.lock().unwrap().push(Launch {
            script: script.id,
            command,
            ip,
            update,
        });
        Ok(())
    }
    fn stop(&self) {}
    fn confirm(&self, token: u64) {
        self.confirms.lock().unwrap().push(token);
    }
    fn active(&self) -> bool {
        matches!(
            self.status(),
            Status::Running { .. } | Status::Waiting { .. }
        )
    }
    fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    fn console(&self) -> Console {
        self.console.clone()
    }
}

#[test]
fn the_scripts_payload_lists_each_command_with_its_label() {
    let core = Mutex::new(core("scripts-payload"));
    let mut hidden = flat_script("hidden", "Hidden", "https://example.com/hidden");
    hidden.visible = false;
    core.lock().unwrap().set_scripts(vec![
        flat_script("flat", "Flat", "https://example.com/flat"),
        command_script(
            "multi",
            "Multi",
            "https://example.com/multi",
            &["Permanant", "Temporaire"],
        ),
        hidden,
    ]);
    let scripts = answer(&core, "GET", "/api/state", "")["scripts"].clone();
    // Only the visible scripts are served.
    assert_eq!(scripts.as_array().unwrap().len(), 2);
    assert_eq!(scripts[0]["id"], "flat");
    assert_eq!(scripts[0]["name"], "Flat");
    assert_eq!(scripts[0]["url"], "https://example.com/flat");
    assert_eq!(scripts[0]["confirmed"], false);
    // A flat script's single implicit command: no name, the script's
    // name alone as its label.
    assert_eq!(
        scripts[0]["commands"],
        json!([{ "name": null, "label": "Flat" }])
    );
    // A `commands:` script: one entry per command, each with the
    // composite label.
    assert_eq!(
        scripts[1]["commands"],
        json!([
            { "name": "Permanant", "label": "Multi - Permanant" },
            { "name": "Temporaire", "label": "Multi - Temporaire" },
        ])
    );
}

#[test]
fn a_command_script_runs_the_command_the_page_names() {
    let core = Mutex::new(core("scripts-named"));
    let fake = Arc::new(FakeRunner::default());
    core.lock().unwrap().set_runner(fake.clone());
    core.lock().unwrap().set_scripts(vec![command_script(
        "multi",
        "Multi",
        "https://example.com/multi",
        &["Permanant", "Temporaire"],
    )]);
    // Run, then Update and run: both carry the command's name.
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"multi","ip":"192.168.1.60","command":"Temporaire","confirmed":true}"#,
        ),
        json!({"ok": true})
    );
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"multi","ip":"192.168.1.60","command":"Permanant","update":true,"confirmed":true}"#,
        ),
        json!({"ok": true})
    );
    let ip: Ipv4Addr = "192.168.1.60".parse().unwrap();
    assert_eq!(
        *fake.launches.lock().unwrap(),
        vec![
            Launch {
                script: "multi".into(),
                command: Some("Temporaire".into()),
                ip,
                update: false,
            },
            Launch {
                script: "multi".into(),
                command: Some("Permanant".into()),
                ip,
                update: true,
            },
        ]
    );
}

#[test]
fn a_flat_script_runs_its_implicit_command_without_a_name() {
    let core = Mutex::new(core("scripts-flat"));
    let fake = Arc::new(FakeRunner::default());
    core.lock().unwrap().set_runner(fake.clone());
    core.lock().unwrap().set_scripts(vec![flat_script(
        "flat",
        "Flat",
        "https://example.com/flat",
    )]);
    // The menu sends the command it chose; for a flat script that is
    // the implicit one, whose name is null.
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"flat","ip":"192.168.1.60","command":null,"confirmed":true}"#,
        ),
        json!({"ok": true})
    );
    // A request that names no command at all runs the same implicit
    // one, exactly as before commands were named.
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"flat","ip":"192.168.1.60","confirmed":true}"#,
        ),
        json!({"ok": true})
    );
    let ip: Ipv4Addr = "192.168.1.60".parse().unwrap();
    assert_eq!(
        *fake.launches.lock().unwrap(),
        vec![
            Launch {
                script: "flat".into(),
                command: None,
                ip,
                update: false,
            },
            Launch {
                script: "flat".into(),
                command: None,
                ip,
                update: false,
            },
        ]
    );
}

#[test]
fn a_command_script_without_a_valid_command_is_refused() {
    let core = Mutex::new(core("scripts-refused"));
    let fake = Arc::new(FakeRunner::default());
    core.lock().unwrap().set_runner(fake.clone());
    core.lock().unwrap().set_scripts(vec![command_script(
        "multi",
        "Multi",
        "https://example.com/multi",
        &["Permanant", "Temporaire"],
    )]);
    // Refused before the source confirmation is even asked: a missing
    // or unknown command never falls back to a default run.
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"multi","ip":"192.168.1.60","confirmed":true}"#,
        )["error"],
        "Commande introuvable."
    );
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"multi","ip":"192.168.1.60","command":"Nope","confirmed":true}"#,
        )["error"],
        "Commande introuvable."
    );
    // Nothing was launched and the run slot is untouched.
    assert!(fake.launches.lock().unwrap().is_empty());
    assert_eq!(
        answer(&core, "GET", "/api/state", "")["run"]["status"],
        "idle"
    );
    // The refusals confirmed nothing: the source is still unconfirmed.
    assert_eq!(
        answer(
            &core,
            "POST",
            "/api/run_script?lang=en",
            r#"{"id":"multi","ip":"192.168.1.60","command":"Permanant"}"#,
        )["error"],
        "Source non confirmée."
    );
}

#[test]
fn the_running_status_shows_the_composite_label() {
    let core = Mutex::new(core("scripts-running"));
    let fake = Arc::new(FakeRunner::default());
    // The runner already composes the label the payload serves; the
    // page must show it as the run's line, not the plain script name.
    *fake.status.lock().unwrap() = Status::Running {
        script: "Multi - Temporaire".into(),
        ip: "192.168.1.60".parse().unwrap(),
    };
    core.lock().unwrap().set_runner(fake);
    let run = answer(&core, "GET", "/api/state", "")["run"].clone();
    assert_eq!(run["status"], "running");
    assert_eq!(run["detail"], "Multi - Temporaire (192.168.1.60)");
    assert_eq!(run["active"], true);
}

#[test]
fn the_waiting_status_carries_the_prompt() {
    let core = Mutex::new(core("scripts-waiting"));
    let fake = Arc::new(FakeRunner::default());
    *fake.status.lock().unwrap() = Status::Waiting {
        message: "Wait for it".into(),
        token: 41,
        page: None,
    };
    core.lock().unwrap().set_runner(fake);
    let run = answer(&core, "GET", "/api/state", "")["run"].clone();
    assert_eq!(run["status"], "waiting");
    assert_eq!(run["detail"], "Wait for it");
    assert_eq!(run["active"], true);
    assert_eq!(run["waiting_token"], 41);
}

#[test]
fn confirm_script_reaches_the_runner() {
    let core = Mutex::new(core("scripts-confirm"));
    let fake = Arc::new(FakeRunner::default());
    *fake.status.lock().unwrap() = Status::Waiting {
        message: "Wait for it".into(),
        token: 41,
        page: None,
    };
    core.lock().unwrap().set_runner(fake.clone());
    assert_eq!(
        answer(&core, "POST", "/api/confirm_script", r#"{"token":41}"#),
        json!({"ok": true})
    );
    assert_eq!(*fake.confirms.lock().unwrap(), vec![41]);
}

#[test]
fn a_waiting_page_serves_its_parsed_doc() {
    let core = Mutex::new(core("scripts-waiting-page"));
    let fake = Arc::new(FakeRunner::default());
    *fake.status.lock().unwrap() = Status::Waiting {
        message: "Preparation".into(),
        token: 7,
        page: Some("# Preparation\n\nRead [the guide](https://example.com/guide).".into()),
    };
    core.lock().unwrap().set_runner(fake);
    let run = answer(&core, "GET", "/api/state", "")["run"].clone();
    assert_eq!(run["status"], "waiting");
    assert_eq!(run["detail"], "Preparation");
    assert_eq!(run["waiting_token"], 7);
    assert_eq!(
        run["page"]["blocks"][0],
        json!({"Heading": {"level": 1, "spans": [{"Text": "Preparation"}]}})
    );
    assert_eq!(
        run["page"]["blocks"][1],
        json!({"Para": {"spans": [
            {"Text": "Read "},
            {"Link": {"text": "the guide", "url": "https://example.com/guide"}},
            {"Text": "."},
        ]}})
    );
}

#[test]
fn confirm_script_is_unchanged_for_pages() {
    let core = Mutex::new(core("scripts-confirm-page"));
    let fake = Arc::new(FakeRunner::default());
    *fake.status.lock().unwrap() = Status::Waiting {
        message: "Preparation".into(),
        token: 7,
        page: Some("# Preparation\n\nRead [the guide](https://example.com/guide).".into()),
    };
    core.lock().unwrap().set_runner(fake.clone());
    assert_eq!(
        answer(&core, "POST", "/api/confirm_script", r#"{"token":7}"#),
        json!({"ok": true})
    );
    assert_eq!(*fake.confirms.lock().unwrap(), vec![7]);
}
