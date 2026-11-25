//! What the web page drives: the same services, lists and settings as
//! the desktop window, behind one lock. The settings file is the
//! desktop's own `settings.json`, so the two builds can share it.

use crate::banned;
use crate::i18n::{self, Language, SavedDevice, SavedRule, Settings};
use crate::locals;
use crate::neighbors::Neighbors;
use crate::runner::{
    self, Runner, Status,
    config::{Script, ScriptCommand, Source as ScriptSource},
    exec::{Console, Stream},
};
use crate::theme_choice::ThemeChoice;
use crate::upstream::{self, HostUpstream};
use nx2_station::{
    config::{Config, DNS_PORT, HTTP_PORT},
    dns::{self, DnsRule},
    history::{Category, History, Source},
    server::{DnsForwarding, Server},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::UNIX_EPOCH,
};

/// Longest device name kept, in characters; the desktop's limit.
const MAX_NAME: usize = 40;

pub struct Core {
    path: Option<PathBuf>,
    /// The file as last read or written: the fields only the desktop
    /// window uses (zoom, close action…) go back to disk untouched.
    saved: Settings,
    config: Config,
    devices: BTreeMap<Ipv4Addr, SavedDevice>,
    dns_rules: Arc<RwLock<Vec<DnsRule>>>,
    upstream_override: Arc<Mutex<String>>,
    banned: Arc<RwLock<Vec<DnsRule>>>,
    ban_file: Option<PathBuf>,
    hidden: Vec<DnsRule>,
    history: History,
    server: Option<Server>,
    error: Option<String>,
    /// The last start failed or the server died on its own.
    failed: bool,
    /// The answer address was given from outside (NX2_ANSWER_IP): it
    /// is then expected to belong to no interface the program sees.
    pinned: bool,
    neighbors: Neighbors,
    runner: Arc<dyn ScriptRunner>,
    scripts: Vec<Script>,
    data_dir: Option<PathBuf>,
}

/// The 90DNS list to refresh: its file, the live list the server
/// reads, and the ETag of the copy in hand.
pub struct BanUpdate {
    pub file: PathBuf,
    pub live: Arc<RwLock<Vec<DnsRule>>>,
    pub etag: String,
}

/// The slice of the script runner the page drives, behind a trait so
/// its tests can inject a fake that neither touches the network nor
/// spawns processes, exactly like the desktop window's. The core is
/// shared behind a lock across the page's threads, so a runner must
/// be sendable and shareable.
pub trait ScriptRunner: Send + Sync {
    /// Start one `command` of `script` against `ip`, caching downloads
    /// under `data_dir`: `None` names the implicit command a flat
    /// script carries, `Some` one of a `commands:` script's names.
    /// Fails when a run is already in progress. With `update` true an
    /// installed project is refreshed (ETag) before it runs.
    fn launch(
        &self,
        script: Script,
        command: Option<String>,
        ip: Ipv4Addr,
        data_dir: PathBuf,
        update: bool,
        force_standalone: bool,
    ) -> Result<(), String>;
    fn stop(&self);
    fn confirm(&self, token: u64);
    fn active(&self) -> bool;
    fn status(&self) -> Status;
    fn console(&self) -> Console;
}
impl ScriptRunner for Runner {
    fn launch(
        &self,
        script: Script,
        command: Option<String>,
        ip: Ipv4Addr,
        data_dir: PathBuf,
        update: bool,
        force_standalone: bool,
    ) -> Result<(), String> {
        Runner::launch(
            self,
            script,
            command,
            ip,
            data_dir,
            update,
            force_standalone,
            // The page always runs against the real network.
            runner::fetch::HttpClient::new(),
        )
    }
    fn stop(&self) {
        Runner::stop(self)
    }
    fn confirm(&self, token: u64) {
        Runner::confirm(self, token)
    }
    fn active(&self) -> bool {
        Runner::active(self)
    }
    fn status(&self) -> Status {
        Runner::status(self)
    }
    fn console(&self) -> Console {
        Runner::console(self)
    }
}

fn rule_of(saved: &SavedRule) -> DnsRule {
    DnsRule {
        pattern: saved.pattern.trim().to_owned(),
        // A wildcard covers whole labels and ignores the flag.
        subdomains: saved.subdomains && !saved.pattern.contains('*'),
    }
}
/// The valid rules of a saved list, the first of each kept.
fn restore_rules(saved: &[SavedRule]) -> Vec<DnsRule> {
    let mut rules = Vec::new();
    for rule in saved.iter().map(rule_of) {
        if dns::validate_rule(&rule.pattern).is_ok() && !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    rules
}
fn saved_rules(rules: &[DnsRule]) -> Vec<SavedRule> {
    rules
        .iter()
        .map(|rule| SavedRule {
            pattern: rule.pattern.clone(),
            subdomains: rule.subdomains,
        })
        .collect()
}
fn clean_name(name: &str) -> Option<String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}
fn source_url(source: &ScriptSource) -> &str {
    match source {
        ScriptSource::Repo { url, .. } | ScriptSource::Zip { url } => url,
    }
}
fn source_id(source: Source) -> String {
    match source {
        Source::Device(ip) => ip.to_string(),
        Source::Overflow => "overflow".into(),
        Source::Server => "server".into(),
    }
}
fn source_of(id: &str) -> Option<Source> {
    match id {
        "overflow" => Some(Source::Overflow),
        "server" => Some(Source::Server),
        ip => ip.parse::<IpAddr>().ok().map(Source::Device),
    }
}
fn unicast(text: &str) -> Option<Ipv4Addr> {
    text.trim()
        .parse::<Ipv4Addr>()
        .ok()
        .filter(|ip| !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()))
}
/// The command a run request names: the one it names, or - when it
/// names none - the implicit command of a flat script, the only one
/// that runs without a name. A `commands:` script whose name is
/// missing or unknown gives `None`: it is refused, never run by
/// default.
fn named_command<'a>(script: &'a Script, wanted: Option<&str>) -> Option<&'a ScriptCommand> {
    match wanted {
        Some(name) => script
            .commands
            .iter()
            .find(|command| command.name.as_deref() == Some(name)),
        None => script
            .commands
            .first()
            .filter(|command| command.name.is_none()),
    }
}
fn text_of<'a>(body: &'a Value, field: &str) -> &'a str {
    body.get(field).and_then(Value::as_str).unwrap_or_default()
}
fn flag_of(body: &Value, field: &str) -> bool {
    body.get(field).and_then(Value::as_bool).unwrap_or(false)
}

impl Core {
    /// Load the settings and get everything ready; nothing listens yet.
    pub fn load() -> Self {
        let (saved, error) = match i18n::load_settings() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error)),
        };
        Self::with(i18n::config_path(), saved, error)
    }
    /// The same, from settings already in hand and a file to save to.
    pub fn with(path: Option<PathBuf>, saved: Settings, mut error: Option<String>) -> Self {
        let mut config = saved.network.clone();
        // In a container the address the consoles must use is the
        // host's, which nothing inside can see: NX2_ANSWER_IP says it.
        // Otherwise the saved address is kept while it still belongs
        // to an interface, and the best detected one replaces it.
        let locals = locals::local_ipv4s();
        let mut pinned = false;
        if let Some(ip) = std::env::var("NX2_ANSWER_IP")
            .ok()
            .as_deref()
            .and_then(unicast)
        {
            config.answer = ip;
            pinned = true;
        } else if !locals.iter().any(|(_, ip)| *ip == config.answer)
            && let Some(best) = locals::best(&locals)
        {
            config.answer = best;
        }
        let history = History::default();
        let mut devices = BTreeMap::new();
        for mut device in saved.devices.clone() {
            device.name = device.name.as_deref().and_then(clean_name);
            if devices.contains_key(&device.ip) || !(device.added || device.name.is_some()) {
                continue;
            }
            if device.added {
                history.add_device(device.ip.into());
            }
            devices.insert(device.ip, device);
        }
        let live_override = saved.upstream_override.trim().to_owned();
        let live_override =
            if live_override.is_empty() || upstream::parse_override(&live_override).is_some() {
                live_override
            } else {
                String::new()
            };
        let ban_file = path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.join("banned-domains.txt"));
        let banned = ban_file
            .as_deref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| banned::load_ban_file(&text))
            .filter(|rules| !rules.is_empty())
            .unwrap_or_else(banned::fallback);
        let scripts = match i18n::resolve_scripts_path().map(std::fs::read_to_string) {
            Some(Ok(text)) => runner::config::load_scripts(&text).unwrap_or_else(|e| {
                error.get_or_insert(format!("scripts.yaml illisible : {e}"));
                Vec::new()
            }),
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                error.get_or_insert(format!("Lecture de scripts.yaml : {e}"));
                Vec::new()
            }
            _ => Vec::new(),
        };
        Self {
            path,
            config,
            devices,
            dns_rules: Arc::new(RwLock::new(restore_rules(&saved.dns_rules))),
            upstream_override: Arc::new(Mutex::new(live_override)),
            banned: Arc::new(RwLock::new(banned)),
            ban_file,
            hidden: restore_rules(&saved.hidden_domains),
            history,
            server: None,
            error,
            failed: false,
            pinned,
            neighbors: Neighbors::default(),
            runner: Arc::new(Runner::new()),
            scripts,
            data_dir: i18n::data_dir(),
            saved,
        }
    }
    /// What the ban-list update needs.
    pub fn ban_update(&self) -> Option<BanUpdate> {
        Some(BanUpdate {
            file: self.ban_file.clone()?,
            live: self.banned.clone(),
            etag: self.saved.banned_etag.clone(),
        })
    }
    /// Keep an error for the page to show.
    pub fn report(&mut self, error: String) {
        self.error = Some(error);
    }
    pub fn store_ban_etag(&mut self, etag: String) {
        self.saved.banned_etag = etag;
        let _ = self.persist();
    }
    fn rules(&self) -> Vec<DnsRule> {
        self.dns_rules
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    fn persist(&mut self) -> Result<(), String> {
        self.saved.network = self.config.clone();
        self.saved.devices = self.devices.values().cloned().collect();
        self.saved.dns_rules = saved_rules(&self.rules());
        self.saved.hidden_domains = saved_rules(&self.hidden);
        self.saved.upstream_override = self
            .upstream_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let path = self
            .path
            .as_ref()
            .ok_or("Répertoire de configuration utilisateur introuvable")?;
        std::fs::create_dir_all(path.parent().ok_or("Répertoire invalide")?)
            .map_err(|e| e.to_string())?;
        let data = serde_json::to_string_pretty(&self.saved).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| format!("Enregistrement des paramètres : {e}"))
    }
    fn running(&self) -> bool {
        self.server.as_ref().is_some_and(Server::is_running)
    }
    pub fn start(&mut self) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        self.server.take();
        self.error = None;
        self.config.validate()?;
        let own = SocketAddr::new(IpAddr::V4(self.config.listen), self.config.dns_port);
        let forwarding = DnsForwarding {
            rules: self.dns_rules.clone(),
            banned: self.banned.clone(),
            upstream: Arc::new(HostUpstream::new(Some(own), self.upstream_override.clone())),
        };
        match Server::start(self.config.clone(), self.history.clone(), Some(forwarding)) {
            Ok(server) => {
                self.server = Some(server);
                self.failed = false;
                self.persist()
            }
            Err(e) => {
                self.failed = true;
                Err(format!(
                    "Démarrage impossible : {e}. Vérifier les ports, l'adresse et les permissions."
                ))
            }
        }
    }
    /// Apply one action of the page. The error, if any, is one of the
    /// internal French diagnostics the language files translate.
    pub fn act(&mut self, action: &str, body: &Value) -> Result<(), String> {
        match action {
            "start" => self.start(),
            "stop" => {
                self.server.take();
                self.failed = false;
                Ok(())
            }
            "dismiss_error" => {
                self.error = None;
                self.failed = false;
                Ok(())
            }
            "set_config" => {
                if self.running() {
                    return Err("Arrêtez les services pour modifier ces réglages.".into());
                }
                let answer = unicast(text_of(body, "answer")).ok_or(
                    "L'IP de ce PC doit être une adresse IPv4 unicast accessible depuis la console.",
                )?;
                let listen = text_of(body, "listen")
                    .trim()
                    .parse::<Ipv4Addr>()
                    .ok()
                    .filter(|ip| !(ip.is_multicast() || ip.is_broadcast()))
                    .ok_or("Adresse d'écoute IPv4 invalide.")?;
                let config = Config {
                    listen,
                    answer,
                    ..self.config.clone()
                };
                config.validate()?;
                self.config = config;
                self.persist()
            }
            "set_upstream" => {
                let text = text_of(body, "value").trim().to_owned();
                if !text.is_empty() && upstream::parse_override(&text).is_none() {
                    return Err("Adresse DNS amont invalide.".into());
                }
                *self
                    .upstream_override
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = text;
                self.persist()
            }
            "add_device" => {
                let ip =
                    unicast(text_of(body, "ip")).ok_or("Adresse IPv4 de l'équipement invalide.")?;
                if self.devices.get(&ip).is_some_and(|device| device.added) {
                    return Err("Cet équipement est déjà ajouté.".into());
                }
                let device = self.devices.entry(ip).or_insert(SavedDevice {
                    ip,
                    name: None,
                    added: false,
                });
                device.added = true;
                if let Some(name) = clean_name(text_of(body, "name")) {
                    device.name = Some(name);
                }
                self.history.add_device(ip.into());
                self.persist()
            }
            "remove_device" => {
                let ip =
                    unicast(text_of(body, "ip")).ok_or("Adresse IPv4 de l'équipement invalide.")?;
                self.devices.remove(&ip);
                self.history.remove_device(ip.into());
                self.persist()
            }
            "name_device" => {
                let ip =
                    unicast(text_of(body, "ip")).ok_or("Adresse IPv4 de l'équipement invalide.")?;
                match clean_name(text_of(body, "name")) {
                    Some(name) => {
                        self.devices
                            .entry(ip)
                            .or_insert(SavedDevice {
                                ip,
                                name: None,
                                added: false,
                            })
                            .name = Some(name);
                    }
                    // Only added or named devices are worth saving.
                    None if self.devices.get(&ip).is_some_and(|device| !device.added) => {
                        self.devices.remove(&ip);
                    }
                    None => {
                        if let Some(device) = self.devices.get_mut(&ip) {
                            device.name = None;
                        }
                    }
                }
                self.persist()
            }
            "reset_counters" => {
                self.history.clear();
                Ok(())
            }
            "add_rule" => {
                let rule = rule_of(&SavedRule {
                    pattern: text_of(body, "pattern").to_owned(),
                    subdomains: flag_of(body, "subdomains"),
                });
                dns::validate_rule(&rule.pattern).map_err(|_| "Règle DNS invalide.")?;
                {
                    let mut rules = self.dns_rules.write().unwrap_or_else(|p| p.into_inner());
                    if rules.contains(&rule) {
                        return Err("Cette règle existe déjà.".into());
                    }
                    rules.push(rule);
                }
                self.persist()
            }
            "remove_rule" => {
                let pattern = text_of(body, "pattern");
                let subdomains = flag_of(body, "subdomains");
                self.dns_rules
                    .write()
                    .unwrap_or_else(|p| p.into_inner())
                    .retain(|rule| !(rule.pattern == pattern && rule.subdomains == subdomains));
                self.persist()
            }
            "hide_domain" => {
                let rule = rule_of(&SavedRule {
                    pattern: text_of(body, "pattern").to_owned(),
                    subdomains: flag_of(body, "subdomains"),
                });
                dns::validate_rule(&rule.pattern).map_err(|_| "Domaine invalide.")?;
                // An edit names the rule it replaces.
                let replaced = body.get("replaces").map(|old| {
                    rule_of(&SavedRule {
                        pattern: text_of(old, "pattern").to_owned(),
                        subdomains: flag_of(old, "subdomains"),
                    })
                });
                let others = self
                    .hidden
                    .iter()
                    .filter(|known| Some(*known) != replaced.as_ref());
                if others.clone().any(|known| *known == rule) {
                    return Err("Ce domaine est déjà masqué.".into());
                }
                match replaced.and_then(|old| self.hidden.iter().position(|known| *known == old)) {
                    Some(index) => self.hidden[index] = rule,
                    None => self.hidden.push(rule),
                }
                self.persist()
            }
            "unhide_domain" => {
                let pattern = text_of(body, "pattern");
                let subdomains = flag_of(body, "subdomains");
                self.hidden
                    .retain(|rule| !(rule.pattern == pattern && rule.subdomains == subdomains));
                self.persist()
            }
            "set_hide_banned" => {
                self.saved.show_banned_traffic = !flag_of(body, "value");
                self.persist()
            }
            "set_settings" => {
                if let Some(code) = body.get("language") {
                    // null follows the browser, a code pins a language.
                    self.saved.language = code.as_str().and_then(Language::from_code);
                }
                if let Some(theme) = body.get("theme")
                    && let Ok(theme) = serde_json::from_value::<ThemeChoice>(theme.clone())
                {
                    self.saved.theme = theme;
                }
                if let Some(force) = body.get("force_standalone").and_then(Value::as_bool) {
                    self.saved.force_standalone = force;
                }
                self.persist()
            }
            "run_script" => {
                let ip =
                    unicast(text_of(body, "ip")).ok_or("Adresse IPv4 de l'équipement invalide.")?;
                let script = self
                    .scripts
                    .iter()
                    .find(|script| script.id == text_of(body, "id"))
                    .cloned()
                    .ok_or("Script introuvable.")?;
                // Refused before anything runs: a command the script
                // does not define never falls back to a default one.
                let command = named_command(&script, body.get("command").and_then(Value::as_str))
                    .ok_or("Commande introuvable.")?
                    .name
                    .clone();
                // The page asks before the first run of a source and
                // says so here; an unconfirmed source never runs.
                let url = source_url(&script.source).to_owned();
                if !self.saved.confirmed_sources.contains(&url) {
                    if !flag_of(body, "confirmed") {
                        return Err("Source non confirmée.".into());
                    }
                    self.saved.confirmed_sources.push(url);
                    let _ = self.persist();
                }
                let data_dir = self
                    .data_dir
                    .clone()
                    .ok_or("Répertoire de données introuvable.")?;
                self.runner
                    .launch(
                        script,
                        command,
                        ip,
                        data_dir,
                        flag_of(body, "update"),
                        self.saved.force_standalone,
                    )
                    .map_err(|_| "Un script est déjà en cours.".to_owned())
            }
            "confirm_script" => {
                if let Some(token) = body.get("token").and_then(Value::as_u64) {
                    self.runner.confirm(token);
                }
                Ok(())
            }
            "stop_script" => {
                self.runner.stop();
                Ok(())
            }
            "clear_console" => {
                if !self.runner.active() {
                    self.runner.console().clear();
                }
                Ok(())
            }
            _ => Err("Action inconnue.".into()),
        }
    }
    /// Everything the page shows, in the language it asks for.
    pub fn state(&mut self, language: Language) -> Value {
        // A server that died on its own is noticed here, like the
        // window's periodic check.
        if self
            .server
            .as_ref()
            .is_some_and(|server| !server.is_running())
        {
            self.server.take();
            self.failed = true;
            self.error = Some(
                "Les services se sont arrêtés. Consulter la ligne « serveur » avant de redémarrer."
                    .into(),
            );
        }
        let devices: Vec<Value> = self
            .history
            .devices()
            .into_iter()
            .map(|row| {
                let ip = match row.source {
                    Source::Device(IpAddr::V4(ip)) => Some(ip),
                    _ => None,
                };
                let saved = ip.and_then(|ip| self.devices.get(&ip));
                json!({
                    "id": source_id(row.source),
                    "ip": ip.map(|ip| ip.to_string()),
                    "name": saved.and_then(|device| device.name.clone()),
                    "added": saved.is_some_and(|device| device.added),
                    "mac": ip.and_then(|ip| self.neighbors.mac(ip)),
                    "refused": row.counters.dns_refused,
                    "success": row.counters.dns_success,
                    "http": row.counters.http,
                    "other": row.counters.other,
                })
            })
            .collect();
        let rule_json =
            |rule: &DnsRule| json!({"pattern": rule.pattern, "subdomains": rule.subdomains});
        let (run, run_detail, waiting_token, page) = match self.runner.status() {
            Status::Idle => ("idle", String::new(), None, None),
            Status::Running { script, ip } => ("running", format!("{script} ({ip})"), None, None),
            Status::Waiting {
                message,
                token,
                page,
            } => (
                "waiting",
                message.clone(),
                Some(token),
                page.as_deref()
                    .map(|text| serde_json::to_value(runner::markdown::parse(text)).unwrap()),
            ),
            Status::Done { code } => ("done", code.to_string(), None, None),
            Status::Stopped => ("stopped", String::new(), None, None),
            Status::Failed { message } => ("failed", language.message(&message), None, None),
        };
        let console: Vec<Value> = self
            .runner
            .console()
            .snapshot()
            .into_iter()
            .map(|line| {
                json!({
                    "stream": match line.stream {
                        Stream::Out => "out",
                        Stream::Err => "err",
                        Stream::Status => "status",
                    },
                    "text": line.text,
                })
            })
            .collect();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "running": self.running(),
            "failed": self.failed && !self.running(),
            "error": self.error.as_deref().map(|error| language.message(error)),
            "listen": self.config.listen.to_string(),
            "answer": self.config.answer.to_string(),
            "answer_pinned": self.pinned,
            "dns_port": DNS_PORT,
            "http_port": HTTP_PORT,
            "listening": self.server.as_ref().map(|server| server.dns_addr().to_string()),
            "connections": self.server.as_ref().map(Server::active_connections),
            "locals": locals::local_ipv4s()
                .into_iter()
                .map(|(name, ip)| json!({"name": name, "ip": ip.to_string()}))
                .collect::<Vec<_>>(),
            "devices": devices,
            "rules": self.rules().iter().map(rule_json).collect::<Vec<_>>(),
            "hidden": self.hidden.iter().map(rule_json).collect::<Vec<_>>(),
            "hide_banned": !self.saved.show_banned_traffic,
            "banned_count": self.banned.read().unwrap_or_else(|p| p.into_inner()).len(),
            "banned_updated": self
                .ban_file
                .as_deref()
                .and_then(|file| std::fs::metadata(file).ok())
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as u64),
            "upstream": self.saved.upstream_override.clone(),
            "scripts": runner::config::visible(&self.scripts)
                .map(|script| json!({
                    "id": script.id,
                    "name": script.name,
                    "url": source_url(&script.source),
                    "confirmed": self
                        .saved
                        .confirmed_sources
                        .iter()
                        .any(|url| url == source_url(&script.source)),
                    // Every command the menu lists, each with the label
                    // every surface shows: the script's name alone for
                    // the implicit command of a flat script, "Script -
                    // Command" for a named one.
                    "commands": script
                        .commands
                        .iter()
                        .map(|command| json!({
                            "name": command.name,
                            "label": runner::config::script_label(script, command),
                        }))
                        .collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
            "run": {"status": run, "detail": run_detail, "active": self.runner.active(), "waiting_token": waiting_token, "page": page},
            "console": console,
            "language": self.saved.language.map(Language::code),
            "theme": self.saved.theme,
            "force_standalone": self.saved.force_standalone,
        })
    }
    /// The lines of one source, newest first, in the page's language.
    pub fn traffic(&self, id: &str, language: Language) -> Value {
        let Some(source) = source_of(id) else {
            return json!([]);
        };
        self.history
            .entries_of(source)
            .into_iter()
            .rev()
            .map(|entry| {
                json!({
                    "time": entry
                        .time
                        .duration_since(UNIX_EPOCH)
                        .map(|since| since.as_millis() as u64)
                        .unwrap_or(0),
                    "client": language.message(&entry.client),
                    "service": entry.protocol,
                    // The raw domain drives the row's actions; what
                    // shows may be a translated placeholder.
                    "domain": entry.target,
                    "target": language.history_target(&entry.target),
                    "plain": dns::is_plain_domain(&entry.target),
                    "kind": language.message(&entry.kind),
                    "result": language.message(&entry.result),
                    "category": match entry.category {
                        Category::DnsRefused => "refused",
                        Category::DnsSuccess => "success",
                        Category::Http => "http",
                        Category::Banned => "banned",
                        Category::Other if entry.result == "NODATA" => "neutral",
                        Category::Other => "error",
                    },
                    "hidden": (entry.category == Category::Banned && !self.saved.show_banned_traffic)
                        || self.hidden.iter().any(|rule| dns::rule_matches(rule, &entry.target)),
                    "hidden_exactly": self.hidden.iter().any(|rule| {
                        !rule.subdomains && rule.pattern.eq_ignore_ascii_case(&entry.target)
                    }),
                })
            })
            .collect()
    }
    /// The 90DNS list, searched: read-only, the first matches.
    pub fn banned(&self, needle: &str) -> Value {
        let needle = needle.to_lowercase();
        self.banned
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|rule| rule.pattern.as_str())
            .filter(|pattern| needle.is_empty() || pattern.contains(&needle))
            .take(200)
            .collect()
    }
    /// Test-only: the script list as a `scripts.yaml` would have
    /// given it, without reading the real user's file.
    #[cfg(test)]
    pub fn set_scripts(&mut self, scripts: Vec<Script>) {
        self.scripts = scripts;
    }
    /// Test-only: the runner the actions drive - a fake in the tests.
    #[cfg(test)]
    pub fn set_runner(&mut self, runner: Arc<dyn ScriptRunner>) {
        self.runner = runner;
    }
    /// The internal diagnostic, as the page's language says it.
    pub fn say(language: Language, error: &str) -> String {
        language.message(error)
    }
}
