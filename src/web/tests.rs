//! The web build's own tests: the request parser, the two access
//! checks, and the actions of the page against a scratch settings file.

use crate::http::{Request, authorized, query_value, read_request, respond, same_origin};
use crate::i18n::{Language, Settings};
use crate::state::Core;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Mutex;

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
fn an_unconfirmed_script_source_never_runs() {
    let core = Mutex::new(core("scripts"));
    // No scripts.yaml in a scratch setup: the script is simply unknown.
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
