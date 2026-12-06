use crate::{
    banned,
    i18n::{self, Language, SavedDevice, SavedRule, Settings},
    neighbors::Neighbors,
    runner::{
        self, Runner, Status,
        config::{Script, Source as ScriptSource},
        exec::{Line, Stream},
    },
    tray::{Action, Tray},
    upstream::{self, HostUpstream},
};
use eframe::egui::{self, RichText};
use nx2_station::{
    config::{Config, DNS_PORT, HTTP_PORT},
    dns::{self, DnsRule},
    history::{Category, Entry, History, Row, Source},
    server::{DnsForwarding, Server},
};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    sync::{
        Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

pub struct App {
    config: Config,
    language: Language,
    language_override: Option<Language>,
    /// Theme and zoom chosen in Settings, persisted in the settings
    /// file; the Ctrl +/- shortcuts change the zoom too.
    theme: crate::ui::theme::ThemeChoice,
    zoom: f32,
    listen: String,
    answer: String,
    history: History,
    server: Option<Server>,
    tray: Option<Tray>,
    actions: Receiver<Action>,
    error: Option<String>,
    /// One-time hint shown after the first hide, until dismissed.
    notice: Option<String>,
    /// Brief confirmation shown at the bottom of the window.
    toast: Option<crate::ui::Toast>,
    /// Whether the settings window is open.
    settings_open: bool,
    /// The dialog changed the zoom: apply it to the context after the
    /// frame, so the end-of-frame sync does not read it back first.
    zoom_pending: bool,
    /// Whether the one-time hide hint has been shown; persisted so it
    /// appears once, ever.
    hide_hinted: bool,
    /// Open traffic windows, each with its own text filter and quick
    /// filter.
    traffic: BTreeMap<Source, TrafficView>,
    /// Devices saved in the settings because they were added or named.
    devices: BTreeMap<Ipv4Addr, SavedDevice>,
    new_device: String,
    new_name: String,
    /// Device being named in the dialog, with the text typed so far.
    naming: Option<(Ipv4Addr, String)>,
    /// Domain being allowed in the dialog opened from a refused DNS row
    /// of a traffic window, with the pattern typed so far.
    allowing: Option<AllowState>,
    /// Traffic window that owns the dialog, or None when embedded.
    allowing_source: Option<Source>,
    /// Whether the DNS rules dialog is open.
    rules_open: bool,
    /// Whether the add-device dialog is open.
    add_open: bool,
    /// Whether the counter-reset confirmation is open.
    confirm_clear: bool,
    /// The add-device dialog's own refusal, shown under its field.
    add_error: Option<String>,
    /// State of the add area in the rules dialog.
    rules_add: AllowState,
    /// The rules dialog's own refusal, shown under its field.
    rules_error: Option<String>,
    /// The allow dialog's own refusal, shown under its field.
    allow_error: Option<String>,
    /// Search text of the read-only 90DNS list in the rules dialog.
    ban_search: String,
    /// The ban file on disk, for its entry count and update date.
    ban_file: Option<PathBuf>,
    neighbors: Neighbors,
    quitting: bool,
    path: Option<PathBuf>,
    /// Embedded scripts with optional local customizations.
    scripts: Vec<Script>,
    /// Source URLs the user has already agreed to run; persisted in the settings.
    confirmed_sources: Vec<String>,
    /// Always provision the private, downloaded runtime instead of reusing a
    /// compatible system one; persisted in the settings, applied at next launch.
    force_standalone: bool,
    /// Live DNS forwarding rules, shared with the server: the relay reads the
    /// list again on every query, so an edit applies without a restart.
    dns_rules: Arc<RwLock<Vec<DnsRule>>>,
    /// Manual upstream DNS address, shared with the relay client the same
    /// way: it re-reads the string on every query; empty means auto.
    /// Only a valid or empty value is ever committed here, so neither
    /// the live setting nor the settings file can hold anything else.
    upstream_override: Arc<Mutex<String>>,
    /// The override editor's own text buffer: unlike the live setting
    /// above, it may hold refused text until the user fixes it.
    override_edit: String,
    /// Field-level messages shown under their own control, set at
    /// commit time (focus loss or Enter), never per keystroke.
    listen_error: Option<String>,
    answer_error: Option<String>,
    upstream_error: Option<String>,
    /// Set by a refused start: the next pass focuses the field.
    focus_answer: bool,
    focus_listen: bool,
    /// The PC's own IPv4 addresses with their interface names, read
    /// once at startup: they feed the answer dropdown, the interface
    /// hint and the no-interface warning.
    local_ips: Vec<crate::locals::Local>,
    /// The answer is being typed by hand rather than picked from the
    /// detected addresses: the free-text field shows.
    answer_custom: bool,
    /// Whether the advanced network options are unfolded.
    advanced_open: bool,
    /// Whether the read-only 90DNS list is unfolded in the rules
    /// dialog.
    ban_open: bool,
    /// What the toast's action undoes, set when the toast carries one.
    undo: Option<Undo>,
    /// What the traffic windows leave out.
    hidden: Hidden,
    /// The hidden-domains editor is open.
    hidden_open: bool,
    hidden_source: Option<Source>,
    /// Its add / edit area, and the row being edited if any.
    hidden_add: AllowState,
    hidden_editing: Option<usize>,
    hidden_error: Option<String>,
    /// The remembered answer to the close question; None asks.
    close_action: Option<i18n::CloseAction>,
    /// The close question is showing.
    close_asking: bool,
    /// The question's "don't ask again" box.
    close_remember: bool,
    /// The last start failed or the server died on its own: the state
    /// line says Error until the next successful start or a dismissed
    /// message.
    service_failed: bool,
    /// The console was closed by hand: it stays away until the next
    /// script launch, even if the last run's output would linger.
    console_hidden: bool,
    /// The live banned-domains list, shared with the server like the
    /// rule list above: the relay re-reads it on every query, and the
    /// startup update thread swaps it in place.
    banned: Arc<RwLock<Vec<DnsRule>>>,
    /// ETag of the last fetched ban list, sent on the next conditional
    /// startup fetch; empty means none is stored.
    banned_etag: String,
    /// Raised by the startup update thread once the live list was
    /// swapped; the next UI pass takes the mailbox ETag into the state
    /// and persists it, so the thread never writes the settings.
    ban_dirty: Arc<AtomicBool>,
    /// The ETag mailbox between the update thread and the UI pass.
    ban_mailbox: Arc<Mutex<String>>,
    /// Drives script runs; the real `Runner` in the app, a fake in tests.
    runner: Arc<dyn ScriptRunner>,
    /// Private directory where runtimes and project trees are cached.
    data_dir: Option<PathBuf>,
    /// A run waiting on the confirmation dialog for its not-yet-trusted
    /// source; the Option is the chosen command's name (None for the
    /// implicit command of a flat script), the bool the update-first
    /// flag chosen in the Scripts menu.
    pending_run: Option<(Script, Option<String>, Ipv4Addr, bool)>,
    /// The setup assistant is still to be done; persisted, so leaving
    /// the app halfway brings it back at the next launch.
    setup_pending: bool,
    /// The setup assistant, open in place of the cards.
    tuto: Option<tuto::Wizard>,
}
/// The quick filters of a traffic window, above the text search.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum QuickFilter {
    #[default]
    All,
    Refused,
    Success,
    Http,
    Banned,
}
/// What one open traffic window remembers: its search text and the
/// quick filter picked above it.
#[derive(Clone, Debug, Default)]
struct TrafficView {
    text: String,
    quick: QuickFilter,
    /// Also list the lines of hidden domains.
    show_hidden: bool,
}
/// What the traffic windows leave out: the domains the user hid and,
/// unless asked otherwise, everything on the 90DNS block list.
#[derive(Clone, Debug, Default)]
struct Hidden {
    rules: Vec<DnsRule>,
    banned: bool,
}
impl Hidden {
    fn covers(&self, entry: &Entry) -> bool {
        (self.banned && entry.category == Category::Banned)
            || self
                .rules
                .iter()
                .any(|rule| dns::rule_matches(rule, &entry.target))
    }
    /// The domain is hidden by a rule of its own, which the eye of
    /// its row can therefore lift.
    fn exactly(&self, domain: &str) -> bool {
        self.rules
            .iter()
            .any(|rule| !rule.subdomains && rule.pattern.eq_ignore_ascii_case(domain))
    }
}
/// What a traffic window asks the app to do, collected during its
/// pass and applied once every window has been shown.
#[derive(Debug, Default)]
struct TrafficAsk {
    /// Open the allow dialog for this refused domain.
    allow: Option<String>,
    /// Hide this domain from the traffic windows.
    hide: Option<String>,
    /// Show this domain again.
    unhide: Option<String>,
    /// Open the hidden-domains editor.
    manage: bool,
}
/// What a toast action can put back.
enum Undo {
    /// A rule removed from the list, restored at its position.
    Rule { index: usize, rule: DnsRule },
    /// The session's counters and history, back as they were.
    Counters {
        entries: Vec<Entry>,
        counters: BTreeMap<Source, nx2_station::history::Counters>,
    },
}
/// State of a rule-entry form: the pattern typed so far and whether it
/// should cover every subdomain. Held by the allow dialog opened from a
/// refused DNS row of a traffic window and by the add area of the rules
/// dialog.
#[derive(Debug, Default, PartialEq)]
struct AllowState {
    text: String,
    subdomains: bool,
}
/// The slice of the script runner the UI needs, behind a trait so tests can
/// inject a fake that neither touches the network nor spawns processes.
trait ScriptRunner {
    /// Start one `command` of `script` against `ip`, caching downloads
    /// under `data_dir`: `None` names the implicit command a flat script
    /// carries, `Some` one of a `commands:` script's names. Fails when a
    /// run is already in progress. With `update` true an installed
    /// project is refreshed (ETag) before it runs.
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
    fn status(&self) -> Status;
    fn console_lines(&self) -> Vec<Line>;
    fn clear_console(&self);
    fn active(&self) -> bool;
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
            runner::fetch::HttpClient::new(),
        )
    }
    fn stop(&self) {
        Runner::stop(self);
    }
    fn confirm(&self, token: u64) {
        Runner::confirm(self, token);
    }
    fn status(&self) -> Status {
        Runner::status(self)
    }
    fn console_lines(&self) -> Vec<Line> {
        self.console().snapshot()
    }
    fn clear_console(&self) {
        self.console().clear();
    }
    fn active(&self) -> bool {
        Runner::active(self)
    }
}
/// Outline of every window, read from the live visuals so it stays
/// visible in light and dark alike: the undecorated windows share one
/// background colour, so overlapping ones would otherwise blend
/// together.
fn window_border(ui: &egui::Ui) -> egui::Stroke {
    let base = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Stroke::new((base.width + 0.5).max(1.0), base.color)
}
/// Longest device name kept, in characters.
const MAX_NAME: usize = 40;
enum RowAction {
    Traffic(Source),
    Name(Ipv4Addr),
    Remove(Ipv4Addr),
    /// Run the script's command (by name; None for the implicit command
    /// of a flat script) against the device; the bool is the
    /// update-first flag.
    Run(Script, Option<String>, Ipv4Addr, bool),
    /// Copy the device address to the clipboard.
    CopyIp(Ipv4Addr),
    /// Copy the device's hardware address to the clipboard.
    CopyMac(String),
}
impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let path = i18n::config_path();
        let (settings, mut error) = match i18n::load_settings() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error)),
        };
        let language = settings.language.unwrap_or_else(i18n::system_language);
        // The theme follows the desktop by default, with the shared
        // typography and spacing applied to both light and dark.
        crate::ui::theme::apply_appearance(
            &cc.egui_ctx,
            settings.theme,
            settings.zoom.clamp(0.5, 3.0),
        );
        // Inter replaces the bundled Ubuntu-Light: a normal weight
        // reads far better, and its SemiBold marks the headings.
        crate::ui::theme::install_fonts(&cc.egui_ctx);
        let config = settings.network;
        // The answer field starts with the saved address when it still
        // belongs to a live interface, else with the best detected
        // one. Only the buffer changes: the automatic choice is not
        // written to settings.json until the user confirms or edits it.
        let local_ips = crate::locals::local_ipv4s();
        let answer = prefill_answer(config.answer, &local_ips);
        let answer_custom = !local_ips.iter().any(|(_, ip)| *ip == answer);
        // The saved rules are validated once at startup; the live list then
        // lives in the App and is read by the server on every query.
        let dns_rules = Arc::new(RwLock::new(restore_rules(settings.dns_rules)));
        // The manual override is shared with the relay client: a change
        // applies to the next query without restarting the services.
        // The editor buffer may show a hand-edited invalid value for
        // the user to fix; the live setting only ever holds a valid
        // or empty one.
        let (override_edit, upstream_override) = restore_override(&settings.upstream_override);
        let upstream_override = Arc::new(Mutex::new(upstream_override));
        // The ban list starts from the file next to settings.json, or
        // from the embedded fallback when it is missing or empty; the
        // startup update then refreshes it through the same Arc the
        // server will read below.
        let ban_file = path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.join("banned-domains.txt"));
        let banned = Arc::new(RwLock::new(restore_banned(ban_file.as_deref())));
        let ban_dirty = Arc::new(AtomicBool::new(false));
        let ban_mailbox = Arc::new(Mutex::new(String::new()));
        if let Some(file) = &ban_file {
            spawn_ban_update(
                file.clone(),
                banned.clone(),
                settings.banned_etag.clone(),
                ban_dirty.clone(),
                ban_mailbox.clone(),
            );
        }
        let (tx, actions) = mpsc::channel();
        let tray = match Tray::start(cc.egui_ctx.clone(), tx, language) {
            Ok(t) => Some(t),
            Err(e) => {
                error = Some(e);
                None
            }
        };
        let history = History::default();
        let (scripts, script_error) =
            runner::config::load_catalog(i18n::resolve_scripts_path(path.as_deref()).as_deref());
        error = error.or(script_error);
        let mut app = Self {
            listen: config.listen.to_string(),
            answer: answer.to_string(),
            config,
            language,
            language_override: settings.language,
            theme: settings.theme,
            zoom: settings.zoom.clamp(0.5, 3.0),
            hide_hinted: settings.hide_hinted,
            notice: None,
            toast: None,
            settings_open: false,
            zoom_pending: false,
            devices: restore_devices(&history, settings.devices),
            new_device: String::new(),
            new_name: String::new(),
            naming: None,
            allowing: None,
            allowing_source: None,
            rules_open: false,
            add_open: false,
            confirm_clear: false,
            add_error: None,
            rules_add: AllowState::default(),
            rules_error: None,
            allow_error: None,
            ban_search: String::new(),
            ban_file: ban_file.clone(),
            neighbors: Neighbors::default(),
            history,
            server: None,
            tray,
            actions,
            error,
            traffic: BTreeMap::new(),
            quitting: false,
            path,
            scripts,
            confirmed_sources: settings.confirmed_sources,
            force_standalone: settings.force_standalone,
            dns_rules,
            upstream_override,
            override_edit,
            listen_error: None,
            answer_error: None,
            upstream_error: None,
            focus_answer: false,
            focus_listen: false,
            console_hidden: false,
            local_ips,
            answer_custom,
            advanced_open: false,
            ban_open: false,
            undo: None,
            hidden: Hidden {
                rules: restore_rules(settings.hidden_domains),
                banned: !settings.show_banned_traffic,
            },
            hidden_open: false,
            hidden_source: None,
            hidden_add: AllowState::default(),
            hidden_editing: None,
            hidden_error: None,
            close_action: settings.close_action,
            close_asking: false,
            close_remember: false,
            service_failed: false,
            banned,
            banned_etag: settings.banned_etag,
            ban_dirty,
            ban_mailbox,
            runner: Arc::new(Runner::new()),
            data_dir: i18n::data_dir(),
            pending_run: None,
            setup_pending: settings.setup_pending,
            tuto: None,
        };
        if app.setup_pending {
            app.open_tuto();
        }
        app
    }
    /// Apply a language picked from the dropdown: `None` returns to
    /// the system's language and clears the stored preference.
    fn set_language_choice(&mut self, choice: Option<Language>) {
        let language = choice.unwrap_or_else(i18n::system_language);
        self.language = language;
        self.language_override = choice;
        if let Some(tray) = &self.tray {
            tray.set_language(language);
        }
        if let Err(error) = self.persist() {
            self.error = Some(error);
        }
    }
    fn active(&self) -> bool {
        self.server.as_ref().is_some_and(Server::is_running)
    }
    fn parse_config(&self) -> Result<Config, String> {
        let listen = self
            .listen
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| "Adresse d'écoute IPv4 invalide")?;
        let answer = self
            .answer
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| "IP annoncée IPv4 invalide")?;
        let config = Config {
            listen,
            answer,
            ..Config::default()
        };
        config.validate()?;
        Ok(config)
    }
    /// The forwarding state handed to the server on start: the rule list and
    /// the override string are the very Arcs the app holds, so the relay sees
    /// later edits without a restart. `own` is our own DNS listener, which the
    /// upstream drops from the discovered resolvers to avoid a relay loop.
    fn forwarding(&self, cfg: &Config) -> DnsForwarding {
        let own = SocketAddr::new(IpAddr::V4(cfg.listen), cfg.dns_port);
        DnsForwarding {
            rules: self.dns_rules.clone(),
            // The very Arc the app and the update thread share: a
            // refreshed ban list reaches the relay without a restart.
            banned: self.banned.clone(),
            upstream: Arc::new(HostUpstream::new(Some(own), self.upstream_override.clone())),
        }
    }
    fn persist(&self) -> Result<(), String> {
        let path = self
            .path
            .as_ref()
            .ok_or("Répertoire de configuration utilisateur introuvable")?;
        std::fs::create_dir_all(path.parent().ok_or("Répertoire invalide")?)
            .map_err(|e| e.to_string())?;
        let data = serde_json::to_string_pretty(&Settings {
            network: self.config.clone(),
            language: self.language_override,
            devices: self.devices.values().cloned().collect(),
            dns_rules: self
                .dns_rules
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .map(|rule| SavedRule {
                    pattern: rule.pattern.clone(),
                    subdomains: rule.subdomains,
                })
                .collect(),
            upstream_override: self
                .upstream_override
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
            banned_etag: self.banned_etag.clone(),
            confirmed_sources: self.confirmed_sources.clone(),
            force_standalone: self.force_standalone,
            theme: self.theme,
            zoom: self.zoom,
            hide_hinted: self.hide_hinted,
            close_action: self.close_action,
            hidden_domains: self
                .hidden
                .rules
                .iter()
                .map(|rule| SavedRule {
                    pattern: rule.pattern.clone(),
                    subdomains: rule.subdomains,
                })
                .collect(),
            show_banned_traffic: !self.hidden.banned,
            setup_pending: self.setup_pending,
        })
        .map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| format!("Enregistrement des paramètres : {e}"))
    }
    /// Take a finished ban-list update into the app. The live list was
    /// already swapped by the update thread; the ETag alone needs
    /// storing, silently: a failed save shows nothing and never rolls
    /// the list back, and the next startup simply refetches.
    fn apply_ban_update(&mut self) {
        // The swap clears the flag while taking it, so one update is
        // handled exactly once whatever the save did.
        if !self.ban_dirty.swap(false, Ordering::SeqCst) {
            return;
        }
        self.banned_etag = self
            .ban_mailbox
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let _ = self.persist();
    }
    fn toggle(&mut self) {
        if self.active() {
            self.server.take();
            self.push_running_state();
            return;
        }
        self.server.take();
        self.error = None;
        // Each field explains itself where it is: a bad address shows
        // under its own control and takes the focus, never a banner.
        match self.listen.trim().parse::<Ipv4Addr>() {
            Ok(ip) if !(ip.is_multicast() || ip.is_broadcast()) => self.listen_error = None,
            _ => self.listen_error = Some("Adresse d'écoute IPv4 invalide.".into()),
        }
        match self.answer.trim().parse::<Ipv4Addr>() {
            Ok(ip) if !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()) => {
                self.answer_error = None;
            }
            _ => {
                self.answer_error = Some(
                    "L'IP de ce PC doit être une adresse IPv4 unicast accessible depuis la console."
                        .into(),
                );
            }
        }
        if self.listen_error.is_some() || self.answer_error.is_some() {
            self.focus_listen = self.listen_error.is_some();
            self.focus_answer = self.answer_error.is_some();
            return;
        }
        self.start(self.parse_config());
    }
    /// Start the services with `config`, or say why they cannot run.
    fn start(&mut self, config: Result<Config, String>) {
        match config.and_then(|cfg| {
            let forwarding = self.forwarding(&cfg);
            Server::start(cfg.clone(), self.history.clone(), Some(forwarding))
                .map(|server| (cfg, server))
        }) {
            Ok((cfg, server)) => {
                self.config = cfg;
                self.server = Some(server);
                self.service_failed = false;
                self.push_running_state();
                if let Err(e) = self.persist() {
                    self.error = Some(e);
                }
            }
            Err(e) => {
                self.service_failed = true;
                self.error = Some(format!(
                    "Démarrage impossible : {e}. Vérifier les ports, l'adresse et les permissions."
                ))
            }
        }
    }
    /// Tell the tray what runs, so its labels and icon follow. The
    /// server's own death is caught by the periodic check in logic().
    fn push_running_state(&self) {
        if let Some(tray) = &self.tray {
            tray.set_running(self.active());
        }
    }
    fn quit(&mut self, ctx: &egui::Context) {
        self.server.take();
        self.stop_runner();
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    /// Stop an active script run and wait briefly for it to wind down, so Quit
    /// does not orphan the whole download/npm/node process tree. The wait is
    /// bounded so a stubborn run cannot hang the shutdown.
    fn stop_runner(&self) {
        if !self.runner.active() {
            return;
        }
        self.runner.stop();
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.runner.active() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn show(ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
    fn open_traffic(&mut self, ctx: &egui::Context, source: Source) {
        use std::collections::btree_map::Entry as Slot;
        match self.traffic.entry(source) {
            // Already open: bring it forward and keep its filters.
            Slot::Occupied(_) => {
                ctx.send_viewport_cmd_to(traffic_viewport(source), egui::ViewportCommand::Focus);
            }
            Slot::Vacant(slot) => {
                slot.insert(TrafficView::default());
            }
        }
    }
    fn add_device(&mut self) -> Result<(), String> {
        let ip = match self.new_device.trim().parse::<Ipv4Addr>() {
            Ok(ip) if !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()) => ip,
            _ => return Err("Adresse IPv4 de l'équipement invalide.".into()),
        };
        if self.devices.get(&ip).is_some_and(|device| device.added) {
            return Err("Cet équipement est déjà ajouté.".into());
        }
        // A detected or merely named device becomes an added one and keeps
        // its name unless a new one was typed.
        let device = self.devices.entry(ip).or_insert(SavedDevice {
            ip,
            name: None,
            added: false,
        });
        device.added = true;
        if let Some(name) = clean_name(&self.new_name) {
            device.name = Some(name);
        }
        self.history.add_device(ip.into());
        self.new_device.clear();
        self.new_name.clear();
        self.persist()
    }
    /// Forgets a saved device, name included. Its row stays, as detected,
    /// only if it has traffic in this session.
    fn remove_device(&mut self, ip: Ipv4Addr) {
        self.devices.remove(&ip);
        self.history.remove_device(ip.into());
        self.traffic.remove(&Source::Device(ip.into()));
        self.error = self.persist().err();
    }
    /// Names a device, or removes its name when `name` is blank.
    fn set_name(&mut self, ip: Ipv4Addr, name: &str) {
        match clean_name(name) {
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
            None => {
                // Only added or named devices are worth saving.
                if self.devices.get(&ip).is_some_and(|device| !device.added) {
                    self.devices.remove(&ip);
                } else if let Some(device) = self.devices.get_mut(&ip) {
                    device.name = None;
                }
            }
        }
        self.error = self.persist().err();
    }
    fn name_of(&self, source: Source) -> Option<&str> {
        self.devices.get(&device_ip(source)?)?.name.as_deref()
    }
    fn name_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let Some((ip, text)) = &mut self.naming else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("device_name")).show(ctx, |ui| {
            if language.rtl() {
                ui.set_max_width(420.0);
            }
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(format!("{} {ip}", language.text("Name of"))).strong());
                ui.label(language.text("Name"));
                let field = ui.add(
                    egui::TextEdit::singleline(text)
                        .char_limit(MAX_NAME)
                        .desired_width(240.0),
                );
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                // Ready to type as soon as the dialog opens.
                if ui.memory(|memory| memory.focused().is_none()) {
                    field.request_focus();
                }
                if let Some(error) = self.allow_error.clone() {
                    ui.label(
                        RichText::new(language.message(&error))
                            .small()
                            .color(crate::ui::palette(ui).error),
                    );
                }
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    let colors = crate::ui::palette(ui);
                    save |= crate::ui::accent_button(ui, language.text("Save"), colors.success)
                        .clicked();
                    cancel |= ui.button(language.text("Cancel")).clicked();
                });
            });
        });
        if save {
            if let Some((ip, text)) = self.naming.take() {
                self.set_name(ip, &text);
            }
        } else if cancel || modal.should_close() {
            self.naming = None;
        }
    }
    /// Modal opened by a traffic window's Allow button: the refused name
    /// is prefilled, the subdomains checkbox appears only while the
    /// pattern is a plain domain, and Save adds the rule or keeps the
    /// dialog open with the reason why it could not.
    fn allow_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let Some(state) = &mut self.allowing else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("allow_domain")).show(ctx, |ui| {
            if language.rtl() {
                ui.set_max_width(420.0);
            }
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(language.text("Allow a domain")).strong());
                let field =
                    ui.add(egui::TextEdit::singleline(&mut state.text).desired_width(240.0));
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                // Ready to type as soon as the dialog opens.
                if ui.memory(|memory| memory.focused().is_none()) {
                    field.request_focus();
                }
                // A wildcard pattern covers whole labels and ignores the
                // flag, so the checkbox only makes sense for a plain
                // domain; typing one hides it again.
                if dns::is_plain_domain(&state.text) {
                    ui.checkbox(
                        &mut state.subdomains,
                        language.text("Include all subdomains"),
                    );
                }
                if let Some(error) = self.allow_error.clone() {
                    ui.label(
                        RichText::new(language.message(&error))
                            .small()
                            .color(crate::ui::palette(ui).error),
                    );
                }
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    let colors = crate::ui::palette(ui);
                    save |= crate::ui::accent_button(ui, language.text("Save"), colors.success)
                        .clicked();
                    cancel |= ui.button(language.text("Cancel")).clicked();
                });
            });
        });
        if save {
            if let Some(state) = self.allowing.take() {
                match self.add_rule(&state.text, state.subdomains) {
                    Ok(()) => {
                        self.allow_error = None;
                        self.allowing_source = None;
                        self.toast = Some(crate::ui::Toast::new(
                            self.language.text("Rule added.").to_owned(),
                        ));
                    }
                    Err(e) => {
                        // The refusal shows under the field itself; the
                        // dialog stays open with the typed pattern so
                        // the user can fix it.
                        self.allow_error = Some(e);
                        self.allowing = Some(state);
                    }
                }
            }
        } else if cancel || modal.should_close() {
            self.allowing = None;
            self.allowing_source = None;
            self.allow_error = None;
        }
    }
    /// Append a forwarding rule typed in a dialog: trims the pattern,
    /// validates it, refuses an exact (pattern, subdomains) duplicate,
    /// then appends to the live list the relay reads on every query and
    /// persists the result. Shared by the allow dialog and the rules
    /// editor.
    fn add_rule(&mut self, pattern: &str, subdomains: bool) -> Result<(), String> {
        let pattern = pattern.trim().to_owned();
        let rule = DnsRule {
            // A wildcard pattern ignores the subdomains flag, so it is
            // cleared here: the duplicate key below would otherwise
            // count ("*.x.com", true) and ("*.x.com", false) as two
            // distinct rules that match identically.
            subdomains: subdomains && !pattern.contains('*'),
            pattern,
        };
        dns::validate_rule(&rule.pattern).map_err(|_| "Règle DNS invalide.")?;
        // Scoped: the write guard must be released before persist()
        // re-reads the list.
        {
            let mut rules = self.dns_rules.write().unwrap_or_else(|p| p.into_inner());
            if rules.contains(&rule) {
                return Err("Cette règle existe déjà.".into());
            }
            rules.push(rule);
        }
        self.persist()
    }
    /// The rules editor: every live rule with its Remove button, an
    /// add area whose refusal shows under its own field, and the
    /// read-only 90DNS list that explains the Banned results. Both
    /// write the shared list the relay reads on every query and
    /// persist; removal is immediate, so nothing pretends to be
    /// cancellable: the dialog only Closes.
    fn rules_dialog(&mut self, ctx: &egui::Context) {
        if !self.rules_open {
            return;
        }
        let language = self.language;
        // A snapshot read under a short lock; the edits below happen
        // outside it.
        let rules: Vec<DnsRule> = self
            .dns_rules
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let add = &mut self.rules_add;
        let (mut add_clicked, mut close_clicked) = (false, false);
        let mut remove = None;
        let banned_count = self.banned.read().unwrap_or_else(|p| p.into_inner()).len();
        let ban_updated = self
            .ban_file
            .as_deref()
            .and_then(|file| std::fs::metadata(file).ok())
            .and_then(|meta| meta.modified().ok())
            .map(|time| {
                timestamp(time)
                    .split(' ')
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            });
        let modal = egui::Modal::new(egui::Id::unique("dns_rules")).show(ctx, |ui| {
            ui.set_max_width(480.0);
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(language.text("DNS rules")).strong());
                ui.add_space(4.0);
                // The section title names its count on one line.
                ui.label(
                    RichText::new(format!(
                        "{} ({})",
                        language.text("Domains relayed to the PC's DNS",),
                        rules.len(),
                    ))
                    .strong(),
                );
                ui.add_space(4.0);
                // The list scrolls: a long rule list never grows the
                // dialog without bound, and an empty one explains
                // itself instead of reserving blank height.
                if rules.is_empty() {
                    ui.label(
                        RichText::new(
                            language.text("No rule: no domain is relayed to the PC's DNS."),
                        )
                        .color(crate::ui::palette(ui).muted),
                    );
                }
                egui::ScrollArea::vertical()
                    .id_salt("rules_list")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (index, rule) in rules.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&rule.pattern).monospace());
                                // The mark only makes sense when the flag is set.
                                if rule.subdomains {
                                    ui.label(
                                        RichText::new(language.text("• subdomains included"))
                                            .small()
                                            .color(crate::ui::palette(ui).muted),
                                    );
                                }
                                // The removal sits at the right end of
                                // the row, a painted cross behind its
                                // translated tooltip.
                                ui.with_layout(crate::ui::trailing(ui), |ui| {
                                    let cross = crate::ui::icon_button(ui, crate::ui::Icon::Cross)
                                        .on_hover_text(language.text("Remove"));
                                    if cross.clicked() {
                                        remove = Some(index);
                                    }
                                });
                            });
                        }
                    });
                ui.add_space(8.0);
                ui.label(RichText::new(language.text("Add a rule")).strong());
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut add.text)
                            .desired_width(240.0)
                            .hint_text(language.text("example.com or *.example.com")),
                    );
                    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        add_clicked = true;
                    }
                    // Ready to type as soon as the dialog opens.
                    if ui.memory(|memory| memory.focused().is_none()) {
                        field.request_focus();
                    }
                    add_clicked |= ui.button(language.text("Add")).clicked();
                });
                // A wildcard pattern covers whole labels and ignores the
                // flag, so the checkbox only makes sense for a plain
                // domain; typing one hides it again.
                if dns::is_plain_domain(&add.text) {
                    ui.checkbox(&mut add.subdomains, language.text("Include all subdomains"));
                }
                if let Some(error) = self.rules_error.clone() {
                    ui.label(
                        RichText::new(language.message(&error))
                            .small()
                            .color(crate::ui::palette(ui).error),
                    );
                }
                ui.add_space(8.0);
                // The read-only 90DNS list: why some names answer Banned.
                let summary = format!(
                    "{} · {banned_count} {}",
                    language.text("90DNS block list"),
                    language.text("domains"),
                );
                let summary = match &ban_updated {
                    Some(date) => format!("{summary} · {} {date}", language.text("updated on")),
                    None => summary,
                };
                let ban_open = self.ban_open;
                let (_, toggled) = crate::ui::disclosure(ui, ban_open, &summary);
                if toggled {
                    self.ban_open = !self.ban_open;
                }
                if ban_open {
                    ui.horizontal(|ui| {
                        let search = egui::TextEdit::singleline(&mut self.ban_search)
                            .hint_text(language.text("Search"))
                            .desired_width(200.0);
                        ui.add(search);
                    });
                    let needle = self.ban_search.to_lowercase();
                    let banned: Vec<String> = self
                        .banned
                        .read()
                        .unwrap_or_else(|p| p.into_inner())
                        .iter()
                        .map(|rule| rule.pattern.clone())
                        .filter(|pattern| needle.is_empty() || pattern.contains(&needle))
                        .take(200)
                        .collect();
                    egui::ScrollArea::vertical()
                        .id_salt("ban_list")
                        .max_height(150.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(language.text("(read-only)"))
                                    .small()
                                    .color(crate::ui::palette(ui).muted),
                            );
                            for pattern in banned {
                                ui.label(RichText::new(pattern).monospace());
                            }
                        });
                }
                ui.add_space(8.0);
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    close_clicked |= ui.button(language.text("Close")).clicked();
                });
            });
        });
        if let Some(index) = remove {
            // Scoped: the write guard must be released before persist()
            // re-reads the list.
            let mut rules = self.dns_rules.write().unwrap_or_else(|p| p.into_inner());
            let rule = rules.get(index).cloned();
            if let Some(rule) = rule {
                rules.remove(index);
                drop(rules);
                let _ = self.persist();
                // Removals are immediate; the toast's action puts the
                // rule back where it was.
                self.undo = Some(Undo::Rule { index, rule });
                self.toast = Some(crate::ui::Toast::with_action(
                    self.language.text("Rule removed."),
                    Some(self.language.text("Undo")),
                ));
            }
        }
        if add_clicked {
            // Taken out so add_rule can borrow the app; a refusal
            // keeps the typed pattern for the user to fix, under the
            // field itself.
            let add = std::mem::take(&mut self.rules_add);
            match self.add_rule(&add.text, add.subdomains) {
                Ok(()) => {
                    self.rules_error = None;
                    self.toast = Some(crate::ui::Toast::new(
                        self.language.text("Rule added.").to_owned(),
                    ));
                }
                Err(e) => {
                    self.rules_error = Some(e);
                    self.rules_add = add;
                }
            }
        } else if close_clicked || modal.should_close() {
            self.rules_open = false;
            self.rules_error = None;
        }
    }
    /// The per-row Scripts menu, listing one entry per visible command of
    /// every visible script, each labelled by `script_label`: a flat
    /// script's implicit command shows the plain name alone, a
    /// `commands:` script shows "Script - Command" per command. Each
    /// entry offers a plain Run and an "Update and run" (refresh the
    /// project first). Disabled while a run is active. Returns the
    /// chosen run.
    fn scripts_menu(&self, ui: &mut egui::Ui, ip: Ipv4Addr) -> Option<RowAction> {
        let language = self.language;
        let mut action = None;
        ui.add_enabled_ui(!self.runner.active(), |ui| {
            ui.menu_button(language.text("Scripts"), |ui| {
                let mut any = false;
                for script in runner::config::visible(&self.scripts) {
                    for command in &script.commands {
                        any = true;
                        let label = runner::config::script_label(script, command);
                        ui.horizontal(|ui| {
                            if ui.button(label).clicked() {
                                action = Some(RowAction::Run(
                                    script.clone(),
                                    command.name.clone(),
                                    ip,
                                    false,
                                ));
                                ui.close();
                            }
                            let update = language.text("Update and run");
                            if ui.button(update).clicked() {
                                action = Some(RowAction::Run(
                                    script.clone(),
                                    command.name.clone(),
                                    ip,
                                    true,
                                ));
                                ui.close();
                            }
                        });
                    }
                }
                if !any {
                    ui.label(language.text("No scripts"));
                }
            });
        });
        action
    }
    /// Begin a run: launch at once if the source is already trusted, otherwise
    /// ask for confirmation first. `command` names the command to run.
    fn request_run(&mut self, script: Script, command: Option<String>, ip: Ipv4Addr, update: bool) {
        let url = source_url(&script.source).to_owned();
        if self.confirmed_sources.contains(&url) {
            self.start_run(script, command, ip, update);
        } else {
            self.pending_run = Some((script, command, ip, update));
        }
    }
    /// Hand the run to the runner; a refusal means a run is already active.
    fn start_run(&mut self, script: Script, command: Option<String>, ip: Ipv4Addr, update: bool) {
        self.console_hidden = false;
        // Without a data directory there is nowhere to cache runtimes and
        // projects; refuse rather than scatter them into the current directory.
        let Some(data_dir) = self.data_dir.clone() else {
            self.error = Some("Répertoire de données introuvable.".into());
            return;
        };
        if self
            .runner
            .launch(script, command, ip, data_dir, update, self.force_standalone)
            .is_err()
        {
            self.error = Some("Un script est déjà en cours.".into());
        }
    }
    /// Confirmation shown before the first run of a given source: it will
    /// download and run third-party code with the user's privileges.
    fn run_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let Some((script, command, ip, update)) = &self.pending_run else {
            return;
        };
        let (script, command, ip, update) = (script.clone(), command.clone(), *ip, *update);
        let url = source_url(&script.source).to_owned();
        // The chosen command's label, composed the same way as in the
        // Scripts menu; the implicit command of a flat script has none,
        // so it resolves to the script's name.
        let label = script
            .commands
            .iter()
            .find(|c| c.name == command)
            .map(|c| runner::config::script_label(&script, c));
        let (mut run, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("run_confirm")).show(ctx, |ui| {
            ui.set_max_width(460.0);
crate::ui::directed(ui, language.rtl(), |ui| {
            ui.heading(RichText::new(language.text("Run third-party code?")).strong());
            ui.add_space(4.0);
            if let Some(label) = &label {
                ui.label(RichText::new(label).strong());
            }
            ui.label(language.text(
                "This script will download and run third-party code on this computer, with your privileges. Source:",
            ));
            ui.monospace(&url);
            ui.add_space(8.0);
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                let colors = crate::ui::palette(ui);
                run |= crate::ui::accent_button(ui, language.text("Run"), colors.success)
                    .clicked();
                cancel |= ui.button(language.text("Cancel")).clicked();
            });
        });
});
        if run {
            self.pending_run = None;
            if !self.confirmed_sources.contains(&url) {
                self.confirmed_sources.push(url);
                self.error = self.persist().err();
            }
            self.start_run(script, command, ip, update);
        } else if cancel || modal.should_close() {
            self.pending_run = None;
        }
    }
    /// Prompt for the gate or render the instruction page holding the current
    /// run. Gate text is shown verbatim; only the actions are translated.
    fn gate_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let Status::Waiting {
            message,
            token,
            page,
        } = self.runner.status()
        else {
            return;
        };
        let (mut confirm, mut stop) = (false, false);
        egui::Modal::new(egui::Id::unique("gate_wait")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            crate::ui::directed(ui, language.rtl(), |ui| {
                match page {
                    None => {
                        ui.label(&message);
                    }
                    Some(raw) => {
                        fn show_spans(
                            ui: &mut egui::Ui,
                            spans: Vec<runner::markdown::Span>,
                            size: Option<f32>,
                            strong: bool,
                            bullet: bool,
                        ) {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                if bullet {
                                    ui.label("- ");
                                }
                                let styled = |text: &str| {
                                    let mut text = RichText::new(text);
                                    if let Some(size) = size {
                                        text = text.size(size);
                                    }
                                    if strong {
                                        text = text.strong();
                                    }
                                    text
                                };
                                for span in spans {
                                    match span {
                                        runner::markdown::Span::Text(text) => {
                                            ui.label(styled(&text));
                                        }
                                        runner::markdown::Span::Bold(text) => {
                                            ui.label(styled(&text).strong());
                                        }
                                        runner::markdown::Span::Code(text) => {
                                            ui.label(styled(&text).monospace());
                                        }
                                        runner::markdown::Span::Link { text, url } => {
                                            let link = ui.add(egui::Link::new(text));
                                            if link.clicked() {
                                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                                            }
                                        }
                                    }
                                }
                            });
                        }

                        egui::ScrollArea::vertical()
                            .max_height(400.0)
                            .show(ui, |ui| {
                                for block in runner::markdown::parse(&raw).blocks {
                                    match block {
                                        runner::markdown::Block::Heading { level, spans } => {
                                            let size = match level {
                                                1 => 24.0,
                                                2 => 20.0,
                                                _ => 18.0,
                                            };
                                            show_spans(ui, spans, Some(size), true, false);
                                        }
                                        runner::markdown::Block::Para { spans } => {
                                            show_spans(ui, spans, None, false, false);
                                        }
                                        runner::markdown::Block::Bullet { spans } => {
                                            show_spans(ui, spans, None, false, true);
                                        }
                                        runner::markdown::Block::Code { text } => {
                                            ui.monospace(text);
                                        }
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                    }
                }
                ui.add_space(8.0);
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    let colors = crate::ui::palette(ui);
                    confirm |=
                        crate::ui::accent_button(ui, language.text("Continue"), colors.success)
                            .clicked();
                    stop |= ui.button(language.text("Stop")).clicked();
                });
            });
        });
        if confirm {
            self.runner.confirm(token);
        } else if stop {
            self.runner.stop();
        }
    }
    /// Console panel under the device table: the running script, its live
    /// output, a Stop button and a Close that puts the panel away.
    fn console_panel(&mut self, ui: &mut egui::Ui) {
        let language = self.language;
        let status = self.runner.status();
        let active = self.runner.active();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.heading(RichText::new(language.text("Console")).strong());
            let detail = match &status {
                Status::Running { script, ip } => format!("{script} ({ip})"),
                Status::Waiting { message, .. } => message.clone(),
                Status::Done { code } => {
                    format!("{} {code}", language.text("Finished, exit"))
                }
                Status::Stopped => language.text("Run stopped").to_string(),
                Status::Failed { message } => language.message(message),
                Status::Idle => String::new(),
            };
            if !detail.is_empty() {
                ui.label(detail);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(active, egui::Button::new(language.text("Stop")))
                    .clicked()
                {
                    self.runner.stop();
                }
                // Close the console: the output is gone and the panel
                // disappears until the next run.
                if ui.button(language.text("Close")).clicked() {
                    self.runner.clear_console();
                    self.console_hidden = true;
                }
            });
        });
        // Fill the panel's remaining height so dragging its edge actually
        // grows the visible output; it still sticks to the bottom.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in self.runner.console_lines() {
                    let text = RichText::new(&line.text).monospace();
                    match line.stream {
                        Stream::Err => ui.label(text.color(crate::ui::palette(ui).error)),
                        Stream::Status => ui.label(text.color(crate::ui::palette(ui).muted)),
                        Stream::Out => ui.label(text),
                    };
                }
            });
    }
    fn devices_ui(&mut self, ui: &mut egui::Ui) {
        let language = self.language;
        let rows = self.history.devices();
        let rules = self
            .dns_rules
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .len();
        let count = rows
            .iter()
            .filter(|row| device_ip(row.source).is_some())
            .count();
        let title = format!("{} · {count}", language.text("Devices"));
        // The header buttons only raise flags: applying them after the
        // card keeps the two closures from borrowing the app at once.
        let (mut open_rules, mut open_add, mut reset) = (false, false, false);
        let mut open_hidden = false;
        let mut open_assistant = false;
        crate::ui::card_with_actions(
            ui,
            &title,
            |ui| {
                let more = crate::ui::icon_button(ui, crate::ui::Icon::Dots)
                    .on_hover_text(language.text("More actions"));
                egui::Popup::menu(&more).show(|ui| {
                    if ui.button(language.text("Reset counters")).clicked() {
                        reset = true;
                        ui.close();
                    }
                    if ui.button(language.text("Hidden domains…")).clicked() {
                        open_hidden = true;
                        ui.close();
                    }
                });
                // The rule count only shows once there is one.
                let rules_label = if rules > 0 {
                    format!("{} · {rules}", language.text("DNS rules"))
                } else {
                    language.text("DNS rules").to_owned()
                };
                if ui.button(rules_label).clicked() {
                    open_rules = true;
                }
                if ui.button(language.text("+ Add")).clicked() {
                    open_add = true;
                }
            },
            |ui| {
                // The card fills the remaining height of the window,
                // so an empty table leaves no dead third below it.
                ui.set_min_height(ui.available_height().max(170.0));
                if rows.is_empty() {
                    open_assistant = self.empty_devices_ui(ui);
                    return;
                }
                let mut action = None;
                let devices: Vec<&Row> = rows.iter().collect();
                // The table fills everything above the footer note, and
                // scrolls inside that space.
                let table_height = (ui.available_height() - 30.0).max(80.0);
                ui.allocate_ui(egui::vec2(ui.available_width(), table_height), |ui| {
                    let table = egui_extras::TableBuilder::new(ui)
                        .striped(true)
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                        .column(egui_extras::Column::remainder().at_least(150.0))
                        .column(egui_extras::Column::initial(70.0).at_least(45.0))
                        .column(egui_extras::Column::exact(64.0))
                        .column(egui_extras::Column::exact(64.0))
                        .column(egui_extras::Column::exact(64.0))
                        .column(egui_extras::Column::exact(64.0))
                        .column(egui_extras::Column::exact(190.0))
                        .resizable(false)
                        .auto_shrink(false);
                    let counter_titles = [
                        language.text("Refused"),
                        language.text("Success"),
                        "HTTP",
                        language.text("Others"),
                    ];
                    table
                        .header(24.0, |mut header| {
                            header.col(|ui| {
                                ui.label(
                                    RichText::new(language.text("Device")).heading().size(14.0),
                                );
                            });
                            header.col(|ui| {
                                ui.label(
                                    RichText::new(language.text("Origin")).heading().size(14.0),
                                );
                            });
                            for title in counter_titles {
                                header.col(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(RichText::new(title).heading().size(14.0));
                                        },
                                    );
                                });
                            }
                            header.col(|_| {});
                        })
                        .body(|mut body| {
                            for row in devices {
                                let counters = row.counters;
                                let source = row.source;
                                // Tall enough for a name above its address.
                                body.row(40.0, |mut table_row| {
                                    table_row.col(|ui| {
                                        self.device_cell(ui, source, &mut action);
                                    });
                                    table_row.col(|ui| {
                                        let text = match source {
                                            Source::Device(_) if row.added => {
                                                language.text("Added")
                                            }
                                            Source::Device(_) => language.text("Detected"),
                                            Source::Overflow | Source::Server => "",
                                        };
                                        // A quiet badge rather than bare gray
                                        // text; nothing for the special rows.
                                        if text.is_empty() {
                                            return;
                                        }
                                        let mut frame = egui::Frame::NONE;
                                        frame.fill = ui.visuals().faint_bg_color;
                                        frame.inner_margin = egui::Margin::symmetric(6, 1);
                                        frame.corner_radius = egui::CornerRadius::same(4);
                                        frame.show(ui, |ui| {
                                            ui.label(
                                                RichText::new(text)
                                                    .small()
                                                    .color(crate::ui::palette(ui).muted),
                                            );
                                        });
                                    });
                                    table_row.col(|ui| {
                                        crate::ui::counter(ui, counters.dns_refused, true);
                                    });
                                    table_row.col(|ui| {
                                        crate::ui::counter(ui, counters.dns_success, false);
                                    });
                                    table_row.col(|ui| {
                                        crate::ui::counter(ui, counters.http, false);
                                    });
                                    table_row.col(|ui| {
                                        crate::ui::counter(ui, counters.other, false);
                                    });
                                    table_row.col(|ui| {
                                        self.row_actions(ui, source, &mut action);
                                    });
                                });
                            }
                        });
                });
                if let Some(picked) = action {
                    self.apply_row_action(picked, ui.ctx());
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        language.text("Counters and history are kept in memory for this session."),
                    )
                    .small()
                    .color(crate::ui::palette(ui).muted),
                );
            },
        );
        if open_rules {
            self.rules_open = !self.rules_open;
            // Every opening starts from an empty add area.
            if self.rules_open {
                self.rules_add = AllowState::default();
            }
        }
        if open_add {
            self.add_open = true;
            self.add_error = None;
        }
        if reset {
            self.confirm_clear = true;
        }
        if open_hidden {
            self.open_hidden_dialog(None);
        }
        if open_assistant {
            self.open_tuto();
        }
    }
    /// The add-device dialog, with labelled fields: the permanent
    /// two-field row of the main window is gone, adding is a secondary
    /// action. The refusal shows under the address field.
    fn add_device_dialog(&mut self, ctx: &egui::Context) {
        if !self.add_open {
            return;
        }
        let language = self.language;
        let (mut add, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("add_device")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(language.text("Add a device")).strong());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("IPv4 address"), 130.0);
                    crate::ui::column(ui, |ui| {
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut self.new_device)
                                .desired_width(200.0)
                                .hint_text("192.168.1.60"),
                        );
                        // Ready to type as soon as the dialog opens.
                        if ui.memory(|memory| memory.focused().is_none()) {
                            field.request_focus();
                        }
                        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            add = true;
                        }
                        if let Some(error) = self.add_error.clone() {
                            ui.label(
                                RichText::new(language.message(&error))
                                    .small()
                                    .color(crate::ui::palette(ui).error),
                            );
                        }
                    });
                });
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("Name (optional)"), 130.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_name)
                            .desired_width(200.0)
                            .char_limit(MAX_NAME),
                    );
                });
                // The Enter path above covers the address field.

                ui.add_space(8.0);
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    let colors = crate::ui::palette(ui);
                    add |= crate::ui::accent_button(ui, language.text("Add"), colors.success)
                        .clicked();
                    cancel |= ui.button(language.text("Cancel")).clicked();
                });
            });
        });
        if add {
            match self.add_device() {
                Ok(()) => {
                    self.add_open = false;
                    self.add_error = None;
                    self.toast = Some(crate::ui::Toast::new(
                        self.language.text("Device added.").to_owned(),
                    ));
                }
                Err(e) => self.add_error = Some(e),
            }
        } else if cancel || modal.should_close() {
            self.add_open = false;
            self.add_error = None;
        }
    }
    /// The reset confirmation: clearing the session's counters and
    /// history is immediate and irreversible, so it asks first.
    fn clear_confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear {
            return;
        }
        let language = self.language;
        let (mut reset, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("confirm_clear")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(language.text("Reset the counters?")).strong());
                ui.add_space(6.0);
                ui.label(language.text("This session's counters and history will be erased."));
                ui.add_space(8.0);
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    let colors = crate::ui::palette(ui);
                    reset |= crate::ui::accent_button(ui, language.text("Reset"), colors.error)
                        .clicked();
                    cancel |= ui.button(language.text("Cancel")).clicked();
                });
            });
        });
        if reset {
            // The snapshot is small (the last 5,000 lines at most) and
            // lives only until the toast expires.
            let entries = self.history.snapshot();
            let counters = self.history.counters();
            self.history.clear();
            self.confirm_clear = false;
            self.undo = Some(Undo::Counters { entries, counters });
            self.toast = Some(crate::ui::Toast::with_action(
                self.language.text("Counters reset."),
                Some(self.language.text("Undo")),
            ));
        } else if cancel || modal.should_close() {
            self.confirm_clear = false;
        }
    }
    /// What a device row shows: the name above, the address below in
    /// small monospace, quieter for the special rows. Hovering tells
    /// the MAC, the right click opens the row menu.
    fn device_cell(&self, ui: &mut egui::Ui, source: Source, action: &mut Option<RowAction>) {
        let language = self.language;
        let colors = crate::ui::palette(ui);
        let special = matches!(source, Source::Overflow | Source::Server);
        let address = source_label(language, source);
        let name = self.name_of(source);
        // A lone line is centred by the row itself; the two-line form
        // stacks tightly so it fits the row without spilling over.
        let mut cell = match name {
            Some(name) if !special => {
                crate::ui::column(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(3.0);
                    ui.label(RichText::new(name).strong());
                    ui.label(
                        RichText::new(&address)
                            .small()
                            .monospace()
                            .color(colors.muted),
                    );
                })
                .response
            }
            _ if special => ui.label(RichText::new(&address).weak().italics()),
            _ => ui.label(RichText::new(&address).monospace()),
        };
        if let Some(ip) = device_ip(source) {
            let neighbors = self.neighbors.clone();
            let language = self.language;
            cell = cell.on_hover_ui(move |ui| {
                ui.label(match neighbors.mac(ip) {
                    Some(mac) => format!("{} {mac}", language.text("MAC:")),
                    None => language.text("Unknown MAC address").into(),
                });
            });
        }
        // A double click opens the traffic, like the row's own button.
        let click = ui.interact(
            cell.rect,
            cell.id.with("double_click"),
            egui::Sense::click(),
        );
        if click.double_clicked() {
            *action = Some(RowAction::Traffic(source));
        }
        // The container variant works on a plain cell, which senses
        // no clicks of its own beyond the double click above.
        cell.container_context_menu(|ui| self.row_menu(ui, source, action));
    }
    /// The actions of one row: a visible Traffic button, the Scripts
    /// menu only when scripts exist, and the ... menu, its tooltip
    /// translated like everything else.
    fn row_actions(&self, ui: &mut egui::Ui, source: Source, action: &mut Option<RowAction>) {
        let language = self.language;
        ui.horizontal(|ui| {
            if ui.button(language.text("Traffic")).clicked() {
                *action = Some(RowAction::Traffic(source));
            }
            if let Some(ip) = device_ip(source)
                && runner::config::visible(&self.scripts).next().is_some()
                && let Some(run) = self.scripts_menu(ui, ip)
            {
                *action = Some(run);
            }
            // The special rows have nothing to name, copy or remove:
            // no menu button that would open empty.
            if device_ip(source).is_some() {
                let dots = crate::ui::icon_button(ui, crate::ui::Icon::Dots)
                    .on_hover_text(language.text("Actions"));
                egui::Popup::menu(&dots).show(|ui| self.row_menu(ui, source, action));
            }
        });
    }
    /// The per-row menu, behind both the ... button and the right
    /// click: naming, copying, removal. Traffic has its own button.
    fn row_menu(&self, ui: &mut egui::Ui, source: Source, action: &mut Option<RowAction>) {
        let language = self.language;
        let Some(ip) = device_ip(source) else {
            return;
        };
        if ui.button(language.text("Rename")).clicked() {
            *action = Some(RowAction::Name(ip));
            ui.close();
        }
        if ui.button(language.text("Copy IP")).clicked() {
            *action = Some(RowAction::CopyIp(ip));
            ui.close();
        }
        if let Some(mac) = self.neighbors.mac(ip)
            && ui.button(language.text("Copy MAC")).clicked()
        {
            *action = Some(RowAction::CopyMac(mac));
            ui.close();
        }
        if self.devices.get(&ip).is_some_and(|device| device.added)
            && ui.button(language.text("Remove")).clicked()
        {
            *action = Some(RowAction::Remove(ip));
            ui.close();
        }
    }
    /// The empty table guides the first launch: a centered block of
    /// left-aligned steps, alive to the service state, with the setup
    /// assistant one click away. Returns whether it was asked for.
    fn empty_devices_ui(&self, ui: &mut egui::Ui) -> bool {
        let language = self.language;
        let colors = crate::ui::palette(ui);
        let active = self.active();
        let indent = ((ui.available_width() - 460.0) / 2.0).max(0.0);
        let mut assistant = false;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            crate::ui::column(ui, |ui| {
                ui.set_max_width(460.0);
                ui.add_space(8.0);
                ui.label(language.text("No device yet."));
                ui.add_space(6.0);
                // Step one follows the service state: a painted check
                // once the services run.
                if active {
                    crate::ui::icon_label(
                        ui,
                        crate::ui::Icon::Check,
                        language.text("DNS + HTTP running.").to_owned(),
                        colors.success,
                    );
                } else {
                    ui.label(
                        RichText::new(language.text("1. Start DNS + HTTP.")).color(colors.muted),
                    );
                }
                ui.horizontal(|ui| {
                    let step =
                        RichText::new(language.text("2. On the console, set the primary DNS to"))
                            .color(colors.muted);
                    let address = RichText::new(self.answer.trim().to_owned())
                        .monospace()
                        .color(colors.muted);
                    // The row runs in the language's direction, so the
                    // address always follows the step; right to left,
                    // the step closes on a colon and takes no period.
                    ui.label(step);
                    ui.label(address);
                    if !language.rtl() {
                        ui.label(RichText::new(".").color(colors.muted));
                    }
                });
                ui.label(
                    RichText::new(
                        language.text("3. Run the connection test: the console will show up here."),
                    )
                    .color(colors.muted),
                );
                ui.add_space(8.0);
                assistant = ui.button(tuto::open_label(language)).clicked();
            });
        });
        assistant
    }
    /// Run the toast's action: put back what the last step removed.
    fn apply_undo(&mut self) {
        match self.undo.take() {
            Some(Undo::Rule { index, rule }) => {
                // Scoped: the write guard must be released before
                // persist() re-reads the list.
                {
                    let mut rules = self.dns_rules.write().unwrap_or_else(|p| p.into_inner());
                    if !rules.contains(&rule) {
                        let at = index.min(rules.len());
                        rules.insert(at, rule);
                    }
                }
                let _ = self.persist();
            }
            Some(Undo::Counters { entries, counters }) => {
                self.history.restore(entries, counters);
            }
            None => {}
        }
    }
    /// A row action, once the pass that collected it is over.
    fn apply_row_action(&mut self, action: RowAction, ctx: &egui::Context) {
        match action {
            RowAction::Traffic(source) => self.open_traffic(ctx, source),
            RowAction::Name(ip) => {
                let name = self.devices.get(&ip).and_then(|device| device.name.clone());
                self.naming = Some((ip, name.unwrap_or_default()));
            }
            RowAction::Remove(ip) => self.remove_device(ip),
            RowAction::Run(script, command, ip, update) => {
                self.request_run(script, command, ip, update)
            }
            RowAction::CopyIp(ip) => {
                ctx.copy_text(ip.to_string());
                self.toast = Some(crate::ui::Toast::new(
                    self.language.text("IP address copied.").to_owned(),
                ));
            }
            RowAction::CopyMac(mac) => {
                ctx.copy_text(mac);
                self.toast = Some(crate::ui::Toast::new(
                    self.language.text("MAC address copied.").to_owned(),
                ));
            }
        }
    }
    fn traffic_windows(&mut self, ctx: &egui::Context) {
        let language = self.language;
        let mut traffic = std::mem::take(&mut self.traffic);
        let hidden = self.hidden.clone();
        let mut asks = Vec::new();
        traffic.retain(|&source, view| {
            let label = source_label(language, source);
            let name = device_ip(source)
                .and_then(|ip| self.devices.get(&ip))
                .and_then(|device| device.name.as_deref());
            let title = format!(
                "{} {}",
                language.text("Traffic of"),
                name.map_or(label.clone(), |name| format!("{name} ({label})"))
            );
            let entries = self.history.entries_of(source);
            let builder = egui::ViewportBuilder::default()
                .with_title(&title)
                .with_decorations(false)
                .with_inner_size([820.0, 420.0])
                .with_min_inner_size([480.0, 240.0]);
            let mut ask = TrafficAsk::default();
            let close =
                ctx.show_viewport_immediate(traffic_viewport(source), builder, |ui, class| {
                    let close = traffic_ui(
                        ui, class, language, &title, &entries, &hidden, view, &mut ask,
                    );
                    let native = class == egui::ViewportClass::Immediate;
                    if let Some(text) = ask.allow.take() {
                        self.allowing = Some(AllowState {
                            text,
                            subdomains: false,
                        });
                        self.allowing_source = native.then_some(source);
                        self.allow_error = None;
                    }
                    if self.allowing_source == Some(source) {
                        if close {
                            self.allowing = None;
                            self.allowing_source = None;
                            self.allow_error = None;
                        } else {
                            self.allow_dialog(ui.ctx());
                        }
                    }
                    if ask.manage {
                        self.open_hidden_dialog(native.then_some(source));
                    }
                    if self.hidden_source == Some(source) {
                        if close {
                            self.hidden_open = false;
                            self.hidden_source = None;
                        } else {
                            self.hidden_dialog(ui.ctx());
                        }
                    }
                    close
                });
            asks.push((ask.hide, ask.unhide));
            !close
        });
        self.traffic = traffic;
        if self.allowing_source.is_none() {
            self.allow_dialog(ctx);
        }
        for (hide, unhide) in asks {
            if let Some(domain) = hide {
                let _ = self.hide_domain(&domain, false);
            }
            if let Some(domain) = unhide {
                let edited = self
                    .hidden_editing
                    .map(|index| self.hidden.rules[index].clone());
                self.hidden
                    .rules
                    .retain(|rule| rule.subdomains || !rule.pattern.eq_ignore_ascii_case(&domain));
                if let Some(edited) = edited {
                    self.hidden_editing = self.hidden.rules.iter().position(|rule| *rule == edited);
                    if self.hidden_editing.is_none() {
                        self.hidden_add = AllowState::default();
                        self.hidden_error = None;
                    }
                }
                let _ = self.persist();
            }
        }
    }
    fn open_hidden_dialog(&mut self, source: Option<Source>) {
        self.hidden_open = true;
        self.hidden_source = source;
        self.hidden_add = AllowState::default();
        self.hidden_editing = None;
        self.hidden_error = None;
    }
    /// Hide a domain (or a pattern) from the traffic windows. The
    /// same patterns as the DNS rules, checked the same way.
    fn hide_domain(&mut self, pattern: &str, subdomains: bool) -> Result<(), String> {
        let pattern = pattern.trim().to_owned();
        let rule = DnsRule {
            subdomains: subdomains && !pattern.contains('*'),
            pattern,
        };
        dns::validate_rule(&rule.pattern).map_err(|_| "Domaine invalide.")?;
        if self.hidden.rules.contains(&rule) {
            return Err("Ce domaine est déjà masqué.".into());
        }
        self.hidden.rules.push(rule);
        // The list is a display preference: it applies at once even
        // if the settings file cannot be written.
        let _ = self.persist();
        Ok(())
    }
    /// The hidden-domains editor: what the traffic windows leave out,
    /// with the 90DNS switch, and rows to edit, remove or add.
    fn hidden_dialog(&mut self, ctx: &egui::Context) {
        if !self.hidden_open {
            return;
        }
        let language = self.language;
        let rules = self.hidden.rules.clone();
        let (mut save, mut close, mut stop_editing) = (false, false, false);
        let (mut remove, mut edit) = (None, None);
        let mut banned = self.hidden.banned;
        let editing = self.hidden_editing;
        let add = &mut self.hidden_add;
        let modal = egui::Modal::new(egui::Id::unique("hidden_domains")).show(ctx, |ui| {
            ui.set_max_width(480.0);
crate::ui::directed(ui, language.rtl(), |ui| {
            ui.heading(RichText::new(language.text("Hidden domains")).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new(language.text(
                    "Their lines no longer show in the traffic windows. DNS answers and counters do not change.",
                ))
                .small()
                .color(crate::ui::palette(ui).muted),
            );
            ui.add_space(4.0);
            ui.checkbox(
                &mut banned,
                language.text(
                    "Hide the domains of the 90DNS block list",
                ),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "{} ({})",
                    language.text("Domains hidden by hand"),
                    rules.len()
                ))
                .strong(),
            );
            if rules.is_empty() {
                ui.label(
                    RichText::new(language.text(
                        "None yet: the eye of a traffic line adds one.",
                    ))
                    .color(crate::ui::palette(ui).muted),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("hidden_list")
                .max_height(180.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (index, rule) in rules.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&rule.pattern).monospace());
                            if rule.subdomains {
                                ui.label(
                                    RichText::new(language.text(
                                        "• subdomains included",
                                    ))
                                    .small()
                                    .color(crate::ui::palette(ui).muted),
                                );
                            }
                            ui.with_layout(
                                crate::ui::trailing(ui),
                                |ui| {
                                    let cross = crate::ui::icon_button(ui, crate::ui::Icon::Cross)
                                        .on_hover_text(
                                            language.text("Show again"),
                                        );
                                    if cross.clicked() {
                                        remove = Some(index);
                                    }
                                    if ui.button(language.text("Edit")).clicked() {
                                        edit = Some(index);
                                    }
                                },
                            );
                        });
                    }
                });
            ui.add_space(8.0);
            ui.label(
                RichText::new(if editing.is_some() {
                    language.text("Edit the domain")
                } else {
                    language.text("Hide a domain")
                })
                .strong(),
            );
            ui.horizontal(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut add.text)
                        .desired_width(240.0)
                        .hint_text(language.text(
                            "example.com or *.example.com",
                        )),
                );
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                if ui.memory(|memory| memory.focused().is_none()) {
                    field.request_focus();
                }
                if editing.is_some() {
                    save |= ui.button(language.text("Save")).clicked();
                    stop_editing |= ui.button(language.text("Cancel")).clicked();
                } else {
                    save |= ui.button(language.text("Hide")).clicked();
                }
            });
            if dns::is_plain_domain(&add.text) {
                ui.checkbox(
                    &mut add.subdomains,
                    language.text("Include all subdomains"),
                );
            }
            if let Some(error) = self.hidden_error.clone() {
                ui.label(
                    RichText::new(language.message(&error))
                        .small()
                        .color(crate::ui::palette(ui).error),
                );
            }
            ui.add_space(8.0);
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                close |= ui.button(language.text("Close")).clicked();
            });
        });
});
        if banned != self.hidden.banned {
            self.hidden.banned = banned;
            let _ = self.persist();
        }
        if let Some(index) = remove {
            self.hidden.rules.remove(index);
            self.hidden_editing = None;
            self.hidden_add = AllowState::default();
            let _ = self.persist();
        } else if let Some(index) = edit {
            let rule = &self.hidden.rules[index];
            self.hidden_add = AllowState {
                text: rule.pattern.clone(),
                subdomains: rule.subdomains,
            };
            self.hidden_editing = Some(index);
            self.hidden_error = None;
        } else if stop_editing {
            self.hidden_editing = None;
            self.hidden_add = AllowState::default();
            self.hidden_error = None;
        } else if save {
            let add = std::mem::take(&mut self.hidden_add);
            // An edit replaces its row: take it out first so the
            // unchanged pattern is not refused as a duplicate, and put
            // it back if the new text is refused.
            let previous = self
                .hidden_editing
                .map(|index| (index, self.hidden.rules.remove(index)));
            match self.hide_domain(&add.text, add.subdomains) {
                Ok(()) => {
                    if let Some((index, _)) = previous
                        && let Some(rule) = self.hidden.rules.pop()
                    {
                        self.hidden.rules.insert(index, rule);
                        let _ = self.persist();
                    }
                    self.hidden_editing = None;
                    self.hidden_error = None;
                }
                Err(error) => {
                    if let Some((index, rule)) = previous {
                        self.hidden.rules.insert(index, rule);
                    }
                    self.hidden_error = Some(error);
                    self.hidden_add = add;
                }
            }
        } else if close || modal.should_close() {
            self.hidden_open = false;
            self.hidden_source = None;
        }
    }
    /// One-time hint after the first hide with a working tray: the
    /// window goes away but the services keep running.
    fn record_hide_hint(&mut self) {
        if !self.hide_hinted {
            self.hide_hinted = true;
            self.notice = Some(
                self.language
                    .text(
                        "NX2 Station keeps running in the notification area; the services stay up.",
                    )
                    .into(),
            );
            let _ = self.persist();
        }
    }
    /// Whether the window can really disappear and come back: it needs
    /// the notification area, and a display server that can hide a
    /// window (a native Wayland client cannot).
    fn can_hide(&self) -> bool {
        self.tray.as_ref().is_some_and(Tray::can_hide) && !native_wayland()
    }
    /// The close button, Alt+F4 and the system's close request. With
    /// nothing running there is nothing to keep alive: leave. While
    /// the services or a script run, hiding and quitting are both
    /// sensible, so the user decides, once or every time.
    fn request_close(&mut self, ctx: &egui::Context) {
        if !self.active() && !self.runner.active() {
            self.quit(ctx);
            return;
        }
        match self.close_action {
            Some(i18n::CloseAction::Hide) => self.hide(ctx),
            Some(i18n::CloseAction::Quit) => self.quit(ctx),
            None => {
                self.close_asking = true;
                self.close_remember = false;
            }
        }
    }
    /// Put the window away without stopping anything: hidden in the
    /// notification area when that is possible, minimised otherwise.
    fn hide(&mut self, ctx: &egui::Context) {
        if self.can_hide() {
            // Say once, the next time the window comes back, where it
            // went, so nobody believes the services stopped.
            self.record_hide_hint();
            // No egui pass runs while hidden, so child windows could not be
            // kept alive: close them together with the main window.
            self.traffic.clear();
            if self.hidden_source.take().is_some() {
                self.hidden_open = false;
            }
            self.allowing = None;
            self.allowing_source = None;
            self.allow_error = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }
    /// The close question: hide (or minimise) and keep the services,
    /// or quit and stop them. The answer can be remembered; Settings
    /// can change it later.
    fn close_dialog(&mut self, ctx: &egui::Context) {
        if !self.close_asking {
            return;
        }
        let language = self.language;
        let can_hide = self.can_hide();
        let (mut hide, mut quit, mut cancel) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("close_question")).show(ctx, |ui| {
            ui.set_max_width(420.0);
crate::ui::directed(ui, language.rtl(), |ui| {
            ui.heading(
                RichText::new(language.text("Close NX2 Station?")).strong(),
            );
            ui.add_space(6.0);
            ui.label(if can_hide {
                language.text(
                    "The services are running. Hide keeps DNS + HTTP up: the window reopens from the notification area icon. Quit stops them.",
                )
            } else {
                language.text(
                    "The services are running. Minimize keeps DNS + HTTP up, the window stays in the taskbar. Quit stops them.",
                )
            });
            ui.add_space(6.0);
            ui.checkbox(
                &mut self.close_remember,
                language.text("Don't ask again"),
            );
            ui.add_space(8.0);
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                let colors = crate::ui::palette(ui);
                let keep = if can_hide {
                    language.text("Hide")
                } else {
                    language.text("Minimize")
                };
                hide |= crate::ui::accent_button(ui, keep, colors.success).clicked();
                quit |= ui.button(language.text("Quit")).clicked();
                cancel |= ui.button(language.text("Cancel")).clicked();
            });
        });
});
        if hide || quit {
            self.close_asking = false;
            if self.close_remember {
                self.close_action = Some(if hide {
                    i18n::CloseAction::Hide
                } else {
                    i18n::CloseAction::Quit
                });
                let _ = self.persist();
            }
            if hide {
                self.hide(ctx);
            } else {
                self.quit(ctx);
            }
        } else if cancel || modal.should_close() {
            self.close_asking = false;
        }
    }
    /// The language dropdown: each language written in its own tongue,
    /// plus an entry that returns to the desktop's language. The
    /// current choice is what shows, never the other one.
    fn language_choice(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let language = self.language;
        // Following the desktop still names the language actually in
        // use, with a quiet '(system)' so the choice reads clearly.
        let selected = match self.language_override {
            Some(chosen) => chosen.native_name().to_owned(),
            None => format!("{} ({})", language.native_name(), language.text("system")),
        };
        let mut choice = self.language_override;
        let combo = egui::ComboBox::from_id_salt("language")
            .selected_text(selected)
            // Tall enough for every language and the system entry at
            // once: nothing hides below a scroll.
            .height(460.0)
            .show_ui(ui, |ui| {
                for listed in Language::ALL {
                    ui.selectable_value(&mut choice, Some(listed), listed.native_name());
                }
                ui.separator();
                ui.selectable_value(&mut choice, None, language.text("System language"));
            });
        if choice != self.language_override {
            self.set_language_choice(choice);
        }
        combo.response
    }
    /// The Services card: the state and its one main action, the
    /// address to give the console, the advanced network options folded
    /// away, and the values to type on the console.
    fn services_card(&mut self, ui: &mut egui::Ui) {
        let language = self.language;
        let active = self.active();
        let colors = crate::ui::palette(ui);
        // The state line: dot and label on the left, the one main
        // action on the right. A refused start or a dead server turns
        // the dot red until the next successful start or a dismissed
        // message.
        let failed = !active && self.service_failed;
        let (dot, label) = if active {
            (colors.success, language.text("Running"))
        } else if failed {
            (colors.error, language.text("Error"))
        } else {
            (colors.muted, language.text("Stopped"))
        };
        ui.horizontal(|ui| {
            crate::ui::state_dot(ui, dot);
            ui.label(RichText::new(label).size(18.0).strong());
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                if active {
                    // Stopping is not the encouraged action: a normal
                    // button, the same height as the Start one.
                    if ui
                        .add(
                            egui::Button::new(language.text("Stop"))
                                .min_size(egui::vec2(0.0, 32.0)),
                        )
                        .clicked()
                    {
                        self.toggle();
                    }
                } else if crate::ui::primary_button(
                    ui,
                    language.text("Start DNS + HTTP").to_owned(),
                    crate::ui::Icon::Play,
                    colors.success,
                ) {
                    self.toggle();
                }
            });
        });
        // The detail line replaces the read-only port rows: the ports
        // always, the listening address and connection count while
        // running.
        let mut detail = format!("DNS {DNS_PORT} (UDP/TCP) · HTTP {HTTP_PORT}");
        if let Some(server) = &self.server {
            detail.push_str(&format!(
                " · {} {}",
                language.text("listening on"),
                server.dns_addr()
            ));
            detail.push_str(&format!(
                " · {} {}",
                server.active_connections(),
                language.text("connection(s)")
            ));
        }
        ui.label(RichText::new(detail).small().color(colors.muted));
        ui.add_space(4.0);
        // The essential settings, editable only while stopped: an
        // explanation replaces the bare disabled fields.
        ui.add_enabled_ui(!active, |ui| {
            // The label column is exactly as wide as the longest label
            // shown in this card, so the fields align without a gap.
            let label_width = [
                language.text("This PC's IP"),
                language.text("Listen on"),
                language.text("DNS for allowed domains"),
            ]
            .iter()
            .map(|label| crate::ui::text_width(ui, label))
            .fold(f32::EPSILON, f32::max)
                + 16.0;
            ui.horizontal(|ui| {
                fixed_label(ui, language.text("This PC's IP"), label_width);
                crate::ui::column(ui, |ui| {
                    // One dropdown for the detected addresses, each
                    // naming its interface, with a free-text escape;
                    // the field alone when nothing was detected.
                    let answer = self.answer.trim().to_owned();
                    let matched = self
                        .local_ips
                        .iter()
                        .find(|(_, ip)| ip.to_string() == answer);
                    let mut picked = None;
                    let mut custom_clicked = false;
                    if !self.local_ips.is_empty() {
                        let selected = match matched {
                            Some((interface, ip)) => format!("{ip} — {interface}"),
                            None => answer.clone(),
                        };
                        let locals = self.local_ips.clone();
                        egui::ComboBox::from_id_salt("answer")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for (interface, ip) in &locals {
                                    let label = format!("{ip} — {interface}");
                                    let is_current = Some((interface.as_str(), *ip))
                                        == matched.map(|(n, i)| (n.as_str(), *i));
                                    if ui.selectable_label(is_current, label).clicked() {
                                        picked = Some(*ip);
                                    }
                                }
                                ui.separator();
                                if ui
                                    .selectable_label(false, language.text("Other…"))
                                    .clicked()
                                {
                                    custom_clicked = true;
                                }
                            });
                    }
                    // The interface the chosen address belongs to, said
                    // quietly beside the control.
                    if let Some((interface, _)) = matched {
                        let response = crate::ui::icon_label(
                            ui,
                            crate::ui::Icon::Check,
                            format!("{} « {interface} »", language.text("interface")),
                            colors.success,
                        );
                        let _ = response;
                    }
                    if custom_clicked {
                        self.answer_custom = true;
                    }
                    if let Some(ip) = picked {
                        self.answer = ip.to_string();
                        self.answer_custom = false;
                        self.commit_answer();
                    }
                    // The free-text field, for a hand-typed address.
                    if self.answer_custom || self.local_ips.is_empty() {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.answer)
                                .desired_width(180.0)
                                .id_salt("answer_ip"),
                        );
                        if self.focus_answer {
                            response.request_focus();
                        }
                        if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            response.surrender_focus();
                        }
                        if response.changed() {
                            self.answer = self.answer.trim().to_owned();
                            self.focus_answer = false;
                        }
                        if self.commit_now(&response) {
                            self.commit_answer();
                        }
                    }
                    ui.label(
                        RichText::new(language.text("Enter it as the primary DNS on the console"))
                            .small()
                            .color(colors.muted),
                    );
                    // A valid address that belongs to no interface of
                    // this PC is worth a heads-up, with the detected
                    // best one click away.
                    if !self.local_ips.is_empty()
                        && self.answer_error.is_none()
                        && !self.answer.trim().is_empty()
                        && let Ok(ip) = self.answer.trim().parse::<Ipv4Addr>()
                        && !self.local_ips.iter().any(|(_, other)| *other == ip)
                    {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(
                                    language
                                        .text("This address belongs to no interface of this PC."),
                                )
                                .small()
                                .color(colors.warning),
                            );
                            if let Some(best) = crate::locals::best(&self.local_ips) {
                                let use_it = format!("{} {best}", language.text("Use"));
                                if ui.small_button(use_it).clicked() {
                                    self.answer = best.to_string();
                                    self.answer_custom = false;
                                    self.commit_answer();
                                }
                            }
                        });
                    }
                    if let Some(error) = self.answer_error.clone() {
                        ui.label(
                            RichText::new(language.message(&error))
                                .small()
                                .color(colors.error),
                        );
                    }
                });
            });
            if active {
                ui.label(
                    RichText::new(language.text("Stop the services to change these settings."))
                        .small()
                        .color(colors.muted),
                );
            }
            // The rare settings, folded away by default.
            // Folded away by default; a plain disclosure, no animation,
            // so the fields are clickable the very frame it opens.
            // An error or a requested focus opens it by itself, so the
            // message and the field always land on something visible.
            let advanced = self.advanced_open
                || self.listen_error.is_some()
                || self.upstream_error.is_some()
                || self.focus_listen;
            let mut label = language.text("Advanced network options").to_owned();
            if !advanced
                && (self.listen.trim() != "0.0.0.0" || !self.override_edit.trim().is_empty())
            {
                label.push_str(&format!(" · {}", language.text("changed")));
            }
            let (_, toggled) = crate::ui::disclosure(ui, advanced, &label);
            if toggled {
                self.advanced_open = !self.advanced_open;
            }
            if advanced {
                ui.indent("advanced_body", |ui| {
                    ui.horizontal(|ui| {
                        fixed_label(ui, language.text("Listen on"), label_width);
                        crate::ui::column(ui, |ui| {
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut self.listen)
                                    .desired_width(180.0)
                                    .hint_text("0.0.0.0")
                                    .id_salt("listen_addr"),
                            );
                            if self.focus_listen {
                                response.request_focus();
                            }
                            if response.changed() {
                                self.listen = self.listen.trim().to_owned();
                                self.focus_listen = false;
                            }
                            if self.commit_now(&response) {
                                self.commit_listen();
                            }
                            ui.label(
                                RichText::new(language.text("All interfaces (0.0.0.0)"))
                                    .small()
                                    .color(colors.muted),
                            );
                            if let Some(error) = self.listen_error.clone() {
                                ui.label(
                                    RichText::new(language.message(&error))
                                        .small()
                                        .color(colors.error),
                                );
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        fixed_label(ui, language.text("DNS for allowed domains"), label_width);
                        crate::ui::column(ui, |ui| {
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut self.override_edit)
                                    .desired_width(180.0)
                                    .hint_text(language.text("Automatic (the PC's DNS)"))
                                    .id_salt("upstream_override"),
                            );
                            if response.changed() {
                                self.commit_upstream_live();
                            }
                            if self.commit_now(&response) {
                                self.commit_upstream_live();
                                self.upstream_error = if self.upstream_is_valid() {
                                    None
                                } else {
                                    Some("Adresse DNS amont invalide.".into())
                                };
                            }
                            ui.label(
                            RichText::new(language.text(
                                "IP address, ip:port or [address]:port for IPv6; empty = automatic",
                            ))
                            .small()
                            .color(colors.muted),
                        );
                            if let Some(error) = self.upstream_error.clone() {
                                ui.label(
                                    RichText::new(language.message(&error))
                                        .small()
                                        .color(colors.error),
                                );
                            }
                        });
                    });
                });
            }
        });
        // The link between the app and the console procedure: the two
        // values to type, with the address one click away.
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(language.text("On the console:"))
                    .small()
                    .color(colors.muted),
            );
            ui.label(
                RichText::new(format!(
                    "{} {} · {} 0.0.0.0",
                    language.text("Primary DNS"),
                    self.answer.trim(),
                    language.text("secondary")
                ))
                .monospace(),
            );
            if ui.button(language.text("Copy")).clicked() {
                ui.ctx().copy_text(self.answer.trim().to_owned());
                self.toast = Some(crate::ui::Toast::new(
                    self.language.text("Address copied.").to_owned(),
                ));
            }
        });
    }
    /// A field commits when it loses focus, or when Enter releases it:
    /// never on a mere keystroke.
    fn commit_now(&self, response: &egui::Response) -> bool {
        response.lost_focus()
            || (response.has_focus() && response.ctx.input(|i| i.key_pressed(egui::Key::Enter)))
    }
    /// The live upstream setting accepts only a valid or empty value;
    /// anything else stays in the editor buffer for the user to fix.
    fn upstream_is_valid(&self) -> bool {
        let text = self.override_edit.trim();
        text.is_empty() || upstream::parse_override(text).is_some()
    }
    /// Commit whatever the upstream editor holds, if anything valid:
    /// the relay client re-reads the shared string on every query, so
    /// the change applies at once, without a restart.
    fn commit_upstream_live(&mut self) {
        let text = self.override_edit.trim().to_owned();
        self.override_edit = text.clone();
        if self.upstream_is_valid() {
            *self
                .upstream_override
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = text;
            let _ = self.persist();
            if self.upstream_error.is_some() {
                self.upstream_error = None;
            }
        }
    }
    /// The answer address, saved at commit time: on focus loss or
    /// Enter, not per keystroke. A refusal explains itself under the
    /// field and never touches the live config.
    fn commit_answer(&mut self) {
        match self.answer.parse::<Ipv4Addr>() {
            Ok(ip) if !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()) => {
                self.answer_error = None;
                self.commit_config();
            }
            _ => {
                self.answer_error = Some(
                    "L'IP de ce PC doit être une adresse IPv4 unicast accessible depuis la console."
                        .into(),
                );
            }
        }
    }
    /// The listen address, saved at commit time the same way.
    fn commit_listen(&mut self) {
        match self.listen.parse::<Ipv4Addr>() {
            Ok(ip) if !(ip.is_multicast() || ip.is_broadcast()) => {
                self.listen_error = None;
                self.commit_config();
            }
            _ => {
                self.listen_error = Some("Adresse d'écoute IPv4 invalide.".into());
            }
        }
    }
    /// Both fields parsed and the config accepted: save it now, with a
    /// brief confirmation.
    fn commit_config(&mut self) {
        match self.parse_config() {
            Ok(cfg) => {
                self.config = cfg;
                let _ = self.persist();
                self.toast = Some(crate::ui::Toast::new(
                    self.language.text("Settings saved").to_owned(),
                ));
            }
            Err(e) => {
                // A cross-field refusal (answer already checked above):
                // show it under the listen field, the likeliest culprit.
                self.listen_error = Some(e);
            }
        }
    }
    /// Open the setup assistant on the field's address when it is a
    /// valid one. Already open, it stays on its page.
    fn open_tuto(&mut self) {
        if self.tuto.is_some() {
            return;
        }
        self.tuto = Some(tuto::Wizard::new(
            self.local_ips.clone(),
            crate::locals::best(&self.local_ips),
            tuto::valid(&self.answer),
        ));
    }
    /// Close the assistant and apply how it ended. Either way it is
    /// done and will not open by itself again.
    fn apply_tuto(&mut self, outcome: tuto::Outcome) {
        self.tuto = None;
        self.setup_pending = false;
        let tuto::Outcome::Finish { answer, start } = outcome else {
            // Skipped: no address is saved; the field keeps its
            // pre-fill, as without the assistant.
            if let Err(e) = self.persist() {
                self.error = Some(e);
            }
            return;
        };
        let served = self.active().then_some(self.config.answer);
        // Saved like an address confirmed in its field.
        self.answer = answer.to_string();
        self.answer_custom = !self.local_ips.iter().any(|(_, ip)| *ip == answer);
        self.answer_error = None;
        self.config.answer = answer;
        let saved = self.persist();
        if saved.is_ok() {
            self.toast = Some(crate::ui::Toast::new(
                self.language.text("Settings saved").to_owned(),
            ));
        }
        match served {
            // The very start of the Services card, its errors included.
            None if start => self.toggle(),
            // Never announce one address while serving another: the
            // services restart where they run, with the new one.
            Some(served) if served != answer => {
                self.server.take();
                self.error = None;
                self.start(Ok(self.config.clone()));
                self.push_running_state();
            }
            _ => {}
        }
        // A start clears the banner first: a failed save still shows,
        // unless the start has its own failure to tell.
        if let Err(e) = saved
            && self.error.is_none()
        {
            self.error = Some(e);
        }
    }
    /// The settings window opened from the header's gear button:
    /// appearance, scripts and about, all in one place.
    fn settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let language = self.language;
        let mut close = false;
        let mut assistant = false;
        let modal = egui::Modal::new(egui::Id::unique("settings")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            crate::ui::directed(ui, language.rtl(), |ui| {
                ui.heading(RichText::new(language.text("Settings")).strong());
                ui.add_space(8.0);
                ui.label(RichText::new(language.text("Appearance")).strong());
                // One label column, so the three controls line up.
                const LABELS: f32 = 130.0;
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("Language"), LABELS);
                    self.language_choice(ui);
                });
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("Theme"), LABELS);
                    let mut theme = self.theme;
                    for (value, label) in [
                        (
                            crate::ui::theme::ThemeChoice::System,
                            language.text("System"),
                        ),
                        (crate::ui::theme::ThemeChoice::Light, language.text("Light")),
                        (crate::ui::theme::ThemeChoice::Dark, language.text("Dark")),
                    ] {
                        ui.selectable_value(&mut theme, value, label);
                    }
                    if theme != self.theme {
                        self.theme = theme;
                        crate::ui::theme::apply_appearance(ctx, theme, self.zoom);
                        let _ = self.persist();
                    }
                });
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("Text size"), LABELS);
                    let mut zoom = self.zoom;
                    let presets = [
                        (0.9, "90 %"),
                        (1.0, "100 %"),
                        (1.25, "125 %"),
                        (1.5, "150 %"),
                    ];
                    for (value, label) in presets {
                        let selected = (self.zoom - value).abs() <= 0.01;
                        if ui.selectable_label(selected, label).clicked() {
                            zoom = value;
                        }
                    }
                    // A size reached with Ctrl +/- matches no preset: say
                    // what it really is.
                    if presets
                        .iter()
                        .all(|(value, _)| (self.zoom - value).abs() > 0.01)
                    {
                        ui.label(
                            RichText::new(format!("{} %", (self.zoom * 100.0).round()))
                                .color(crate::ui::palette(ui).muted),
                        );
                    }
                    if (zoom - self.zoom).abs() > 0.01 {
                        self.zoom = zoom;
                        // Applied once the frame is over: reading the
                        // context's zoom right away would see the old
                        // value and undo the choice.
                        self.zoom_pending = true;
                        let _ = self.persist();
                    }
                });
                ui.horizontal(|ui| {
                    fixed_label(ui, language.text("On close"), LABELS);
                    let mut action = self.close_action;
                    for (value, label) in [
                        (None, language.text("Ask")),
                        (Some(i18n::CloseAction::Hide), language.text("Hide")),
                        (Some(i18n::CloseAction::Quit), language.text("Quit")),
                    ] {
                        ui.selectable_value(&mut action, value, label);
                    }
                    if action != self.close_action {
                        self.close_action = action;
                        let _ = self.persist();
                    }
                });
                ui.label(
                    RichText::new(
                        language
                            .text("Applies while the services run; when stopped, closing quits."),
                    )
                    .small()
                    .color(crate::ui::palette(ui).muted),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(language.text("Scripts")).strong());
                let label = language
                    .text("Always download dedicated runtimes (ignore installed Node.js / Python)");
                if ui.checkbox(&mut self.force_standalone, label).changed() {
                    let _ = self.persist();
                }
                ui.add_space(6.0);
                ui.label(RichText::new(language.text("About")).strong());
                ui.label(format!(
                    "NX2 Station {} · {}",
                    env!("CARGO_PKG_VERSION"),
                    language.text("MIT license")
                ));
                ui.horizontal_wrapped(|ui| {
                    // A link moves to the next row whole, never cut in two.
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    assistant |= ui.link(tuto::open_label(language)).clicked();
                    if ui.link(language.text("Configuration guide")).clicked() {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab(repository_file(readme_file(
                                language,
                            ))));
                    }
                    // Only offered when the settings file has a home.
                    if let Some(folder) = self.path.as_deref().and_then(Path::parent)
                        && ui.link(language.text("Configuration folder")).clicked()
                        && let Err(error) = open_configuration_folder(folder)
                    {
                        self.error = Some(format!(
                            "{} {error}",
                            language.text("Could not open the configuration folder.")
                        ));
                    }
                    if ui.link(language.text("Third-party notices")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(repository_file(
                            "THIRD_PARTY_NOTICES.md",
                        )));
                    }
                });
                ui.add_space(8.0);
                ui.with_layout(crate::ui::trailing(ui), |ui| {
                    close |= ui.button(language.text("Close")).clicked();
                });
            });
        });
        if close || modal.should_close() {
            self.settings_open = false;
        }
        if assistant {
            self.settings_open = false;
            self.open_tuto();
        }
    }
}
impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(action) = self.actions.try_recv() {
            match action {
                Action::Show => Self::show(ctx),
                Action::Toggle => {
                    self.toggle();
                    if self.error.is_some() {
                        Self::show(ctx);
                    }
                }
                Action::Quit => {
                    self.quit(ctx);
                    break;
                }
            }
        }
        if self.quitting {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_close(ctx);
        }
        if self.server.as_ref().is_some_and(|s| !s.is_running()) {
            self.server.take();
            self.service_failed = true;
            self.error = Some(
                "Les services se sont arrêtés. Consulter la ligne « serveur » avant de redémarrer."
                    .into(),
            );
            self.push_running_state();
            Self::show(ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
    fn ui(&mut self, root: &mut egui::Ui, _: &mut eframe::Frame) {
        if self.quitting {
            return;
        }
        let ctx = root.ctx().clone();
        let language = self.language;
        let window = root.max_rect();
        let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
        let header = egui::Panel::top("header").show(root, |ui| {
            ui.add_space(10.0);
            let buttons = ui
                .horizontal(|ui| {
                    ui.heading(RichText::new("NX2 Station").strong());
                    ui.label(RichText::new(env!("CARGO_PKG_VERSION")).small().weak());
                    // The tagline gives way first when the window is
                    // narrow or the text large: it must never run under
                    // the header's controls.
                    if ui.available_width() >= 600.0 {
                        ui.label(
                            RichText::new(
                                language.text("Local network for Nintendo Switch and Switch 2"),
                            )
                            .small()
                            .weak(),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut rects = Vec::new();
                        // Window buttons grouped at the far right: ✕
                        // hides to the notification area, like Alt+F4.
                        for kind in [
                            crate::ui::WindowButton::Close,
                            crate::ui::WindowButton::Maximize,
                            crate::ui::WindowButton::Minimize,
                        ] {
                            let response = kind.show(ui, maximized);
                            let should_hide = kind.clicked(&response, &ctx, maximized);
                            let rect = response.rect;
                            // What each button does, said out loud: x
                            // hides without stopping the services.
                            let tip = match kind {
                                crate::ui::WindowButton::Close => language.text("Close"),
                                crate::ui::WindowButton::Maximize => {
                                    if maximized {
                                        language.text("Restore")
                                    } else {
                                        language.text("Maximize")
                                    }
                                }
                                crate::ui::WindowButton::Minimize => language.text("Minimize"),
                            };
                            response.on_hover_text(tip);
                            if should_hide {
                                self.request_close(&ctx);
                            }
                            rects.push(rect);
                        }
                        ui.add_space(8.0);
                        let settings = crate::ui::icon_button(ui, crate::ui::Icon::Gear)
                            .on_hover_text(language.text("Settings"));
                        if settings.clicked() {
                            self.settings_open = !self.settings_open;
                        }
                        rects.push(settings.rect);
                        let choice = self.language_choice(ui);
                        rects.push(choice.rect);
                        rects
                    })
                    .inner
                })
                .inner;
            ui.add_space(8.0);
            buttons
        });
        // Cover the entire header, including its margins and empty space,
        // while leaving the header buttons outside the native drag hit
        // areas. A double click on the free space maximizes, like any
        // title bar.
        for (index, rect) in header_drag_regions(header.response.rect, &header.inner)
            .into_iter()
            .enumerate()
        {
            let drag = root.interact(
                rect,
                root.scope_id().with(("window_drag", index)),
                // Click-and-drag: the drag moves the window, the double
                // click maximizes it, like any native title bar.
                egui::Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            if drag.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        }
        // A live run (or a finished one that still has output) gets a console
        // docked at the bottom; the device table keeps the space above it.
        // Closing it puts it away until the next launch.
        // The assistant takes the whole window below the header.
        if self.tuto.is_none()
            && (!matches!(self.runner.status(), Status::Idle)
                || !self.runner.console_lines().is_empty())
            && !self.console_hidden
        {
            // Resizable: the user can drag its top edge to grow or shrink the
            // console. The inner scroll area keeps sticking to the bottom.
            egui::Panel::bottom("console")
                .resizable(true)
                .default_size(210.0)
                .min_size(90.0)
                .show(root, |ui| self.console_panel(ui));
            if self.runner.active() {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
        let outcome = egui::CentralPanel::default().show(root, |ui| {
            // Global alerts sit above the cards: one line each, closable.
            // Errors are red, the one-time hide hint stays quiet.
            if let Some(error) = self.error.clone()
                && crate::ui::banner(
                    ui,
                    crate::ui::Severity::Error,
                    language.message(&error),
                    language.text("Dismiss"),
                )
            {
                self.error = None;
                self.service_failed = false;
            }
            if let Some(notice) = self.notice.clone()
                && crate::ui::banner(
                    ui,
                    crate::ui::Severity::Info,
                    language.message(&notice),
                    language.text("Dismiss"),
                )
            {
                self.notice = None;
            }
            // The assistant shows below the banners, so a failed start
            // stays in sight when it is reopened. It is told what the
            // services serve on every frame, so a start or a stop from
            // the tray shows at once.
            let serving = self.active().then_some(self.config.answer);
            if let Some(wizard) = &mut self.tuto {
                return wizard.ui(ui, language, serving);
            }
            // The cards scroll together when the window is too short
            // for both (small window, large text, open console), so
            // the devices never drop out of reach.
            egui::ScrollArea::vertical()
                .id_salt("main_cards")
                .auto_shrink(false)
                .show(ui, |ui| {
                    crate::ui::directed(ui, language.rtl(), |ui| {
                        crate::ui::card(ui, language.text("Services"), |ui| {
                            self.services_card(ui);
                        });
                        ui.add_space(16.0);
                        self.devices_ui(ui);
                    });
                });
            None
        });
        if let Some(outcome) = outcome.inner {
            self.apply_tuto(outcome);
        }
        paint_window_border(root, window);
        // A brief confirmation floats above the bottom edge, without
        // stealing the focus and without shifting the layout. With an
        // action, it stays clickable until its time is up.
        self.toast = self.toast.take().filter(crate::ui::Toast::shown);
        if let Some(toast) = &self.toast {
            let text = language.message(&toast.text);
            let action = toast.action.clone();
            let mut undo_clicked = false;
            let mut frame = egui::Frame::NONE;
            frame.fill = root.visuals().panel_fill;
            frame.stroke = root.visuals().widgets.noninteractive.bg_stroke;
            frame.inner_margin = egui::Margin::symmetric(14, 8);
            frame.corner_radius = egui::CornerRadius::same(6);
            egui::Area::new(egui::Id::unique("toast"))
                .order(egui::Order::Tooltip)
                .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -12.0))
                .interactable(action.is_some())
                // No fade-in: the toast must appear at once, and stay
                // testable frame by frame.
                .fade_in(false)
                .show(&ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(text.clone());
                            if let Some(action) = &action
                                && ui.small_button(action.clone()).clicked()
                            {
                                undo_clicked = true;
                            }
                        });
                    });
                });
            if undo_clicked {
                self.toast = None;
                self.apply_undo();
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        // The window has no system decorations: thin drag zones along
        // its edges let the user resize it, with the matching cursor.
        crate::ui::resize_handles(root, window);
        // Background bookkeeping from the update thread, before the
        // dialogs render: a finished ban-list update only stores its
        // ETag here.
        self.apply_ban_update();
        // The dialogs of the cards wait while the assistant is open;
        // the header's (Settings, the close question) stay with it, and
        // the traffic windows are windows of their own.
        let cards = self.tuto.is_none();
        if cards {
            self.name_dialog(&ctx);
            self.run_dialog(&ctx);
            self.gate_dialog(&ctx);
        }
        // Shown last so that a Hide or Clear handled above already applies.
        self.traffic_windows(&ctx);
        if cards {
            // The rules dialog is opened from the devices heading row
            // above.
            self.rules_dialog(&ctx);
            // The add-device dialog, from the same heading row.
            self.add_device_dialog(&ctx);
            // The counter-reset confirmation, from the ... menu.
            self.clear_confirm_dialog(&ctx);
        }
        // Settings: opened from the header's gear button.
        self.settings_dialog(&ctx);
        if cards && self.hidden_source.is_none() {
            // The editor opened from the card menu or embedded traffic.
            self.hidden_dialog(&ctx);
        }
        // The close question, from the window's close button.
        self.close_dialog(&ctx);
        // A zoom chosen in Settings is applied after the frame; any
        // other change came from the Ctrl +/- shortcuts, whose result
        // is adopted and persisted, so the chosen size survives a
        // restart either way.
        if self.zoom_pending {
            self.zoom_pending = false;
            ctx.set_zoom_factor(self.zoom);
        } else {
            let zoom = ctx.zoom_factor();
            if (zoom - self.zoom).abs() > 0.01 {
                self.zoom = zoom;
                let _ = self.persist();
            }
        }
    }
}
fn source_label(language: Language, source: Source) -> String {
    match source {
        Source::Device(ip) => ip.to_string(),
        Source::Overflow => language.text("other devices").into(),
        Source::Server => language.message("serveur"),
    }
}
/// The address the answer field starts with: the saved one when it
/// belongs to a live interface, the best detected one otherwise. Pure,
/// so the pre-fill rule is tested without a window.
fn prefill_answer(saved: Ipv4Addr, locals: &[crate::locals::Local]) -> Ipv4Addr {
    if locals.iter().any(|(_, ip)| *ip == saved) {
        saved
    } else if let Some(best) = crate::locals::best(locals) {
        best
    } else {
        saved
    }
}
/// Whether the window lives on a native Wayland surface, where it can
/// neither be hidden nor brought back from a minimised state. Running
/// with NX2_X11=1 makes main() drop the Wayland variables, so this is
/// false there.
fn native_wayland() -> bool {
    cfg!(target_os = "linux")
        && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}
/// The README written in the interface's language.
fn readme_file(language: Language) -> &'static str {
    if language == Language::Fr {
        "README-FR.md"
    } else {
        "README.md"
    }
}
/// The web address of a file of the repository named in Cargo.toml.
fn repository_file(file: &str) -> String {
    format!("{}/src/branch/master/{file}", env!("CARGO_PKG_REPOSITORY"))
}
/// A label padded to a fixed width, so stacked fields align without a
/// Grid: Grids trigger egui sizing passes, which make the tables
/// collapse their fixed columns.
fn fixed_label(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    let response = ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
    let slack = (width - response.rect.width()).max(0.0);
    if slack > 0.0 {
        ui.add_space(slack);
    }
    response
}
/// Strokes the inside edge of a window, over the content painted so far.
fn paint_window_border(ui: &egui::Ui, window: egui::Rect) {
    ui.painter()
        .rect_stroke(window, 0, window_border(ui), egui::StrokeKind::Inside);
}
/// The URL identifying a script source, used both to name it in the run
/// confirmation and as the key remembered in `confirmed_sources`.
/// Pass a filesystem path to the desktop's directory opener.
fn open_configuration_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    #[cfg(target_os = "linux")]
    let opener = "xdg-open";
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(target_os = "windows")]
    let opener = "explorer.exe";

    let mut child = std::process::Command::new(opener).arg(folder).spawn()?;
    // Some directory openers stay alive for as long as their window is open.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn source_url(source: &ScriptSource) -> &str {
    match source {
        ScriptSource::Repo { url, .. } => url,
        ScriptSource::Zip { url } => url,
    }
}
/// Devices that can be saved: the listeners only accept IPv4 peers.
fn device_ip(source: Source) -> Option<Ipv4Addr> {
    match source {
        Source::Device(IpAddr::V4(ip)) => Some(ip),
        _ => None,
    }
}
/// Trimmed name cut to `MAX_NAME` characters; `None` when nothing is left.
fn clean_name(name: &str) -> Option<String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}
/// Rebuilds the saved devices from the settings file, which may have been
/// edited by hand: the first entry wins for a repeated address, names are
/// normalized, and entries that are neither added nor named are dropped.
fn restore_devices(history: &History, saved: Vec<SavedDevice>) -> BTreeMap<Ipv4Addr, SavedDevice> {
    let mut devices = BTreeMap::new();
    for mut device in saved {
        device.name = device.name.as_deref().and_then(clean_name);
        if devices.contains_key(&device.ip) || !(device.added || device.name.is_some()) {
            continue;
        }
        if device.added {
            history.add_device(device.ip.into());
        }
        devices.insert(device.ip, device);
    }
    devices
}
/// Rebuilds the forwarding rules from the settings file, which may have
/// been edited by hand: patterns are trimmed, invalid ones are dropped,
/// a wildcard ignores the subdomains flag whatever the file says, and
/// the first entry wins for a repeated (pattern, subdomains) pair.
fn restore_rules(saved: Vec<SavedRule>) -> Vec<DnsRule> {
    let mut rules = Vec::new();
    for rule in saved {
        let candidate = DnsRule {
            pattern: rule.pattern.trim().to_owned(),
            // A wildcard pattern ignores the subdomains flag, so it is
            // cleared here as in add_rule: the duplicate key below must
            // not count a flagged wildcard and its flag-less twin as
            // two rules that match identically.
            subdomains: rule.subdomains && !rule.pattern.contains('*'),
        };
        if dns::validate_rule(&candidate.pattern).is_err() || rules.contains(&candidate) {
            continue;
        }
        rules.push(candidate);
    }
    rules
}
/// What the override editor shows and what the live setting holds after
/// loading the file, which may have been edited by hand: a valid or
/// empty value, trimmed, goes into both; a non-empty invalid one stays
/// visible in the editor so the user can fix it, while the live
/// setting starts empty so no later save can write the junk back.
fn restore_override(loaded: &str) -> (String, String) {
    let text = loaded.trim().to_owned();
    let live = if text.is_empty() || upstream::parse_override(&text).is_some() {
        text.clone()
    } else {
        String::new()
    };
    (text, live)
}
/// The ban list the app starts with: the file in the config dir when
/// it parses to rules, the embedded fallback when it is missing or
/// holds nothing usable. Pure, like the other restore helpers, so the
/// startup path is tested without a window.
fn restore_banned(file: Option<&Path>) -> Vec<DnsRule> {
    let Some(text) = file.and_then(|file| std::fs::read_to_string(file).ok()) else {
        return banned::fallback();
    };
    let rules = banned::load_ban_file(&text);
    if rules.is_empty() {
        banned::fallback()
    } else {
        rules
    }
}
/// The best-effort startup update of the ban list: a detached thread
/// conditionally GETs the 90DNS conf, writes the file and swaps the
/// live list, then signals the new ETag through the mailbox and the
/// flag. It never writes `settings.json` (single-writer rule), and
/// nothing in it may panic: any failure simply keeps the current list.
fn spawn_ban_update(
    file: PathBuf,
    live: Arc<RwLock<Vec<DnsRule>>>,
    stored: String,
    dirty: Arc<AtomicBool>,
    mailbox: Arc<Mutex<String>>,
) {
    let spawned = std::thread::Builder::new()
        .name("nx2station-banupdate".into())
        .spawn(move || {
            let fetch = runner::fetch::HttpClient::new();
            // The mailbox is written before the flag goes up, so a UI
            // pass that sees the flag reads a settled value.
            if let Some(etag) = banned::update(&fetch, &stored, &file, &live) {
                *mailbox.lock().unwrap_or_else(|p| p.into_inner()) = etag;
                dirty.store(true, Ordering::SeqCst);
            }
        });
    // A spawn failure only skips this session's update.
    let _ = spawned;
}
fn traffic_viewport(source: Source) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("traffic", source))
}
/// Case-insensitive search over what a line shows, in either language.
fn matches(entry: &Entry, language: Language, lowercase_filter: &str) -> bool {
    format!(
        "{} {} {} {} {} {} {} {} {}",
        entry.client,
        entry.protocol,
        entry.target,
        entry.kind,
        entry.result,
        language.message(&entry.kind),
        language.message(&entry.result),
        language.message(&entry.client),
        language.history_target(&entry.target)
    )
    .to_lowercase()
    .contains(lowercase_filter)
}
/// Content of one traffic window. Returns true when it must be closed.
/// `allow` receives the name of a refused DNS row the user chose to
/// allow, for the dialog shown in the same viewport.
// One window's whole context: grouping these would only move the
// list into a struct built at the single call site.
#[allow(clippy::too_many_arguments)]
fn traffic_ui(
    ui: &mut egui::Ui,
    class: egui::ViewportClass,
    language: Language,
    title: &str,
    entries: &[Entry],
    hidden: &Hidden,
    view: &mut TrafficView,
    ask: &mut TrafficAsk,
) -> bool {
    // Without native multi-window support egui embeds the viewport in a
    // regular egui window of the main one, which brings its own frame.
    let embedded = class == egui::ViewportClass::EmbeddedWindow;
    let mut close = !embedded && ui.input(|i| i.viewport().close_requested());
    // The keyboard way out of a traffic window.
    if !embedded && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W)) {
        close = true;
    }
    let mut content = |ui: &mut egui::Ui| {
        let colors = crate::ui::palette(ui);
        let content_width = ui.available_width();
        // The title bar carries the window buttons; here ✕ really
        // closes the viewport.
        let strip = ui.horizontal(|ui| {
            ui.heading(RichText::new(title).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
                let mut rects = Vec::new();
                for kind in [
                    crate::ui::WindowButton::Close,
                    crate::ui::WindowButton::Maximize,
                    crate::ui::WindowButton::Minimize,
                ] {
                    let response = kind.show(ui, maximized);
                    let should_close = kind.clicked(&response, ui.ctx(), maximized);
                    let rect = response.rect;
                    let tip = match kind {
                        crate::ui::WindowButton::Close => language.text("Close"),
                        crate::ui::WindowButton::Maximize => {
                            if maximized {
                                language.text("Restore")
                            } else {
                                language.text("Maximize")
                            }
                        }
                        crate::ui::WindowButton::Minimize => language.text("Minimize"),
                    };
                    response.on_hover_text(tip);
                    if should_close {
                        close = true;
                    }
                    rects.push(rect);
                }
                rects
            })
            .inner
        });
        let buttons = strip.inner;
        if !embedded {
            // The window has no system title bar, like the main one.
            // A double click on the free space maximizes.
            let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
            for (index, rect) in header_drag_regions(strip.response.rect, &buttons)
                .into_iter()
                .enumerate()
            {
                let drag = ui
                    .interact(
                        rect,
                        ui.scope_id().with(("window_drag", index)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab);
                if drag.double_clicked() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                if drag.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
        }
        // Hidden domains leave the window entirely, counts included,
        // unless the user asks to see them.
        let hidden_count = entries.iter().filter(|entry| hidden.covers(entry)).count();
        let listed: Vec<&Entry> = entries
            .iter()
            .filter(|entry| view.show_hidden || !hidden.covers(entry))
            .collect();
        let entries = listed;
        // The quick filters count over every listed entry, before both
        // filters: they tell what there is to see, whatever the
        // search says.
        let refused = entries
            .iter()
            .filter(|entry| entry.category == Category::DnsRefused)
            .count();
        let success = entries
            .iter()
            .filter(|entry| entry.category == Category::DnsSuccess)
            .count();
        let http = entries
            .iter()
            .filter(|entry| entry.category == Category::Http)
            .count();
        let banned = entries
            .iter()
            .filter(|entry| entry.category == Category::Banned)
            .count();
        ui.horizontal(|ui| {
            for (value, label, count) in [
                (QuickFilter::All, language.text("All"), entries.len()),
                (
                    QuickFilter::Refused,
                    language.text("filter|Refused"),
                    refused,
                ),
                (QuickFilter::Success, language.text("Success"), success),
                (QuickFilter::Http, "HTTP", http),
                // A quick filter for bans only once there is one.
                (QuickFilter::Banned, language.text("filter|Banned"), banned),
            ] {
                if value == QuickFilter::Banned && count == 0 {
                    continue;
                }
                let label = format!("{label} · {count}");
                if ui.selectable_label(view.quick == value, label).clicked() {
                    view.quick = value;
                }
            }
            // What is left out, and the way to its list.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(language.text("Hidden domains…")).clicked() {
                    ask.manage = true;
                }
                if hidden_count > 0 {
                    let label = format!("{} · {hidden_count}", language.text("Show hidden"));
                    if ui.selectable_label(view.show_hidden, label).clicked() {
                        view.show_hidden = !view.show_hidden;
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            // Ctrl+F lands in the search; Escape empties it.
            let wants_focus = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));
            let field = egui::TextEdit::singleline(&mut view.text)
                .hint_text(language.text("Filter"))
                .desired_width(220.0)
                .id_salt("traffic_filter");
            let response = ui.add(field);
            if wants_focus {
                response.request_focus();
            }
            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if response.has_focus() && escape {
                view.text.clear();
                response.surrender_focus();
            }
        });
        let lowercase = view.text.to_lowercase();
        let shown: Vec<&Entry> = entries
            .iter()
            .copied()
            .rev()
            .filter(|entry| {
                let quick_ok = match view.quick {
                    QuickFilter::All => true,
                    QuickFilter::Refused => entry.category == Category::DnsRefused,
                    QuickFilter::Success => entry.category == Category::DnsSuccess,
                    QuickFilter::Http => entry.category == Category::Http,
                    QuickFilter::Banned => entry.category == Category::Banned,
                };
                quick_ok && matches(entry, language, &lowercase)
            })
            .collect();
        ui.label(format!("{} {}", shown.len(), language.text("line(s)")));
        // The table: the header stays visible while the rows scroll,
        // and the colours follow the result, always with its text.
        let plain = ui.visuals().text_color();
        let allow_label = language.text("Allow");
        let allow_font = egui::TextStyle::Button.resolve(ui.style());
        let allow_width = ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(allow_label.to_owned(), allow_font, plain)
                .size()
                .x
        });
        let eye_size = 22.0;
        let spacing = ui.spacing().item_spacing.x;
        let actions_width =
            allow_width.ceil() + 2.0 * ui.spacing().button_padding.x + spacing + eye_size + 2.0;
        // Reserve room for the localized actions first. The other columns
        // share what remains and truncate text that exceeds their width.
        let widths = [150.0, 132.0, 70.0, 152.0, 45.0, 115.0];
        let available = content_width
            - ui.spacing().scroll.allocated_width()
            - widths.len() as f32 * spacing
            - actions_width;
        let scale = (available / widths.iter().sum::<f32>()).clamp(0.0, 1.0);
        let column = |width| egui_extras::Column::exact(width * scale).clip(true);
        let [time, client, service, _, kind, result] = widths;
        let table = egui_extras::TableBuilder::new(ui)
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(column(time))
            .column(column(client))
            .column(column(service))
            .column(egui_extras::Column::remainder().clip(true))
            .column(column(kind))
            .column(column(result))
            .column(egui_extras::Column::exact(actions_width))
            .resizable(false)
            .min_scrolled_height(100.0);
        table
            .header(24.0, |mut header| {
                for title in [
                    language.text("Time"),
                    "Client",
                    language.text("Service"),
                    language.text("Domain / path"),
                    language.text("Type"),
                    language.text("Result"),
                    "",
                ] {
                    header.col(|ui| {
                        ui.add(
                            egui::Label::new(RichText::new(title).heading().size(14.0)).truncate(),
                        );
                    });
                }
            })
            .body(|mut body| {
                for entry in shown {
                    // The result follows its category, always with its
                    // text and most of the time with a pictogram, so
                    // nothing rides on colour alone. NODATA is the one
                    // neutral answer in Others; everything else there
                    // is a real error.
                    let (result_color, result_icon) = match entry.category {
                        Category::DnsRefused => (colors.warning, Some(crate::ui::Icon::Slash)),
                        Category::DnsSuccess => (colors.success, Some(crate::ui::Icon::Check)),
                        Category::Banned => (colors.error, Some(crate::ui::Icon::Ban)),
                        Category::Http => (plain, None),
                        Category::Other if entry.result == "NODATA" => (colors.muted, None),
                        Category::Other => (colors.error, Some(crate::ui::Icon::Warn)),
                    };
                    let mut allow_here = None;
                    let mut hide_here = None;
                    let mut unhide_here = None;
                    body.row(26.0, |mut row| {
                        row.col(|ui| {
                            // Local time at a glance, the UTC stamp one
                            // hover away.
                            let time = ui
                                .add(egui::Label::new(local_timestamp(entry.time)).truncate())
                                .on_hover_text(format!("{} UTC", timestamp(entry.time)));
                            let _ = time;
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(language.message(&entry.client)).truncate());
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(&entry.protocol).truncate());
                        });
                        row.col(|ui| {
                            let target = ui.add(
                                egui::Label::new(language.history_target(&entry.target)).truncate(),
                            );
                            // Right click: copy the domain, or allow it
                            // straight from the refused row.
                            target.context_menu(|ui| {
                                if ui.button(language.text("Copy domain")).clicked() {
                                    ui.ctx().copy_text(entry.target.clone());
                                    ui.close();
                                }
                                if entry.category == Category::DnsRefused
                                    && dns::is_plain_domain(&entry.target)
                                    && ui.button(language.text("Allow this domain")).clicked()
                                {
                                    allow_here = Some(entry.target.clone());
                                    ui.close();
                                }
                                if dns::is_plain_domain(&entry.target)
                                    && !hidden.covers(entry)
                                    && ui.button(language.text("Hide this domain")).clicked()
                                {
                                    hide_here = Some(entry.target.clone());
                                    ui.close();
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.add(egui::Label::new(language.message(&entry.kind)).truncate());
                        });
                        row.col(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            let text = language.message(&entry.result);
                            match result_icon {
                                Some(icon) => {
                                    let _ = crate::ui::icon_label(ui, icon, text, result_color);
                                }
                                None => {
                                    ui.label(RichText::new(text).color(result_color));
                                }
                            }
                        });
                        // The Allow action of a refused DNS row names
                        // the domain to allow; anything else leaves the
                        // cell empty.
                        row.col(|ui| {
                            if entry.category == Category::DnsRefused
                                && dns::is_plain_domain(&entry.target)
                                && ui.small_button(allow_label).clicked()
                            {
                                allow_here = Some(entry.target.clone());
                            }
                            // The eye: hide the domain of this line, or
                            // show it again when a rule of its own
                            // hides it.
                            if dns::is_plain_domain(&entry.target) {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if !hidden.covers(entry) {
                                            let eye = crate::ui::sized_icon_button(
                                                ui,
                                                crate::ui::Icon::EyeOff,
                                                eye_size,
                                            )
                                            .on_hover_text(language.text("Hide this domain"));
                                            if eye.clicked() {
                                                hide_here = Some(entry.target.clone());
                                            }
                                        } else if hidden.exactly(&entry.target) {
                                            let eye = crate::ui::sized_icon_button(
                                                ui,
                                                crate::ui::Icon::Eye,
                                                eye_size,
                                            )
                                            .on_hover_text(language.text("Show again"));
                                            if eye.clicked() {
                                                unhide_here = Some(entry.target.clone());
                                            }
                                        }
                                    },
                                );
                            }
                        });
                    });
                    if let Some(text) = allow_here {
                        ask.allow = Some(text);
                    }
                    if let Some(text) = hide_here {
                        ask.hide = Some(text);
                    }
                    if let Some(text) = unhide_here {
                        ask.unhide = Some(text);
                    }
                }
            });
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                language.text("Only the last 5,000 lines, all devices combined, are kept."),
            )
            .small()
            .color(colors.muted),
        );
    };
    if embedded {
        content(ui);
    } else {
        let window = ui.max_rect();
        egui::CentralPanel::default().show(ui, content);
        paint_window_border(ui, window);
        // Like the main one, the window is undecorated: thin resize
        // zones along its edges.
        crate::ui::resize_handles(ui, window);
    }
    close
}
/// The wall-clock time of an entry in the desktop's own timezone.
/// chrono reads the platform's timezone rules; the pure Gregorian code
/// above stays the UTC reference.
fn local_timestamp(time: std::time::SystemTime) -> String {
    use chrono::{DateTime, Local};
    let local: DateTime<Local> = time.into();
    local.format("%Y-%m-%d %H:%M:%S").to_string()
}
/// Subtract button rectangles from the header to avoid intercepting clicks.
fn header_drag_regions(header: egui::Rect, buttons: &[egui::Rect]) -> Vec<egui::Rect> {
    let mut regions = vec![header];
    for button in buttons {
        let mut remaining = Vec::new();
        for region in regions {
            let cut = region.intersect(*button);
            if !cut.is_positive() {
                remaining.push(region);
                continue;
            }
            let parts = [
                egui::Rect::from_min_max(region.min, egui::pos2(region.right(), cut.top())),
                egui::Rect::from_min_max(egui::pos2(region.left(), cut.bottom()), region.max),
                egui::Rect::from_min_max(
                    egui::pos2(region.left(), cut.top()),
                    egui::pos2(cut.left(), cut.bottom()),
                ),
                egui::Rect::from_min_max(
                    egui::pos2(cut.right(), cut.top()),
                    egui::pos2(region.right(), cut.bottom()),
                ),
            ];
            remaining.extend(parts.into_iter().filter(egui::Rect::is_positive));
        }
        regions = remaining;
    }
    regions
}
// Gregorian date from Unix days, avoiding platform-specific time APIs.
fn timestamp(time: std::time::SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let z = (secs / 86400) as i64 + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}

mod tuto;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::banned;
    use eframe::App as _;
    use nx2_station::history::{Category, Entry};
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicBool, Ordering};
    /// Pictures of every main state, written on demand.
    mod snapshots;

    /// Bounding box of the first painted text that is exactly `text`.
    fn find(out: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
        find_all(out, text).into_iter().next()
    }
    fn find_all(out: &egui::FullOutput, text: &str) -> Vec<egui::Rect> {
        fn visit(shape: &egui::epaint::Shape, text: &str, found: &mut Vec<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text == text => {
                    // The shape's pos anchors at the left, center or
                    // right edge depending on the galley's alignment.
                    let size = t.galley.size();
                    let min_x = match t.galley.job.halign {
                        egui::Align::Max => t.pos.x - size.x,
                        egui::Align::Center => t.pos.x - size.x / 2.0,
                        _ => t.pos.x,
                    };
                    found.push(egui::Rect::from_min_size(egui::pos2(min_x, t.pos.y), size));
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| visit(shape, text, found));
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for shape in &out.shapes {
            visit(&shape.shape, text, &mut found);
        }
        found
    }
    /// Centre of every row menu button, top to bottom.
    /// The rect of the first painted text containing `needle`, for
    /// banner lines whose exact wording varies with the OS.
    fn find_containing(out: &egui::FullOutput, needle: &str) -> Option<egui::Rect> {
        fn visit(shape: &egui::epaint::Shape, needle: &str, found: &mut Option<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text.contains(needle) => {
                    let size = t.galley.size();
                    let min_x = match t.galley.job.halign {
                        egui::Align::Max => t.pos.x - size.x,
                        egui::Align::Center => t.pos.x - size.x / 2.0,
                        _ => t.pos.x,
                    };
                    *found = Some(egui::Rect::from_min_size(egui::pos2(min_x, t.pos.y), size));
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| visit(shape, needle, found));
                }
                _ => {}
            }
        }
        let mut found = None;
        for shape in &out.shapes {
            visit(&shape.shape, needle, &mut found);
        }
        found
    }
    /// Clicks the painted closing cross of the banner showing
    /// `text`, located on that banner's row, at the right edge.
    fn close_banner(app: &mut App, ctx: &egui::Context, out: &egui::FullOutput, text: &str) {
        let banner = find(out, text).expect("the banner text must show");
        let close = egui::pos2(974.0, banner.center().y);
        click(app, ctx, close);
    }
    /// Clicks the closing cross of the banner whose wording varies:
    /// located through a text it contains.
    fn close_banner_containing(
        app: &mut App,
        ctx: &egui::Context,
        out: &egui::FullOutput,
        needle: &str,
    ) {
        let banner = find_containing(out, needle).expect("the banner text must show");
        let close = egui::pos2(974.0, banner.center().y);
        click(app, ctx, close);
    }
    /// A secondary-button click, the row menus' other door.
    fn right_click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2) {
        let secondary = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        pointer_frame(
            app,
            ctx,
            vec![egui::Event::PointerMoved(pos), secondary(pos, true)],
        );
        pointer_frame(app, ctx, vec![secondary(pos, false)]);
    }
    /// Centre of the header's painted gear, left of the window buttons
    /// (– at ~886, □ at ~930, ✕ at ~974).
    const GEAR: egui::Pos2 = egui::pos2(834.0, 22.0);
    /// Centre of the header's painted ✕.
    const CLOSE: egui::Pos2 = egui::pos2(974.0, 22.0);
    /// Services running on throwaway local ports.
    fn start_services(app: &mut App) {
        let network = Config {
            listen: Ipv4Addr::LOCALHOST,
            dns_port: 0,
            http_port: 0,
            ..Config::default()
        };
        app.server = Some(Server::start(network, app.history.clone(), None).unwrap());
    }
    #[test]
    fn hidden_domains_leave_the_traffic_window_until_asked_back() {
        let (mut app, _) = app();
        let path = temp_settings("hidden-domains");
        app.path = Some(path.clone());
        // The real default: the 90DNS traffic is hidden.
        app.hidden.banned = true;
        push(
            &app,
            20,
            4000,
            Category::DnsRefused,
            "noisy.example",
            "REFUSED",
        );
        push(
            &app,
            20,
            4000,
            Category::DnsRefused,
            "useful.example",
            "REFUSED",
        );
        push(&app, 20, 4000, Category::Banned, "ads.example", "Banni");
        let ctx = egui::Context::default();
        let source = Source::Device(Ipv4Addr::new(192, 168, 1, 20).into());
        app.open_traffic(&ctx, source);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The banned line is out, and counted as hidden.
        assert!(find(&out, "ads.example").is_none());
        assert!(find(&out, "Tout · 2").is_some());
        assert!(find(&out, "Afficher les masqués · 1").is_some());
        // Hiding a domain by hand: saved, and its line goes away.
        app.hide_domain("noisy.example", false).unwrap();
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "noisy.example").is_none());
        assert!(find(&out, "useful.example").is_some());
        assert!(find(&out, "Afficher les masqués · 2").is_some());
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.hidden_domains.len(), 1);
        assert!(!saved.show_banned_traffic);
        // The same domain twice, or nonsense, is refused.
        assert!(app.hide_domain("noisy.example", false).is_err());
        assert!(app.hide_domain("pas un domaine", false).is_err());
        // Asking for the hidden lines brings all three back.
        click(
            &mut app,
            &ctx,
            find(&out, "Afficher les masqués · 2").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "noisy.example").is_some());
        assert!(find(&out, "ads.example").is_some());
        assert!(find(&out, "Tout · 3").is_some());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_hidden_domains_editor_edits_removes_and_switches_the_ban_list() {
        let (mut app, _) = app();
        app.hidden.banned = true;
        app.hide_domain_unsaved("a.example");
        app.hide_domain_unsaved("b.example");
        app.open_hidden_dialog(None);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for text in [
            "Domaines masqués",
            "Masquer les domaines de la liste de blocage 90DNS",
            "Domaines masqués à la main (2)",
            "a.example",
            "b.example",
            "Masquer un domaine",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        // Edit the first row: its pattern lands in the field, and
        // saving replaces it in place.
        let edit = find_all(&out, "Modifier")[0];
        click(&mut app, &ctx, edit.center());
        assert_eq!(app.hidden_editing, Some(0));
        assert_eq!(app.hidden_add.text, "a.example");
        app.hidden_add.text = "c.example".into();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        let patterns = |app: &App| -> Vec<String> {
            app.hidden
                .rules
                .iter()
                .map(|rule| rule.pattern.clone())
                .collect()
        };
        assert_eq!(patterns(&app), ["c.example", "b.example"]);
        assert_eq!(app.hidden_editing, None);
        // The 90DNS switch.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Masquer les domaines de la liste de blocage 90DNS")
                .unwrap()
                .center(),
        );
        assert!(!app.hidden.banned);
    }
    #[test]
    fn closing_asks_while_the_services_run_and_remembers_the_answer() {
        let (mut app, _) = app();
        let path = temp_settings("close-question");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        start_services(&mut app);
        click(&mut app, &ctx, CLOSE);
        assert!(app.close_asking && !app.quitting);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The tests have no notification area: the keep-running choice
        // is Minimize, not Hide.
        for text in [
            "Fermer NX2 Station ?",
            "Ne plus demander",
            "Réduire",
            "Quitter",
            "Annuler",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        assert!(find(&out, "Masquer").is_none());
        // Cancel changes nothing.
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        assert!(!app.close_asking && !app.quitting && app.server.is_some());
        // Quit with the box ticked: remembered, in memory and on disk.
        // One frame lets the closed dialog's backdrop go away first.
        pointer_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(CLOSE)]);
        click(&mut app, &ctx, CLOSE);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Ne plus demander").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Quitter").unwrap().center());
        assert!(app.quitting && app.server.is_none());
        assert_eq!(app.close_action, Some(i18n::CloseAction::Quit));
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.close_action, Some(i18n::CloseAction::Quit));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_remembered_hide_puts_the_window_away_without_asking() {
        let (mut app, _) = app();
        app.close_action = Some(i18n::CloseAction::Hide);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        start_services(&mut app);
        pointer_frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(CLOSE),
                pointer_button(CLOSE, true),
            ],
        );
        let released = pointer_frame(&mut app, &ctx, vec![pointer_button(CLOSE, false)]);
        assert!(!app.close_asking && !app.quitting && app.server.is_some());
        // No notification area here, so the window is minimised.
        let commands = &released.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Minimized(true)))
        );
    }
    #[test]
    fn configuration_folder_does_not_open_a_browser_url() {
        let (mut app, _) = app();
        let file = temp_settings("configuration-folder");
        std::fs::write(&file, "").unwrap();
        app.path = Some(file.join("settings.json"));
        app.settings_open = true;
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let pos = find(&out, "Dossier de configuration").unwrap().center();
        pointer_frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
        );
        let out = pointer_frame(&mut app, &ctx, vec![pointer_button(pos, false)]);
        std::fs::remove_file(file).unwrap();
        assert!(app.error.is_some());
        assert!(
            !out.platform_output
                .commands
                .iter()
                .any(|command| { matches!(command, egui::OutputCommand::OpenUrl(_)) })
        );
    }
    #[test]
    fn settings_can_change_what_closing_does() {
        let (mut app, _) = app();
        app.close_action = Some(i18n::CloseAction::Quit);
        app.settings_open = true;
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "À la fermeture").is_some());
        click(&mut app, &ctx, find(&out, "Demander").unwrap().center());
        assert_eq!(app.close_action, None);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Masquer").unwrap().center());
        assert_eq!(app.close_action, Some(i18n::CloseAction::Hide));
    }
    fn click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2) {
        pointer_frame(
            app,
            ctx,
            vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
        );
        pointer_frame(app, ctx, vec![pointer_button(pos, false)]);
    }
    fn push(app: &App, last: u8, port: u16, category: Category, target: &str, result: &str) {
        app.history.push(Entry::device(
            SocketAddr::from(([192, 168, 1, last], port)),
            category,
            "DNS UDP",
            target,
            "A",
            result,
        ));
    }
    #[test]
    fn main_window_lists_one_row_per_device_with_its_counters() {
        let (mut app, _) = app();
        for (category, count) in [
            (Category::DnsRefused, 12),
            (Category::DnsSuccess, 4),
            (Category::Http, 3),
            (Category::Other, 5),
        ] {
            for port in 0..count {
                push(&app, 42, 1000 + port, category, "x", "y");
            }
        }
        app.history.push(Entry::server("DNS UDP", "boom"));
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for (header, value) in [
            ("Refus", "12"),
            ("Succès", "4"),
            ("HTTP", "3"),
            ("Autres", "5"),
        ] {
            let header = find(&out, header).unwrap_or_else(|| panic!("Missing: {header}"));
            let value = find(&out, value).unwrap_or_else(|| panic!("Missing: {value}"));
            // The counters are right-aligned under their header.
            assert!(
                (header.right() - value.right()).abs() < 4.0,
                "counter not under its column"
            );
        }
        for text in ["Équipements · 1", "Équipement", "192.168.1.42", "serveur"] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        // The .42 device row sits above the special rows at the bottom.
        assert!(find(&out, "192.168.1.42").unwrap().top() < find(&out, "serveur").unwrap().top());
        for gone in ["Historique", "Filtrer", "192.168.1.42:1000", "Refus DNS"] {
            assert!(find(&out, gone).is_none(), "Still shown: {gone}");
        }
        // The Trafic button is visible on every row.
        assert_eq!(find_all(&out, "Trafic").len(), 2);
    }

    /// Records launches and serves a scripted status and console, so the UI can
    /// be driven without touching the network or spawning any process.
    ///
    /// One recorded launch: the script, the chosen command's name (None
    /// for the implicit command of a flat script), the target, the
    /// update-first flag and the forced-standalone flag.
    type Launch = (Script, Option<String>, Ipv4Addr, bool, bool);
    #[derive(Default)]
    struct FakeRunner {
        // One `Launch` per launch.
        launches: std::sync::Mutex<Vec<Launch>>,
        stops: std::sync::Mutex<usize>,
        confirms: std::sync::Mutex<Vec<u64>>,
        status: std::sync::Mutex<Option<Status>>,
        console: std::sync::Mutex<Vec<Line>>,
        refuse: std::sync::Mutex<bool>,
    }
    impl FakeRunner {
        fn set_status(&self, status: Status) {
            *self.status.lock().unwrap() = Some(status);
        }
        fn set_console(&self, lines: Vec<Line>) {
            *self.console.lock().unwrap() = lines;
        }
        fn launched(&self) -> Vec<Launch> {
            self.launches.lock().unwrap().clone()
        }
        fn stop_count(&self) -> usize {
            *self.stops.lock().unwrap()
        }
        fn confirm_count(&self) -> usize {
            self.confirms.lock().unwrap().len()
        }
        fn confirm_tokens(&self) -> Vec<u64> {
            self.confirms.lock().unwrap().clone()
        }
        fn current(&self) -> Status {
            self.status.lock().unwrap().clone().unwrap_or(Status::Idle)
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
            force_standalone: bool,
        ) -> Result<(), String> {
            self.launches
                .lock()
                .unwrap()
                .push((script, command, ip, update, force_standalone));
            if *self.refuse.lock().unwrap() {
                Err("busy".into())
            } else {
                Ok(())
            }
        }
        fn stop(&self) {
            *self.stops.lock().unwrap() += 1;
            // A real stop winds the run down; model that so `active()` turns
            // false and the bounded wait in `quit()` returns at once.
            *self.status.lock().unwrap() = Some(Status::Stopped);
        }
        fn confirm(&self, token: u64) {
            self.confirms.lock().unwrap().push(token);
        }
        fn status(&self) -> Status {
            self.current()
        }
        fn console_lines(&self) -> Vec<Line> {
            self.console.lock().unwrap().clone()
        }
        fn clear_console(&self) {
            self.console.lock().unwrap().clear();
        }
        fn active(&self) -> bool {
            matches!(
                self.current(),
                Status::Running { .. } | Status::Waiting { .. }
            )
        }
    }
    fn mk_script(name: &str, url: &str, visible: bool) -> Script {
        Script {
            id: format!("id-{name}"),
            name: name.into(),
            source: ScriptSource::Repo {
                url: url.into(),
                reference: "main".into(),
            },
            deps: runner::config::Deps::default(),
            commands: vec![runner::config::ScriptCommand {
                name: None,
                dir: None,
                pre: Vec::new(),
                exec: vec![runner::config::CmdSpec::Line("true".into())],
                post: Vec::new(),
            }],
            visible,
        }
    }
    /// A script of two named commands, as a `commands:` script reads.
    fn mk_commands_script(name: &str, url: &str) -> Script {
        let named = |command: &str| runner::config::ScriptCommand {
            name: Some(command.into()),
            dir: None,
            pre: Vec::new(),
            exec: vec![runner::config::CmdSpec::Line("true".into())],
            post: Vec::new(),
        };
        let mut script = mk_script(name, url, true);
        script.commands = vec![named("Permanant"), named("Temporaire")];
        script
    }
    fn fake_app(runner: Arc<FakeRunner>) -> (App, mpsc::Sender<Action>) {
        let (tx, actions) = mpsc::channel();
        let config = Config::default();
        (
            App {
                listen: config.listen.to_string(),
                answer: config.answer.to_string(),
                config,
                language: Language::Fr,
                language_override: None,
                theme: crate::ui::theme::ThemeChoice::default(),
                zoom: 1.0,
                hide_hinted: false,
                // Tests see every line unless they hide some themselves.
                hidden: Hidden::default(),
                hidden_open: false,
                hidden_source: None,
                hidden_add: AllowState::default(),
                hidden_editing: None,
                hidden_error: None,
                notice: None,
                toast: None,
                settings_open: false,
                zoom_pending: false,
                history: History::default(),
                devices: BTreeMap::new(),
                new_device: String::new(),
                new_name: String::new(),
                naming: None,
                allowing: None,
                allowing_source: None,
                rules_open: false,
                add_open: false,
                confirm_clear: false,
                add_error: None,
                rules_add: AllowState::default(),
                rules_error: None,
                allow_error: None,
                ban_search: String::new(),
                ban_file: None,
                // Tests never read the system neighbour table.
                neighbors: Neighbors::fixed(BTreeMap::new()),
                server: None,
                tray: None,
                actions,
                error: None,
                traffic: BTreeMap::new(),
                quitting: false,
                path: None,
                scripts: Vec::new(),
                confirmed_sources: Vec::new(),
                force_standalone: false,
                dns_rules: Arc::new(RwLock::new(Vec::new())),
                upstream_override: Arc::new(Mutex::new(String::new())),
                override_edit: String::new(),
                listen_error: None,
                answer_error: None,
                upstream_error: None,
                focus_answer: false,
                focus_listen: false,
                console_hidden: false,
                local_ips: Vec::new(),
                answer_custom: false,
                advanced_open: false,
                ban_open: false,
                undo: None,
                close_action: None,
                close_asking: false,
                close_remember: false,
                service_failed: false,
                // Tests never spawn the update thread and start from an
                // empty list, so no test touches the network.
                banned: Arc::new(RwLock::new(Vec::new())),
                banned_etag: String::new(),
                ban_dirty: Arc::new(AtomicBool::new(false)),
                ban_mailbox: Arc::new(Mutex::new(String::new())),
                runner,
                // A real data dir so runs reach the fake runner; tests that need
                // the "missing data dir" path clear it explicitly.
                data_dir: Some(std::env::temp_dir()),
                pending_run: None,
                // Tests open the assistant themselves.
                setup_pending: false,
                tuto: None,
            },
            tx,
        )
    }
    fn app() -> (App, mpsc::Sender<Action>) {
        fake_app(Arc::new(FakeRunner::default()))
    }
    impl App {
        /// A hidden domain put in place without touching the disk.
        fn hide_domain_unsaved(&mut self, pattern: &str) {
            self.hidden.rules.push(DnsRule {
                pattern: pattern.into(),
                subdomains: false,
            });
        }
    }

    #[test]
    fn tray_open_is_processed_without_painting_the_hidden_window() {
        let (mut app, tx) = app();
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        tx.send(Action::Show).unwrap();
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| app.logic(ctx, &mut frame));
        let commands = output
            .viewport_commands
            .get(&egui::ViewportId::ROOT)
            .unwrap();
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Visible(true)))
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Focus))
        );
    }

    #[test]
    fn missing_tray_keeps_window_accessible() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        // No tray: the window is minimised, never made invisible.
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| app.hide(ctx));
        assert!(app.error.is_none());
        assert!(
            !output
                .viewport_commands
                .values()
                .flatten()
                .any(|c| matches!(c, egui::ViewportCommand::Visible(false)))
        );
    }

    #[test]
    fn tray_quit_is_processed_without_a_ui_pass() {
        let (mut app, tx) = app();
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        tx.send(Action::Quit).unwrap();
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| app.logic(ctx, &mut frame));
        assert!(app.quitting);
        assert!(
            output
                .viewport_commands
                .values()
                .flatten()
                .any(|c| matches!(c, egui::ViewportCommand::Close))
        );
    }

    #[test]
    fn history_timestamps_include_utc_date() {
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00");
        assert_eq!(
            timestamp(UNIX_EPOCH + Duration::from_secs(1709251199)),
            "2024-02-29 23:59:59"
        );
    }
    #[test]
    fn full_ipv4_addresses_fit_in_both_fields() {
        const IP: &str = "255.255.255.254";
        fn check(shape: &egui::epaint::Shape, clip: egui::Rect, found: &mut usize) {
            match shape {
                egui::epaint::Shape::Vec(shapes) => {
                    for shape in shapes {
                        check(shape, clip, found);
                    }
                }
                egui::epaint::Shape::Text(text) if text.galley.job.text == IP => {
                    *found += 1;
                    assert!(
                        clip.width() >= text.galley.size().x,
                        "IP clipped: text {} px, field {} px",
                        text.galley.size().x,
                        clip.width()
                    );
                }
                _ => {}
            }
        }
        for width in [720.0, 1000.0] {
            let (mut app, _) = app();
            app.listen = IP.into();
            app.answer = IP.into();
            let ctx = egui::Context::default();
            let mut frame = eframe::Frame::_new_kittest();
            let input = |width| egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 650.0),
                )),
                ..Default::default()
            };
            // Two warm-up passes settle the layout.
            let mut output = ctx.run_ui(input(width), |root| app.ui(root, &mut frame));
            output.textures_delta.clear();
            let mut output = ctx.run_ui(input(width), |root| app.ui(root, &mut frame));
            output.textures_delta.clear();
            // The answer field and the console strip show it at once.
            let mut found = 0;
            for shape in &output.shapes {
                check(&shape.shape, shape.clip_rect, &mut found);
            }
            assert!(found >= 1, "The answer field must render unclipped");
            // The listen field lives in the folded advanced options,
            // behind a disclosure that says the section was changed.
            let advanced = find(&output, "Options réseau avancées · modifiées")
                .unwrap()
                .center();
            click(&mut app, &ctx, advanced);
            let mut output = ctx.run_ui(input(width), |root| app.ui(root, &mut frame));
            output.textures_delta.clear();
            let mut found = 0;
            for shape in &output.shapes {
                check(&shape.shape, shape.clip_rect, &mut found);
            }
            assert!(found >= 2, "The listen field must render unclipped too");
        }
    }
    #[test]
    fn saved_port_overrides_are_ignored_and_not_written() {
        let old =
            r#"{"listen":"192.168.1.27","answer":"192.168.1.27","dns_port":5353,"http_port":8080}"#;
        let config: Config = serde_json::from_str(old).unwrap();
        assert_eq!(config.dns_port, 53);
        assert_eq!(config.http_port, 80);
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved.get("dns_port").is_none());
        assert!(saved.get("http_port").is_none());
    }

    #[test]
    fn application_always_starts_with_standard_ports() {
        let (mut app, _) = app();
        app.config.dns_port = 5353;
        app.config.http_port = 8080;
        let config = app.parse_config().unwrap();
        assert_eq!(config.dns_port, 53);
        assert_eq!(config.http_port, 80);
    }
    fn pointer_frame(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 650.0),
            )),
            events,
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(input, |root| app.ui(root, &mut frame));
        output.textures_delta.clear();
        output
    }
    fn has_window_drag(output: &egui::FullOutput) -> bool {
        output
            .viewport_output
            .values()
            .flat_map(|v| &v.commands)
            .any(|c| matches!(c, egui::ViewportCommand::StartDrag))
    }
    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }
    /// Types `text` into the focused text field, as one input burst.
    fn type_text(app: &mut App, ctx: &egui::Context, text: &str) {
        pointer_frame(app, ctx, vec![egui::Event::Text(text.into())]);
    }
    /// One Backspace press in the focused text field.
    fn backspace(app: &mut App, ctx: &egui::Context) {
        pointer_frame(
            app,
            ctx,
            vec![egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
    }
    #[test]
    fn empty_header_and_its_padding_can_drag_the_window() {
        for y in [6.0, 22.0, 42.0] {
            let (mut app, _) = app();
            let ctx = egui::Context::default();
            for _ in 0..2 {
                pointer_frame(&mut app, &ctx, vec![]);
            }
            let pos = egui::pos2(500.0, y);
            let down = pointer_frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
            );
            let moved = pointer_frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos + egui::vec2(30.0, 0.0))],
            );
            assert!(
                has_window_drag(&down) || has_window_drag(&moved),
                "No window drag from empty header at y={y}"
            );
        }
    }
    #[test]
    fn header_buttons_stay_clickable_without_dragging_the_window() {
        // The drawn ✕ of the title bar: with nothing running there is
        // nothing to keep alive, so it leaves.
        {
            let (mut app, _) = app();
            let ctx = egui::Context::default();
            pointer_frame(&mut app, &ctx, vec![]);
            let output = pointer_frame(&mut app, &ctx, vec![]);
            let close = output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map(|v| v.commands.clone())
                .unwrap_or_default();
            let _ = close;
            // The buttons are painted shapes without text, so click the
            // far right of the header, where ✕ sits.
            let pos = egui::pos2(988.0, 22.0);
            let down = pointer_frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
            );
            let released = pointer_frame(&mut app, &ctx, vec![pointer_button(pos, false)]);
            assert!(!has_window_drag(&down) && !has_window_drag(&released));
            assert!(app.quitting, "nothing runs: ✕ leaves");
        }
        // Minimize and Maximize send their viewport command, and never
        // a drag. The buttons are 36 px wide at the far right: ✕ at
        // ~974, □ at ~930, – at ~886, each centred in its square.
        for (x, expect_maximized) in [(886.0, false), (930.0, true)] {
            let (mut app, _) = app();
            let ctx = egui::Context::default();
            pointer_frame(&mut app, &ctx, vec![]);
            let pos = egui::pos2(x, 22.0);
            let down = pointer_frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
            );
            let released = pointer_frame(&mut app, &ctx, vec![pointer_button(pos, false)]);
            assert!(!has_window_drag(&down) && !has_window_drag(&released));
            assert!(
                released
                    .viewport_output
                    .values()
                    .flat_map(|v| &v.commands)
                    .any(|c| if expect_maximized {
                        matches!(c, egui::ViewportCommand::Maximized(true))
                    } else {
                        matches!(c, egui::ViewportCommand::Minimized(true))
                    }),
                "missing the viewport command for x={x}"
            );
        }
    }
    #[test]
    fn a_double_click_on_the_header_maximizes_instead_of_dragging() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let pos = egui::pos2(500.0, 22.0);
        let commands = |out: &egui::FullOutput| {
            out.viewport_output
                .values()
                .flat_map(|v| &v.commands)
                .any(|c| matches!(c, egui::ViewportCommand::Maximized(true)))
        };
        let mut saw = false;
        for _ in 0..2 {
            let down = pointer_frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos), pointer_button(pos, true)],
            );
            let up = pointer_frame(&mut app, &ctx, vec![pointer_button(pos, false)]);
            saw |= commands(&down) || commands(&up);
        }
        assert!(saw, "a double click on the header must maximize");
    }
    #[test]
    fn the_first_hide_shows_the_notification_area_hint_once() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        // No tray available: the window is only minimised, which never
        // counts as a hint.
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.hide(ctx));
        assert!(app.error.is_none());
        assert!(!app.hide_hinted);
        // The tray exists on a real desktop only: call the hint path
        // directly, as hide() does under the availability check.
        app.record_hide_hint();
        assert!(app.hide_hinted);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(
                &out,
                "NX2 Station continue dans la zone de notification ; les services restent actifs."
            )
            .is_some()
        );
        // The quiet info banner closes with its painted cross.
        close_banner(
            &mut app,
            &ctx,
            &out,
            "NX2 Station continue dans la zone de notification ; les services restent actifs.",
        );
        assert!(app.notice.is_none());
        // The second hide shows nothing: the hint was seen once, ever.
        app.record_hide_hint();
        assert!(app.notice.is_none());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(
                &out,
                "NX2 Station continue dans la zone de notification ; les services restent actifs."
            )
            .is_none()
        );
    }
    #[test]
    fn language_switch_preserves_running_services_and_saves_preference() {
        let (mut app, _) = app();
        let path = std::env::temp_dir().join(format!(
            "nx2station-language-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.path = Some(path.clone());
        let network = Config {
            listen: Ipv4Addr::LOCALHOST,
            dns_port: 0,
            http_port: 0,
            ..Config::default()
        };
        app.server = Some(Server::start(network, app.history.clone(), None).unwrap());
        let dns = app.server.as_ref().unwrap().dns_addr();
        app.set_language_choice(Some(Language::En));
        assert_eq!(app.language, Language::En);
        assert!(app.server.as_ref().unwrap().is_running());
        assert_eq!(app.server.as_ref().unwrap().dns_addr(), dns);
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.language, Some(Language::En));
        drop(app);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_language_dropdown_switches_the_whole_ui_and_can_return_to_the_system() {
        fn text_pos(shape: &egui::epaint::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text == wanted => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_pos(s, wanted)),
                _ => None,
            }
        }
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        let path = std::env::temp_dir().join(format!(
            "nx2station-ui-language-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.path = Some(path.clone());
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let find =
            |out: &egui::FullOutput, text| out.shapes.iter().find_map(|s| text_pos(&s.shape, text));
        // With no stored preference, the dropdown names the language
        // actually in use, with a quiet "(système)".
        let toggle = find(&out, "Français (système)").unwrap();
        click(&mut app, &ctx, toggle);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // Every language is written in its own tongue, whatever the
        // interface's current language.
        for label in ["Français", "English", "Langue du système"] {
            assert!(find(&out, label).is_some(), "Missing entry: {label}");
        }
        click(&mut app, &ctx, find(&out, "English").unwrap());
        assert_eq!(app.language, Language::En);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for label in [
            "Services",
            "Stopped",
            "This PC's IP",
            "Devices · 0",
            "Start DNS + HTTP",
            "On the console:",
        ] {
            assert!(
                find(&out, label).is_some(),
                "Missing English label: {label}"
            );
        }
        assert!(find(&out, "Arrêtés").is_none());
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.language, Some(Language::En));
        // The dropdown now shows the current language, and the system
        // entry is back within reach.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let toggle = find(&out, "English").unwrap();
        click(&mut app, &ctx, toggle);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "System language").is_some());
        click(&mut app, &ctx, find(&out, "System language").unwrap());
        // The preference is cleared: back to the system's language.
        assert_eq!(app.language_override, None);
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.language, None);
        assert_eq!(app.language, i18n::system_language());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_settings_window_changes_the_theme_and_the_text_size() {
        let (mut app, _) = app();
        let path = temp_settings("settings-theme");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        // The gear is painted, not text.
        click(&mut app, &ctx, GEAR);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for text in [
            "Paramètres",
            "Apparence",
            "Thème",
            "Taille du texte",
            "Système",
            "Clair",
            "Sombre",
            "Fermer",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        click(&mut app, &ctx, find(&out, "Clair").unwrap().center());
        assert_eq!(app.theme, crate::ui::theme::ThemeChoice::Light);
        assert!(
            ctx.options(|o| o.theme_preference == egui::ThemePreference::Light),
            "the choice must reach egui's theme preference"
        );
        // A bigger text size is applied and persisted.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "125 %").unwrap().center());
        assert!((app.zoom - 1.25).abs() < 0.01);
        // The context takes the new factor at the next pass.
        pointer_frame(&mut app, &ctx, vec![]);
        assert!((ctx.zoom_factor() - 1.25).abs() < 0.01);
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.theme, crate::ui::theme::ThemeChoice::Light);
        assert!((saved.zoom - 1.25).abs() < 0.01);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Fermer").unwrap().center());
        assert!(!app.settings_open);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn english_traffic_filter_matches_the_displayed_invalid_packet() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        app.language = Language::En;
        app.history.push(Entry::device(
            SocketAddr::from(([127, 0, 0, 1], 5353)),
            Category::Other,
            "DNS UDP",
            "Paquet invalide",
            "?",
            "En-tête DNS invalide",
        ));
        app.traffic.insert(
            Source::Device(IpAddr::from([127, 0, 0, 1])),
            TrafficView {
                text: "Invalid packet".into(),
                ..TrafficView::default()
            },
        );
        pointer_frame(&mut app, &ctx, vec![]);
        let output = pointer_frame(&mut app, &ctx, vec![]);
        // The search field itself also contains the query; the matching table
        // target must produce a second copy for the filtered request row.
        assert!(
            find_all(&output, "Invalid packet").len() >= 2,
            "The visible English target must match the traffic filter"
        );
    }
    #[test]
    fn the_traffic_button_opens_a_window_for_that_device_only() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            51234,
            Category::DnsSuccess,
            "ctest.cdn.nintendo.net",
            "A local",
        );
        push(
            &app,
            57,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The first Trafic button belongs to .42, the lowest row above
        // the others; the special rows have none until they carry
        // traffic themselves.
        let traffic = find_all(&out, "Trafic");
        click(&mut app, &ctx, traffic[0].center());
        let device = Source::Device(IpAddr::from([192, 168, 1, 42]));
        assert_eq!(app.traffic.keys().copied().collect::<Vec<_>>(), [device]);
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for text in [
            "Trafic de 192.168.1.42",
            "1 ligne(s)",
            "192.168.1.42:51234",
            "ctest.cdn.nintendo.net",
            "A local",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        assert!(find(&out, "example.com").is_none());
        // The ✕ closing path has its own direct-harness test: kittest
        // embeds immediate viewports, where pointer events never reach
        // the painted buttons.
    }
    #[test]
    fn reopening_a_traffic_window_keeps_its_filter() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Server);
        app.traffic.insert(
            Source::Server,
            TrafficView {
                text: "dns".into(),
                ..TrafficView::default()
            },
        );
        app.open_traffic(&ctx, Source::Server);
        assert_eq!(app.traffic.len(), 1);
        assert_eq!(app.traffic[&Source::Server].text, "dns");
    }
    #[test]
    fn traffic_window_stays_readable_when_its_lines_were_pushed_out() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            1,
            Category::DnsSuccess,
            "ctest.cdn.nintendo.net",
            "A local",
        );
        for port in 0..5000 {
            push(
                &app,
                57,
                port,
                Category::DnsRefused,
                "example.com",
                "REFUSED",
            );
        }
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from([192, 168, 1, 42])));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "0 ligne(s)").is_some());
        assert!(
            find(
                &out,
                "Seules les 5 000 dernières lignes, tous équipements confondus, sont conservées."
            )
            .is_some()
        );
        // The neighbour's counter is not capped by what the history retains.
        assert!(find(&out, "5000").is_some());
        app.history.clear();
        pointer_frame(&mut app, &ctx, vec![]);
        assert_eq!(app.traffic.len(), 1, "Clear must not close the window");
    }
    fn temp_settings(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "nx2station-{tag}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    fn saved_devices(path: &PathBuf) -> Vec<SavedDevice> {
        serde_json::from_str::<Settings>(&std::fs::read_to_string(path).unwrap())
            .unwrap()
            .devices
    }
    const D42: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 42);
    const D60: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 60);
    #[test]
    fn adding_and_removing_a_device_updates_the_table_and_the_saved_file() {
        let (mut app, _) = app();
        let path = temp_settings("devices");
        app.path = Some(path.clone());
        app.new_device = " 192.168.1.60 ".into();
        app.new_name = " Switch salon ".into();
        app.add_device().unwrap();
        assert_eq!((app.new_device.as_str(), app.new_name.as_str()), ("", ""));
        assert_eq!(
            saved_devices(&path),
            [SavedDevice {
                ip: D60,
                name: Some("Switch salon".into()),
                added: true
            }]
        );
        for bad in [
            "192.168.1.60",
            "not an ip",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "",
        ] {
            app.new_device = bad.into();
            assert!(app.add_device().is_err(), "Accepted: {bad:?}");
            assert_eq!(app.devices.len(), 1);
        }
        app.new_device.clear();
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for text in [
            "Équipement",
            "Origine",
            "Détecté",
            "Ajouté",
            "Switch salon",
            "192.168.1.60",
            "+ Ajouter",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        // Rows are sorted by IP: .42 (detected) then .60 (added). The
        // right click opens the row menu, like the ... button does.
        right_click(&mut app, &ctx, find(&out, "192.168.1.42").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Nommer").is_some());
        assert!(
            find(&out, "Retirer").is_none(),
            "a detected row cannot be removed"
        );
        right_click(&mut app, &ctx, find(&out, "192.168.1.60").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Retirer").unwrap().center());
        assert!(app.devices.is_empty());
        assert!(saved_devices(&path).is_empty());
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "192.168.1.60").is_none());
        assert!(find(&out, "192.168.1.42").is_some());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn naming_a_detected_device_is_saved_and_keeps_it_detected() {
        let (mut app, _) = app();
        let path = temp_settings("names");
        app.path = Some(path.clone());
        push(&app, 42, 1000, Category::Http, "x", "y");
        app.set_name(D42, "  Switch Lite  ");
        assert_eq!(app.error, None);
        assert_eq!(
            saved_devices(&path),
            [SavedDevice {
                ip: D42,
                name: Some("Switch Lite".into()),
                added: false
            }]
        );
        assert!(!std::fs::read_to_string(&path).unwrap().contains("added"));
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Switch Lite").is_some());
        assert!(find(&out, "Détecté").is_some());
        assert!(find(&out, "Ajouté").is_none());
        app.set_name(D42, &"é".repeat(60));
        assert_eq!(app.devices[&D42].name, Some("é".repeat(40)));
        app.set_name(D42, " ");
        assert!(app.devices.is_empty());
        assert!(saved_devices(&path).is_empty());
        // Clearing the name of an added device keeps the device.
        app.new_device = "192.168.1.60".into();
        app.new_name = "Dock".into();
        app.add_device().unwrap();
        app.set_name(D60, "");
        assert_eq!(
            saved_devices(&path),
            [SavedDevice {
                ip: D60,
                name: None,
                added: true
            }]
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn name_dialog_is_opened_from_the_menu_and_saves_on_confirm() {
        let (mut app, _) = app();
        let path = temp_settings("dialog");
        app.path = Some(path.clone());
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let open_dialog = |app: &mut App| {
            pointer_frame(app, &ctx, vec![]);
            let out = pointer_frame(app, &ctx, vec![]);
            // The right click opens the row menu, like the ... button.
            right_click(app, &ctx, find(&out, "192.168.1.42").unwrap().center());
            let out = pointer_frame(app, &ctx, vec![]);
            click(app, &ctx, find(&out, "Nommer").unwrap().center());
            pointer_frame(app, &ctx, vec![]);
            pointer_frame(app, &ctx, vec![])
        };
        let out = open_dialog(&mut app);
        assert_eq!(app.naming, Some((D42, String::new())));
        for text in ["Nom de 192.168.1.42", "Enregistrer", "Annuler"] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        app.naming.as_mut().unwrap().1 = "Dock".into();
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        assert_eq!(app.naming, None);
        assert_eq!(app.devices[&D42].name.as_deref(), Some("Dock"));
        assert_eq!(saved_devices(&path)[0].name.as_deref(), Some("Dock"));
        let out = open_dialog(&mut app);
        assert_eq!(app.naming, Some((D42, "Dock".into())));
        app.naming.as_mut().unwrap().1 = "Other".into();
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        assert_eq!(app.naming, None);
        assert_eq!(app.devices[&D42].name.as_deref(), Some("Dock"));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn named_device_title_is_used_by_its_traffic_window() {
        let (mut app, _) = app();
        app.devices.insert(
            D42,
            SavedDevice {
                ip: D42,
                name: Some("Dock".into()),
                added: false,
            },
        );
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Trafic de Dock (192.168.1.42)").is_some());
    }
    #[test]
    fn saved_devices_are_restored_once_each() {
        let history = History::default();
        let saved = |last: u8, name: Option<&str>, added: bool| SavedDevice {
            ip: Ipv4Addr::new(192, 168, 1, last),
            name: name.map(Into::into),
            added,
        };
        let restored = restore_devices(
            &history,
            vec![
                saved(60, None, true),
                saved(60, Some("duplicate"), true),
                saved(5, Some("  Lite  "), false),
                saved(9, None, false),
                saved(8, Some("   "), false),
            ],
        );
        assert_eq!(
            restored.values().cloned().collect::<Vec<_>>(),
            [saved(5, Some("Lite"), false), saved(60, None, true)]
        );
        let rows = history.devices();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].added);
        assert_eq!(rows[0].source, Source::Device(IpAddr::from(D60)));
    }
    #[test]
    fn restored_rules_drop_invalid_entries_and_keep_the_first_duplicate() {
        let saved = |pattern: &str, subdomains: bool| SavedRule {
            pattern: pattern.into(),
            subdomains,
        };
        // Hand-edited junk: invalid patterns are dropped, a repeated
        // (pattern, subdomains) pair keeps its first entry, and the
        // surrounding whitespace is trimmed away. A wildcard ignores the
        // subdomains flag whatever the file says, so a flagged wildcard
        // loads normalized and its flag-less twin counts as a duplicate.
        assert_eq!(
            restore_rules(vec![
                saved("  github.com  ", false),
                saved("a..b", false),
                saved("*middle.com", false),
                saved("-lead.com", true),
                saved("github.com", false),
                saved("github.com", true),
                saved("example.net", true),
                saved("example.net", true),
                saved("*.nintendo.net", true),
                saved("*.nintendo.net", false),
            ]),
            [
                DnsRule {
                    pattern: "github.com".into(),
                    subdomains: false
                },
                DnsRule {
                    pattern: "github.com".into(),
                    subdomains: true
                },
                DnsRule {
                    pattern: "example.net".into(),
                    subdomains: true
                },
                DnsRule {
                    pattern: "*.nintendo.net".into(),
                    subdomains: false
                },
            ]
        );
        assert!(restore_rules(Vec::new()).is_empty());
    }
    #[test]
    fn a_hand_edited_invalid_override_shows_in_the_editor_but_never_goes_live() {
        // A valid or blank loaded value, trimmed, reaches both the
        // editor buffer and the live setting.
        assert_eq!(
            restore_override("  192.168.1.1:5353  "),
            ("192.168.1.1:5353".to_owned(), "192.168.1.1:5353".to_owned())
        );
        assert_eq!(restore_override("   "), (String::new(), String::new()));
        // A hand-edited invalid value stays visible in the editor so
        // the user can fix it, but the live setting starts blank, so
        // no later save can write the junk back to the file.
        assert_eq!(restore_override("junk"), ("junk".to_owned(), String::new()));
    }
    #[test]
    fn the_live_rule_list_and_the_override_are_persisted_together() {
        let (mut app, _) = app();
        let path = temp_settings("dns-rules");
        app.path = Some(path.clone());
        *app.dns_rules.write().unwrap() = restore_rules(vec![
            SavedRule {
                pattern: "github.com".into(),
                subdomains: false,
            },
            SavedRule {
                pattern: "*.nintendo.net".into(),
                subdomains: false,
            },
        ]);
        *app.upstream_override.lock().unwrap() = "192.168.1.1:5353".into();
        app.error = app.persist().err();
        assert_eq!(app.error, None);
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved.dns_rules,
            [
                SavedRule {
                    pattern: "github.com".into(),
                    subdomains: false
                },
                SavedRule {
                    pattern: "*.nintendo.net".into(),
                    subdomains: false
                },
            ]
        );
        assert_eq!(saved.upstream_override, "192.168.1.1:5353");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_server_reads_the_live_rule_list_through_the_shared_arc() {
        let (app, _) = app();
        *app.dns_rules.write().unwrap() = restore_rules(vec![SavedRule {
            pattern: "github.com".into(),
            subdomains: false,
        }]);
        let forwarding = app.forwarding(&app.parse_config().unwrap());
        // The very Arc the app holds: later edits are seen by the relay
        // without a restart.
        assert!(Arc::ptr_eq(&forwarding.rules, &app.dns_rules));
        assert_eq!(forwarding.rules.read().unwrap()[0].pattern, "github.com");
    }
    #[test]
    fn the_server_reads_the_live_banned_list_through_the_shared_arc() {
        let (app, _) = app();
        *app.banned.write().unwrap() = banned::fallback();
        let cfg = app.parse_config().unwrap();
        let forwarding = app.forwarding(&cfg);
        // The very Arc the app holds: the startup update thread swaps
        // the list under it and the relay sees the result without a
        // restart.
        assert!(Arc::ptr_eq(&forwarding.banned, &app.banned));
        assert_eq!(forwarding.banned.read().unwrap().len(), 43);
    }

    /// A scratch file standing in for the config dir's ban file.
    fn scratch_ban_file(tag: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "nx2station-ban-{tag}-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, text).unwrap();
        path
    }
    #[test]
    fn a_startup_ban_file_with_entries_becomes_the_live_list() {
        let file = scratch_ban_file(
            "startup",
            "# Source: https://gitlab.com/a/90dns\nnintendo.com\n# a comment\nNINTENDO.NET\n",
        );
        assert_eq!(
            restore_banned(Some(&file)),
            [
                DnsRule {
                    pattern: "nintendo.com".into(),
                    subdomains: true
                },
                DnsRule {
                    pattern: "nintendo.net".into(),
                    subdomains: true
                },
            ]
        );
        std::fs::remove_file(&file).unwrap();
    }
    #[test]
    fn a_missing_or_empty_startup_ban_file_falls_back_to_the_embedded_list() {
        let fallback = banned::fallback();
        assert_eq!(fallback.len(), 43, "the shipped fallback holds 43 domains");
        // A first run has no ban file at all.
        let missing = std::env::temp_dir().join("nx2station-ban-absent-never-created.txt");
        let _ = std::fs::remove_file(&missing);
        assert_eq!(restore_banned(Some(&missing)), fallback);
        // A comments-only file parses to nothing: the fallback serves.
        let empty = scratch_ban_file("comments-only", "# one\n# two\n\n   \n");
        assert_eq!(restore_banned(Some(&empty)), fallback);
        std::fs::remove_file(&empty).unwrap();
        // No config dir at all: the embedded fallback still serves.
        assert_eq!(restore_banned(None), fallback);
    }
    #[test]
    fn a_finished_ban_update_is_stored_once_by_the_ui_pass() {
        let (mut app, _) = app();
        let path = temp_settings("ban-etag");
        app.path = Some(path.clone());
        // The update thread already swapped the live list; the mailbox
        // and the flag are all that is left to handle.
        *app.ban_mailbox.lock().unwrap() = "\"etag-1\"".into();
        app.ban_dirty.store(true, Ordering::SeqCst);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        assert!(!app.ban_dirty.load(Ordering::SeqCst), "the flag is cleared");
        assert_eq!(app.banned_etag, "\"etag-1\"");
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.banned_etag, "\"etag-1\"");
        // Silent bookkeeping: no error banner whatever happened.
        assert_eq!(app.error, None);
        // The cleared flag means a later pass writes nothing again.
        let _ = std::fs::remove_file(&path);
        pointer_frame(&mut app, &ctx, vec![]);
        assert!(!path.exists(), "a handled update never re-persists");
    }
    #[test]
    fn a_ban_update_save_failure_stays_silent() {
        let (mut app, _) = app();
        // No settings path: persist fails, and the failure is silent.
        *app.ban_mailbox.lock().unwrap() = "\"etag-2\"".into();
        app.ban_dirty.store(true, Ordering::SeqCst);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        assert_eq!(app.banned_etag, "\"etag-2\"");
        assert!(!app.ban_dirty.load(Ordering::SeqCst));
        assert_eq!(app.error, None, "a failed save never shows a banner");
    }
    #[test]
    fn a_down_ban_flag_writes_nothing() {
        let (mut app, _) = app();
        let path = temp_settings("ban-quiet");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        pointer_frame(&mut app, &ctx, vec![]);
        assert_eq!(app.banned_etag, "");
        assert!(!app.ban_dirty.load(Ordering::SeqCst));
        assert!(!path.exists(), "a down flag writes no settings file");
        let _ = std::fs::remove_file(&path);
    }
    /// Opens device .42's traffic window and clicks its single Autoriser
    /// button, leaving the allow dialog up. The device must have exactly
    /// one refused DNS row so the button is unique.
    fn open_allow_dialog(app: &mut App, ctx: &egui::Context) -> egui::FullOutput {
        app.open_traffic(ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(app, ctx, vec![]);
        let out = pointer_frame(app, ctx, vec![]);
        click(app, ctx, find(&out, "Autoriser").unwrap().center());
        pointer_frame(app, ctx, vec![])
    }
    #[test]
    fn allow_dialog_opens_in_the_native_traffic_viewport() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        assert_dialog_opens_in_native_traffic(&mut app, "Autoriser", "Autoriser un domaine");
    }
    #[test]
    fn hidden_dialog_opens_in_the_native_traffic_viewport() {
        let (mut app, _) = app();
        assert_dialog_opens_in_native_traffic(&mut app, "Domaines masqués…", "Domaines masqués");
    }
    fn assert_dialog_opens_in_native_traffic(app: &mut App, button: &str, heading: &str) {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let source = Source::Device(IpAddr::from(D42));
        app.open_traffic(&ctx, source);

        let input = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let painted = std::rc::Rc::new(std::cell::RefCell::new(egui::FullOutput::default()));
        egui::Context::set_immediate_viewport_renderer({
            let input = input.clone();
            let painted = painted.clone();
            move |ctx, mut viewport| {
                let mut raw = egui::RawInput {
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(820.0, 420.0),
                    )),
                    events: input.take(),
                    ..Default::default()
                };
                raw.viewports
                    .insert(viewport.ids.this, egui::ViewportInfo::default());
                let mut output = ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui));
                output.textures_delta.clear();
                *painted.borrow_mut() = output;
            }
        });

        pointer_frame(app, &ctx, vec![]);
        pointer_frame(app, &ctx, vec![]);
        let pos = find(&painted.borrow(), button).unwrap().center();
        input.replace(vec![
            egui::Event::PointerMoved(pos),
            pointer_button(pos, true),
        ]);
        pointer_frame(app, &ctx, vec![]);
        input.replace(vec![pointer_button(pos, false)]);
        pointer_frame(app, &ctx, vec![]);
        let root = pointer_frame(app, &ctx, vec![]);

        assert!(find(&painted.borrow(), heading).is_some());
        assert!(find(&root, heading).is_none());
    }
    #[test]
    fn allowing_a_refused_domain_straight_from_the_traffic_window() {
        let (mut app, _) = app();
        let path = temp_settings("allow");
        app.path = Some(path.clone());
        push(
            &app,
            42,
            51234,
            Category::DnsSuccess,
            "ctest.cdn.nintendo.net",
            "A local",
        );
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // Only the refused row carries the button; the success row none.
        assert_eq!(find_all(&out, "Autoriser").len(), 1);
        click(&mut app, &ctx, find(&out, "Autoriser").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert_eq!(
            app.allowing.as_ref().map(|state| state.text.as_str()),
            Some("example.com"),
            "the dialog opens with the refused name"
        );
        for text in [
            "Autoriser un domaine",
            "Inclure tous les sous-domaines",
            "Enregistrer",
            "Annuler",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        // The prefilled field adds a second painted copy of the name the
        // traffic row already shows.
        assert!(find_all(&out, "example.com").len() >= 2);
        // The checkbox is live: a wildcard pattern hides it again...
        for _ in 0.."example.com".len() {
            backspace(&mut app, &ctx);
        }
        type_text(&mut app, &ctx, "*.x.com");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "*.x.com").is_some());
        assert!(find(&out, "Inclure tous les sous-domaines").is_none());
        // ...and a plain domain brings it back.
        for _ in 0.."*.x.com".len() {
            backspace(&mut app, &ctx);
        }
        type_text(&mut app, &ctx, "example.com");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Inclure tous les sous-domaines").is_some());
        // Cover the subdomains too, then save.
        click(
            &mut app,
            &ctx,
            find(&out, "Inclure tous les sous-domaines")
                .unwrap()
                .center(),
        );
        assert!(app.allowing.as_ref().is_some_and(|state| state.subdomains));
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        assert_eq!(app.allowing, None, "a successful save closes the dialog");
        assert_eq!(app.error, None);
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [DnsRule {
                pattern: "example.com".into(),
                subdomains: true
            }]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved.dns_rules,
            [SavedRule {
                pattern: "example.com".into(),
                subdomains: true
            }]
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Autoriser un domaine").is_none());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn saving_an_existing_allow_rule_again_is_refused_as_a_duplicate() {
        let (mut app, _) = app();
        let path = temp_settings("allow-duplicate");
        app.path = Some(path.clone());
        // The exact rule the dialog would save is already live.
        *app.dns_rules.write().unwrap() = vec![DnsRule {
            pattern: "example.com".into(),
            subdomains: false,
        }];
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        let out = open_allow_dialog(&mut app, &ctx);
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        // The duplicate is reported under the field and the dialog
        // stays open...
        assert_eq!(app.allow_error.as_deref(), Some("Cette règle existe déjà."));
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Cette règle existe déjà.").is_some());
        assert_eq!(
            app.allowing.as_ref().map(|state| state.text.as_str()),
            Some("example.com")
        );
        // ...without adding anything.
        assert_eq!(app.dns_rules.read().unwrap().len(), 1);
        // The subdomains flag is part of the duplicate key: the same
        // pattern with the flag flipped saves fine.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Inclure tous les sous-domaines")
                .unwrap()
                .center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        assert_eq!(app.allowing, None);
        assert_eq!(
            app.allow_error, None,
            "the successful save clears the refusal"
        );
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [
                DnsRule {
                    pattern: "example.com".into(),
                    subdomains: false
                },
                DnsRule {
                    pattern: "example.com".into(),
                    subdomains: true
                },
            ]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.dns_rules.len(), 2);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn an_invalid_allow_pattern_is_refused_and_adds_nothing() {
        let (mut app, _) = app();
        let path = temp_settings("allow-invalid");
        app.path = Some(path.clone());
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        open_allow_dialog(&mut app, &ctx);
        // Type an invalid pattern over the prefilled name.
        for _ in 0.."example.com".len() {
            backspace(&mut app, &ctx);
        }
        type_text(&mut app, &ctx, "a*.b");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "a*.b").is_some());
        assert!(find(&out, "Inclure tous les sous-domaines").is_none());
        click(&mut app, &ctx, find(&out, "Enregistrer").unwrap().center());
        assert_eq!(app.allow_error.as_deref(), Some("Règle DNS invalide."));
        // The dialog stays open with the typed pattern, ready for a
        // fix, and the refusal sits under the field itself.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Autoriser un domaine").is_some());
        assert!(find(&out, "Règle DNS invalide.").is_some());
        assert!(find(&out, "a*.b").is_some());
        // Nothing was added, neither live nor saved: the refused rule
        // never reaches a settings file, which may not exist at all.
        assert!(app.dns_rules.read().unwrap().is_empty());
        let saved = std::fs::read_to_string(&path)
            .map(|text| serde_json::from_str::<Settings>(&text).unwrap())
            .unwrap_or_default();
        assert!(saved.dns_rules.is_empty());
        // Cancel then closes the dialog without saving anything.
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        assert_eq!(app.allowing, None);
        assert!(app.dns_rules.read().unwrap().is_empty());
        // No file was ever written; clean up only if one appeared.
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn cancel_closes_the_allow_dialog_without_saving() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        let out = open_allow_dialog(&mut app, &ctx);
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        assert_eq!(app.allowing, None);
        assert!(app.dns_rules.read().unwrap().is_empty());
        assert_eq!(app.error, None);
    }
    #[test]
    fn add_rule_normalizes_wildcard_rules_to_subdomains_false() {
        let (mut app, _) = app();
        let path = temp_settings("rules-wildcard");
        app.path = Some(path.clone());
        // A wildcard ignores the subdomains flag, so a pattern with a
        // `*` is stored with the flag cleared.
        app.add_rule("*.x.com", true).unwrap();
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [DnsRule {
                pattern: "*.x.com".into(),
                subdomains: false
            }]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved.dns_rules,
            [SavedRule {
                pattern: "*.x.com".into(),
                subdomains: false
            }]
        );
        // The two flag values of the same wildcard match identically,
        // so the duplicate check must treat them as one rule...
        assert_eq!(
            app.add_rule("*.x.com", false).unwrap_err(),
            "Cette règle existe déjà."
        );
        // ...while a plain domain keeps the flag the caller chose.
        app.add_rule("example.org", true).unwrap();
        assert!(app.dns_rules.read().unwrap()[1].subdomains);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn an_unparsable_refused_row_has_no_allow_button() {
        let (mut app, _) = app();
        // A refused row whose name could not be decoded cannot become a
        // rule: the button stays absent.
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "Paquet invalide",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Autoriser").is_none());
        assert_eq!(app.allowing, None);
    }
    /// Clicks the heading-row button that opens the rules dialog and
    /// returns the frame with the dialog painted. `count` is the number
    /// of live rules the button shows.
    fn open_rules_dialog(app: &mut App, ctx: &egui::Context, count: usize) -> egui::FullOutput {
        pointer_frame(app, ctx, vec![]);
        let out = pointer_frame(app, ctx, vec![]);
        let label = if count > 0 {
            format!("Règles DNS · {count}")
        } else {
            "Règles DNS".to_owned()
        };
        click(app, ctx, find(&out, &label).unwrap().center());
        pointer_frame(app, ctx, vec![])
    }
    #[test]
    fn the_heading_button_opens_the_rules_dialog() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The button hides its zero count, beside the add button.
        assert!(find(&out, "Règles DNS").is_some());
        assert!(find(&out, "Règles DNS · 0").is_none());
        assert!(find(&out, "+ Ajouter").is_some());
        let out = open_rules_dialog(&mut app, &ctx, 0);
        assert!(app.rules_open);
        for text in [
            "Règles DNS",
            "Domaines transmis au DNS du PC (0)",
            "Aucune règle : aucun domaine n'est transmis au DNS du PC.",
            "Ajouter une règle",
            "Ajouter",
            "Fermer",
            // The tests' ban list starts empty: the count reflects it.
            "Liste de blocage 90DNS · 0 domaines",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
    }
    #[test]
    fn rules_dialog_lists_every_rule_and_remove_persists_the_shorter_list() {
        let (mut app, _) = app();
        let path = temp_settings("rules-remove");
        app.path = Some(path.clone());
        *app.dns_rules.write().unwrap() = vec![
            DnsRule {
                pattern: "example.org".into(),
                subdomains: true,
            },
            DnsRule {
                pattern: "*.nintendo.net".into(),
                subdomains: false,
            },
        ];
        let ctx = egui::Context::default();
        // The heading shows the count even closed.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Règles DNS · 2").is_some());
        let out = open_rules_dialog(&mut app, &ctx, 2);
        // The rule count sits in the list title...
        assert!(find(&out, "Domaines transmis au DNS du PC (2)").is_some());
        // ...each row shows its pattern, the mark only when the flag is
        // set, so the wildcard row carries none.
        assert!(find(&out, "example.org").is_some());
        assert!(find(&out, "*.nintendo.net").is_some());
        assert_eq!(find_all(&out, "• sous-domaines inclus").len(), 1);
        // The removal cross of the example.org row is painted, not
        // text: it ends the row, right above the Close button's edge.
        let row = find(&out, "example.org").unwrap();
        let close = find(&out, "Fermer").unwrap();
        click(
            &mut app,
            &ctx,
            egui::pos2(close.right() - 2.0, row.center().y),
        );
        // The rule is gone from the live list and the saved file, and
        // the dialog stays open with the remaining rule.
        assert!(app.rules_open);
        assert_eq!(app.error, None);
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [DnsRule {
                pattern: "*.nintendo.net".into(),
                subdomains: false
            }]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved.dns_rules,
            [SavedRule {
                pattern: "*.nintendo.net".into(),
                subdomains: false
            }]
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "example.org").is_none());
        assert!(find(&out, "• sous-domaines inclus").is_none());
        assert!(find(&out, "Domaines transmis au DNS du PC (1)").is_some());
        assert!(find(&out, "*.nintendo.net").is_some());
        // The toast offers to undo: the rule comes back at its place,
        // in the live list and in the saved file. The anchored toast
        // needs one frame to measure its place.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Règle retirée.").is_some());
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        assert_eq!(
            app.dns_rules
                .read()
                .unwrap()
                .iter()
                .map(|rule| rule.pattern.as_str())
                .collect::<Vec<_>>(),
            ["example.org", "*.nintendo.net"]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.dns_rules.len(), 2);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Règle retirée.").is_none());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn dialogs_end_with_their_validation_after_cancel() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        app.add_open = true;
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let cancel = find(&out, "Annuler").unwrap();
        // "Ajouter" also names nothing else while the dialog covers
        // the header button "+ Ajouter".
        let add = find(&out, "Ajouter").unwrap();
        assert!(cancel.right() < add.left());
        app.add_open = false;
        app.confirm_clear = true;
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let cancel = find(&out, "Annuler").unwrap();
        let reset = find(&out, "Réinitialiser").unwrap();
        assert!(cancel.right() < reset.left());
    }
    #[test]
    fn a_counter_reset_can_be_undone_without_losing_newer_traffic() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        push(&app, 20, 4000, Category::DnsRefused, "a.example", "REFUSED");
        push(&app, 20, 4000, Category::DnsSuccess, "b.example", "NOERROR");
        app.confirm_clear = true;
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Réinitialiser").unwrap().center(),
        );
        assert!(app.history.snapshot().is_empty());
        // A line arriving before the undo is kept, after the old ones.
        push(&app, 20, 4000, Category::Http, "/c", "200");
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Compteurs réinitialisés.").is_some());
        click(&mut app, &ctx, find(&out, "Annuler").unwrap().center());
        let targets: Vec<String> = app
            .history
            .snapshot()
            .into_iter()
            .map(|entry| entry.target)
            .collect();
        assert_eq!(targets, ["a.example", "b.example", "/c"]);
        let row = app.history.devices()[0];
        assert_eq!(
            (
                row.counters.dns_refused,
                row.counters.dns_success,
                row.counters.http
            ),
            (1, 1, 1)
        );
    }
    #[test]
    fn adding_a_rule_from_the_rules_dialog_with_no_traffic_persists_it() {
        let (mut app, _) = app();
        let path = temp_settings("rules-preauth");
        app.path = Some(path.clone());
        // Pre-authorization: no traffic entry anywhere, the device
        // table is empty and the dialog is the only way to the rule.
        let ctx = egui::Context::default();
        let out = open_rules_dialog(&mut app, &ctx, 0);
        // The add area starts empty.
        assert!(find(&out, "example.org").is_none());
        type_text(&mut app, &ctx, "example.org");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "example.org").is_some());
        // The checkbox appears for a plain domain and carries the flag.
        click(
            &mut app,
            &ctx,
            find(&out, "Inclure tous les sous-domaines")
                .unwrap()
                .center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Ajouter").unwrap().center());
        assert_eq!(app.error, None);
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [DnsRule {
                pattern: "example.org".into(),
                subdomains: true
            }]
        );
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved.dns_rules,
            [SavedRule {
                pattern: "example.org".into(),
                subdomains: true
            }]
        );
        // A successful add keeps the dialog open, listing the new rule
        // with its subdomain mark, and confirms briefly; the anchored
        // toast needs one frame to measure its place.
        assert!(app.rules_open);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "• sous-domaines inclus").is_some());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Règle ajoutée.").is_some());
        assert!(find(&out, "Ajouter une règle").is_some());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn cancel_closes_the_rules_dialog_without_saving() {
        let (mut app, _) = app();
        let path = temp_settings("rules-cancel");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        open_rules_dialog(&mut app, &ctx, 0);
        // A pattern worth saving, then Cancel instead. The checkbox the
        // plain domain brings up moves the buttons, so find Annuler in
        // the frame that already shows it.
        type_text(&mut app, &ctx, "example.org");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Fermer").unwrap().center());
        assert!(!app.rules_open);
        assert!(app.dns_rules.read().unwrap().is_empty());
        assert_eq!(app.error, None);
        // No file was ever written.
        assert!(!path.exists());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Ajouter une règle").is_none());
        assert!(find(&out, "Fermer").is_none());
        // Reopening starts from an empty add area again.
        let out = open_rules_dialog(&mut app, &ctx, 0);
        assert!(find(&out, "example.org").is_none());
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn the_rules_dialog_checkbox_hides_for_wildcard_patterns() {
        let (mut app, _) = app();
        let path = temp_settings("rules-wildcard-ui");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        open_rules_dialog(&mut app, &ctx, 0);
        // A plain domain shows the checkbox; tick it for the flag.
        type_text(&mut app, &ctx, "example.org");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Inclure tous les sous-domaines")
                .unwrap()
                .center(),
        );
        // A wildcard pattern covers whole labels and ignores the flag,
        // so typing one hides the checkbox again...
        for _ in 0.."example.org".len() {
            backspace(&mut app, &ctx);
        }
        type_text(&mut app, &ctx, "*.x.com");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "*.x.com").is_some());
        assert!(find(&out, "Inclure tous les sous-domaines").is_none());
        // ...and the flag chosen for the plain domain is dead data for
        // the wildcard: saving stores it cleared.
        click(&mut app, &ctx, find(&out, "Ajouter").unwrap().center());
        assert_eq!(app.error, None);
        assert_eq!(
            *app.dns_rules.read().unwrap(),
            [DnsRule {
                pattern: "*.x.com".into(),
                subdomains: false
            }]
        );
        assert!(app.rules_open, "a successful add keeps the dialog open");
        std::fs::remove_file(path).unwrap();
    }
    /// Rectangles outlining a whole window, whatever the theme's
    /// border stroke happens to be.
    fn borders(out: &egui::FullOutput) -> Vec<egui::Rect> {
        fn visit(shape: &egui::epaint::Shape, found: &mut Vec<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Rect(rect)
                    if rect.stroke.width > 0.0
                        && rect.rect.width() > 400.0
                        && rect.rect.height() > 200.0
                        && rect.rect.min.x <= 1.0
                        && rect.rect.min.y <= 1.0 =>
                {
                    found.push(rect.rect);
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| visit(shape, found));
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for shape in &out.shapes {
            visit(&shape.shape, &mut found);
        }
        found
    }
    #[test]
    fn starting_with_an_invalid_field_shows_the_error_under_itself() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        app.answer = "999.1".into();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The main action stays reachable: a click with a bad field
        // explains the problem where it is.
        click(
            &mut app,
            &ctx,
            find(&out, "Démarrer DNS + HTTP").unwrap().center(),
        );
        assert!(app.server.is_none(), "nothing starts with a bad address");
        assert!(app.answer_error.is_some());
        assert!(app.focus_answer);
        assert_eq!(app.error, None, "no banner for a field refusal");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(
                &out,
                "L'IP de ce PC doit être une adresse IPv4 unicast accessible depuis la console."
            )
            .is_some()
        );
        // Fixing the field and clicking again validates the field:
        // the start then succeeds or fails on the ports, but never on
        // the address anymore.
        app.answer = "192.168.50.2".into();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            find(&out, "Démarrer DNS + HTTP").unwrap().center(),
        );
        assert!(app.answer_error.is_none());
        if app.active() {
            drop(app.server.take());
        } else {
            assert!(
                app.error.is_some(),
                "a refused start explains itself in the banner"
            );
        }
    }
    #[test]
    fn the_console_can_be_closed_until_the_next_run() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        fake.set_status(Status::Done { code: 0 });
        fake.set_console(vec![Line {
            stream: Stream::Out,
            text: "leftover output".into(),
        }]);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "leftover output").is_some());
        assert!(find(&out, "Fermer").is_some());
        click(&mut app, &ctx, find(&out, "Fermer").unwrap().center());
        // The output is gone and the panel with it.
        assert!(fake.current() == Status::Done { code: 0 });
        assert!(app.runner.console_lines().is_empty());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "leftover output").is_none());
        assert!(find(&out, "Console").is_none());
    }
    #[test]
    fn the_rules_dialog_shows_the_read_only_block_list() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        let out = open_rules_dialog(&mut app, &ctx, 0);
        // Folded by default, the summary names the live list size.
        assert!(find(&out, "Liste de blocage 90DNS · 0 domaines").is_some());
        assert!(find(&out, "(lecture seule)").is_none());
        click(
            &mut app,
            &ctx,
            find(&out, "Liste de blocage 90DNS · 0 domaines")
                .unwrap()
                .center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "(lecture seule)").is_some());
        assert!(find(&out, "Rechercher").is_some());
    }
    #[test]
    fn the_traffic_window_close_button_closes_it() {
        // Direct harness, immediate class: the painted ✕ must close
        // the window. kittest embeds viewports opened through the app,
        // where pointer events never reach the button, so the window
        // content is driven here the way eframe would.
        let ctx = egui::Context::default();
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(820.0, 420.0),
            )),
            events,
            ..Default::default()
        };
        let mut view = TrafficView::default();
        let mut allow = TrafficAsk::default();
        let mut drive = |ctx_events: Vec<egui::Event>| {
            let mut closed = false;
            let mut out = ctx.run_ui(input(ctx_events), |ui| {
                closed = traffic_ui(
                    ui,
                    egui::ViewportClass::Immediate,
                    Language::Fr,
                    "Trafic",
                    &[],
                    &Hidden::default(),
                    &mut view,
                    &mut allow,
                );
            });
            out.textures_delta.clear();
            closed
        };
        // Two passes settle the layout; the buttons sit at the top
        // right, like the main window's.
        assert!(!drive(vec![]));
        assert!(!drive(vec![]));
        // Click the painted ✕: press, release, closed.
        let close = egui::pos2(802.0, 22.0);
        assert!(!drive(vec![
            egui::Event::PointerMoved(close),
            pointer_button(close, true)
        ]));
        assert!(drive(vec![pointer_button(close, false)]));
    }
    #[test]
    fn the_quick_filters_narrow_the_traffic_window() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            51234,
            Category::DnsSuccess,
            "ctest.cdn.nintendo.net",
            "A local",
        );
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The buttons name what they hold.
        for label in ["Tout · 2", "Refusés · 1", "Succès · 1", "HTTP · 0"] {
            assert!(find(&out, label).is_some(), "Missing: {label}");
        }
        click(&mut app, &ctx, find(&out, "Refusés · 1").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "example.com").is_some());
        assert!(find(&out, "ctest.cdn.nintendo.net").is_none());
        assert!(find(&out, "1 ligne(s)").is_some());
        // Back to everything.
        click(&mut app, &ctx, find(&out, "Tout · 2").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "ctest.cdn.nintendo.net").is_some());
        assert!(find(&out, "2 ligne(s)").is_some());
    }
    #[test]
    fn the_answer_field_offers_the_detected_addresses() {
        let (mut app, _) = app();
        let path = temp_settings("answer-pick");
        app.path = Some(path.clone());
        app.local_ips = vec![("eno1".to_owned(), Ipv4Addr::new(10, 0, 0, 5))];
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The default answer belongs to none of the interfaces: the
        // heads-up shows, with the detected address one click away.
        assert!(
            find(
                &out,
                "Cette adresse n'appartient à aucune interface de ce PC."
            )
            .is_some()
        );
        let use_it = find(&out, "Utiliser 10.0.0.5").unwrap();
        click(&mut app, &ctx, use_it.center());
        assert_eq!(app.answer, "10.0.0.5");
        assert_eq!(app.config.answer, Ipv4Addr::new(10, 0, 0, 5));
        assert!(!app.answer_custom);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(
                &out,
                "Cette adresse n'appartient à aucune interface de ce PC."
            )
            .is_none()
        );
        // The interface the address belongs to is named beside the
        // control.
        assert!(find(&out, "interface « eno1 »").is_some());
        // The dropdown names the interface beside the address, and
        // offers the free-text escape.
        click(
            &mut app,
            &ctx,
            find(&out, "10.0.0.5 — eno1").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Autre…").is_some());
        click(&mut app, &ctx, find(&out, "Autre…").unwrap().center());
        assert!(app.answer_custom);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_prefill_adopts_the_best_detected_address() {
        let local = |name: &str, last: u8| (name.to_owned(), Ipv4Addr::new(192, 168, 1, last));
        let locals = vec![local("eno1", 27), local("wlan0", 42)];
        // A saved address that still exists stays: the user chose it.
        assert_eq!(
            prefill_answer(Ipv4Addr::new(192, 168, 1, 42), &locals),
            Ipv4Addr::new(192, 168, 1, 42)
        );
        // The shipped default or any foreign address is replaced by
        // the best detected one.
        assert_eq!(
            prefill_answer(Ipv4Addr::new(192, 168, 50, 2), &locals),
            crate::locals::best(&locals).unwrap()
        );
        // Nothing detected: the saved address survives untouched.
        assert_eq!(
            prefill_answer(Ipv4Addr::new(192, 168, 50, 2), &[]),
            Ipv4Addr::new(192, 168, 50, 2)
        );
    }
    #[test]
    fn a_refused_start_turns_the_state_line_to_error_until_dismissed() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // Stopped and healthy: no error state.
        assert!(find(&out, "Arrêtés").is_some());
        assert!(find(&out, "Erreur").is_none());
        click(
            &mut app,
            &ctx,
            find(&out, "Démarrer DNS + HTTP").unwrap().center(),
        );
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        if app.active() {
            // The environment could bind the ports: the state simply
            // runs, and stopping it returns to the quiet state.
            drop(app.server.take());
            let out = pointer_frame(&mut app, &ctx, vec![]);
            assert!(find(&out, "Arrêtés").is_some());
            return;
        }
        // The start failed: the state line says so, in red.
        assert!(app.service_failed);
        assert!(find(&out, "Erreur").is_some());

        // Dismissing the message returns the quiet state: the error
        // banner closes with its painted cross.
        close_banner_containing(&mut app, &ctx, &out, "Démarrage impossible");
        assert_eq!(app.error, None);
        assert!(!app.service_failed);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Arrêtés").is_some());
        assert!(find(&out, "Erreur").is_none());
    }
    #[test]
    fn a_listen_refusal_opens_the_advanced_section_with_the_error_visible() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        app.listen = "junk".into();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // Folded and clean: the error cannot show yet, and the label
        // mentions the changed settings.
        assert!(find(&out, "Adresse d'écoute IPv4 invalide.").is_none());
        assert!(find(&out, "Options réseau avancées · modifiées").is_some());
        click(
            &mut app,
            &ctx,
            find(&out, "Démarrer DNS + HTTP").unwrap().center(),
        );
        assert!(app.listen_error.is_some());
        assert!(app.focus_listen, "the refused start must focus the field");
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The section opened by itself: the error sits under the
        // listen field, where the eye already is.
        assert!(find(&out, "Adresse d'écoute IPv4 invalide.").is_some());
        // And the field really holds the focus: typing lands in it.
        type_text(&mut app, &ctx, "0.0.0.0");
        assert_eq!(app.listen, "junk0.0.0.0");
        assert!(!app.focus_listen);
    }
    #[test]
    fn the_empty_state_follows_the_service_state_and_offers_the_assistant() {
        let (mut app, _) = app();
        let network = Config {
            listen: Ipv4Addr::LOCALHOST,
            dns_port: 0,
            http_port: 0,
            ..Config::default()
        };
        app.server = Some(Server::start(network, app.history.clone(), None).unwrap());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // Running services tick the first step, in the success colour.
        assert!(find(&out, "DNS + HTTP démarrés.").is_some());
        assert!(find(&out, "1. Démarrez DNS + HTTP.").is_none());
        // The assistant, not the README, is one click away.
        assert!(find(&out, "Assistant de configuration").is_some());
        assert!(find(&out, "Guide de configuration").is_none());
        // Stopped, the step comes back with its number.
        drop(app.server.take());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "1. Démarrez DNS + HTTP.").is_some());
        assert!(find(&out, "DNS + HTTP démarrés.").is_none());
    }
    const D27: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 27);
    /// The assistant of a PC with one wired interface.
    fn wizard() -> tuto::Wizard {
        tuto::Wizard::new(vec![("eno1".into(), D27)], Some(D27), None)
    }
    /// The settings file as written, raw.
    fn saved_json(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }
    #[test]
    fn a_missing_settings_file_marks_the_setup_pending() {
        // An existing file without the marker never opens the assistant.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.setup_pending);
        let pending = Settings {
            setup_pending: true,
            ..Settings::default()
        };
        let value = serde_json::to_value(&pending).unwrap();
        assert_eq!(value["setup_pending"], true);
        // Cleared, the marker leaves the file.
        let done = serde_json::to_value(Settings::default()).unwrap();
        assert!(done.get("setup_pending").is_none());
        // No file at all: the first launch.
        let path = temp_settings("missing");
        assert!(i18n::load_settings_from(&path).unwrap().setup_pending);
        std::fs::write(&path, r#"{"answer":"192.168.1.27"}"#).unwrap();
        let existing = i18n::load_settings_from(&path).unwrap();
        assert!(!existing.setup_pending);
        assert_eq!(existing.network.answer, D27);
        std::fs::remove_file(&path).unwrap();
    }
    /// The mode page at its tallest (the cable with its warning, the
    /// mode without Internet) in a 960 × 620 window, header included,
    /// does not scroll, in French, English, German, Spanish, Italian and
    /// Portuguese; in the minimum window of 720 × 480 it does, so the
    /// check cannot pass for nothing.
    #[test]
    fn the_mode_page_fits_a_small_window_at_its_tallest() {
        for (language, size, scrolls) in [
            (Language::Fr, [960.0, 620.0], false),
            (Language::En, [960.0, 620.0], false),
            (Language::De, [960.0, 620.0], false),
            (Language::Es, [960.0, 620.0], false),
            (Language::It, [960.0, 620.0], false),
            (Language::Pt, [960.0, 620.0], false),
            (Language::Fr, [720.0, 480.0], true),
        ] {
            let (mut app, _) = app();
            app.language = language;
            app.language_override = Some(language);
            let mut wizard = wizard();
            wizard.page = 1;
            wizard.set_mode(tuto::steps::Mode::Offline);
            wizard.set_link(tuto::steps::Link::Wired);
            app.tuto = Some(wizard);
            let ctx = egui::Context::default();
            crate::ui::theme::apply_appearance(&ctx, crate::ui::theme::ThemeChoice::Dark, 1.0);
            crate::ui::theme::install_fonts(&ctx);
            let mut out = None;
            // Settled: the first frames only measure some widgets.
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::from(size),
                    )),
                    ..Default::default()
                };
                let mut frame = eframe::Frame::_new_kittest();
                let mut output = ctx.run_ui(input, |root| app.ui(root, &mut frame));
                output.textures_delta.clear();
                out = Some(output);
            }
            // The page painted is the cable's mode page, warning included.
            let texts = tuto::texts::Texts::of(language);
            let warning = texts.get("wizard.linkWiredWarning").unwrap();
            assert!(
                find_containing(&out.unwrap(), warning).is_some(),
                "{language:?}"
            );
            assert_eq!(
                app.tuto.as_ref().unwrap().overflows(),
                scrolls,
                "{language:?} at {size:?}"
            );
        }
    }
    #[test]
    fn the_first_launch_opens_the_assistant_instead_of_the_cards() {
        let (mut app, _) = app();
        app.tuto = Some(wizard());
        // A failed start stays visible above a reopened assistant.
        app.error = Some("Démarrage impossible : boom.".into());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Quelle connexion relie ce PC à votre console ?").is_some());
        // The header stays, the cards go.
        assert!(find(&out, "NX2 Station").is_some());
        assert!(find_containing(&out, "Démarrage impossible").is_some());
        assert!(find_containing(&out, "Équipements").is_none());
        assert!(find(&out, "Services").is_none());
        // Closed, the cards come back.
        app.tuto = None;
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find_containing(&out, "Équipements").is_some());
    }
    #[test]
    fn skipping_saves_no_address_and_does_not_come_back() {
        let (mut app, _) = app();
        let path = temp_settings("tuto-skip");
        app.path = Some(path.clone());
        app.setup_pending = true;
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Skip);
        assert!(app.tuto.is_none());
        assert!(!app.setup_pending);
        let saved = saved_json(&path);
        assert!(saved.get("setup_pending").is_none());
        assert_eq!(
            saved["answer"],
            Config::default().answer.to_string(),
            "skipping writes no chosen address"
        );
        assert!(app.error.is_none());
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn finishing_saves_the_address_and_clears_the_marker() {
        let (mut app, _) = app();
        let path = temp_settings("tuto-finish");
        app.path = Some(path.clone());
        app.setup_pending = true;
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Finish {
            answer: D27,
            start: false,
        });
        assert!(app.tuto.is_none());
        assert!(!app.setup_pending);
        assert_eq!(app.config.answer, D27);
        assert_eq!(app.answer, "192.168.1.27");
        let saved = saved_json(&path);
        assert!(saved.get("setup_pending").is_none());
        assert_eq!(saved["answer"], "192.168.1.27");
        // "Terminer" does not start anything.
        assert!(!app.active());
        assert!(app.error.is_none());
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn an_interrupted_first_launch_keeps_the_marker() {
        let (mut app, _) = app();
        let path = temp_settings("tuto-interrupted");
        app.path = Some(path.clone());
        app.setup_pending = true;
        app.tuto = Some(wizard());
        // Another setting is saved while the assistant is open.
        app.theme = crate::ui::theme::ThemeChoice::Dark;
        app.persist().unwrap();
        assert!(i18n::load_settings_from(&path).unwrap().setup_pending);
        std::fs::remove_file(&path).unwrap();
    }
    /// Services started the way the app starts them: the config they
    /// run with is the app's, on throwaway local ports, so a restart
    /// lands on a new port and shows.
    fn serve(app: &mut App) -> SocketAddr {
        app.config = Config {
            listen: Ipv4Addr::LOCALHOST,
            dns_port: 0,
            http_port: 0,
            ..Config::default()
        };
        app.server = Some(Server::start(app.config.clone(), app.history.clone(), None).unwrap());
        app.server.as_ref().unwrap().dns_addr()
    }
    #[test]
    fn finishing_with_a_new_address_restarts_running_services() {
        let (mut app, _) = app();
        let before = serve(&mut app);
        app.tuto = Some(wizard());
        assert_ne!(app.config.answer, D27);
        app.apply_tuto(tuto::Outcome::Finish {
            answer: D27,
            start: false,
        });
        // Never announce one address while serving another.
        assert!(app.active(), "{:?}", app.error);
        assert_eq!(app.config.answer, D27);
        assert_ne!(app.server.as_ref().unwrap().dns_addr(), before);
        drop(app.server.take());
    }
    #[test]
    fn finishing_with_the_same_address_leaves_the_services_alone() {
        let (mut app, _) = app();
        let before = serve(&mut app);
        app.tuto = Some(wizard());
        let served = app.config.answer;
        app.apply_tuto(tuto::Outcome::Finish {
            answer: served,
            start: false,
        });
        assert!(app.tuto.is_none());
        assert!(app.active());
        // A new server would have taken a new port.
        assert_eq!(app.server.as_ref().unwrap().dns_addr(), before);
        drop(app.server.take());
    }
    #[test]
    fn the_open_assistant_follows_the_services_started_and_stopped() {
        let (mut app, _) = app();
        let mut wizard = wizard();
        wizard.page = wizard.pages() - 1;
        app.tuto = Some(wizard);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Démarrer DNS + HTTP").is_some());
        // Started from elsewhere (the tray) while it is open.
        serve(&mut app);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Démarrer DNS + HTTP").is_none());
        drop(app.server.take());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Démarrer DNS + HTTP").is_some());
    }
    #[test]
    fn a_failed_start_closes_the_assistant_and_reports_in_the_main_window() {
        let (mut app, _) = app();
        let path = temp_settings("tuto-failed-start");
        app.path = Some(path.clone());
        app.setup_pending = true;
        app.listen = "300.1.1.1".into();
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Finish {
            answer: D27,
            start: true,
        });
        assert!(app.tuto.is_none());
        assert!(!app.setup_pending);
        assert!(!app.active());
        assert!(app.listen_error.is_some() || app.error.is_some());
        // The address and the end of the assistant are saved anyway.
        let saved = saved_json(&path);
        assert_eq!(saved["answer"], "192.168.1.27");
        assert!(saved.get("setup_pending").is_none());
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn finishing_without_a_settings_folder_reports_an_error() {
        let (mut app, _) = app();
        app.path = None;
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Finish {
            answer: D27,
            start: false,
        });
        assert!(app.tuto.is_none());
        assert!(app.error.is_some());
        let (mut app, _) = self::app();
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Skip);
        assert!(app.error.is_some());
    }
    #[test]
    fn a_failed_save_at_the_end_is_reported_after_the_start() {
        let (mut app, _) = app();
        app.path = None;
        // The start is refused on its field, without an error of its
        // own: the failed save must still show.
        app.listen = "300.1.1.1".into();
        app.tuto = Some(wizard());
        app.apply_tuto(tuto::Outcome::Finish {
            answer: D27,
            start: true,
        });
        assert!(app.listen_error.is_some());
        assert_eq!(
            app.error.as_deref(),
            Some("Répertoire de configuration utilisateur introuvable")
        );
    }
    #[test]
    fn the_settings_link_keeps_an_open_assistant_where_it_is() {
        let (mut app, _) = app();
        let mut wizard = wizard();
        wizard.page = 5;
        app.tuto = Some(wizard);
        app.settings_open = true;
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let link = find(&out, "Assistant de configuration").unwrap().center();
        click(&mut app, &ctx, link);
        assert!(!app.settings_open);
        assert_eq!(app.tuto.as_ref().map(|w| w.page), Some(5));
    }
    #[test]
    fn the_empty_state_and_the_settings_reopen_the_assistant() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let button = find(&out, "Assistant de configuration").unwrap().center();
        click(&mut app, &ctx, button);
        assert!(app.tuto.is_some());

        // From the Settings: the new link closes them and opens it.
        app.tuto = None;
        app.settings_open = true;
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The dialog paints over the empty state: its link is the last.
        let link = *find_all(&out, "Assistant de configuration").last().unwrap();
        click(&mut app, &ctx, link.center());
        assert!(app.tuto.is_some());
        assert!(!app.settings_open);

        // The README link of the Settings is still there and unchanged.
        app.tuto = None;
        app.settings_open = true;
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let guide = find(&out, "Guide de configuration").unwrap().center();
        pointer_frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(guide),
                pointer_button(guide, true),
            ],
        );
        let out = pointer_frame(&mut app, &ctx, vec![pointer_button(guide, false)]);
        let opened = out
            .platform_output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::OpenUrl(url) => Some(url.url.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            opened,
            [format!(
                "{}/src/branch/master/README-FR.md",
                env!("CARGO_PKG_REPOSITORY")
            )]
        );
        assert!(app.tuto.is_none());
    }
    #[test]
    fn a_double_click_on_a_row_opens_its_traffic() {
        let (mut app, _) = app();
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let cell = find(&out, "192.168.1.42").unwrap().center();
        click(&mut app, &ctx, cell);
        click(&mut app, &ctx, cell);
        let device = Source::Device(IpAddr::from(D42));
        assert_eq!(app.traffic.keys().copied().collect::<Vec<_>>(), [device]);
    }
    #[test]
    fn no_hardcoded_colours_outside_the_tests() {
        // Every colour goes through crate::ui::palette or the live
        // visuals, so both themes stay readable. The scanner reads
        // this very file, up to the test module.
        let source = include_str!("app.rs");
        let before_tests = source.split("mod tests {").next().unwrap();
        assert!(
            !before_tests.contains("Color32::from_rgb"),
            "use crate::ui::palette or ui.visuals() instead"
        );
        assert!(
            !before_tests.contains("Color32::GRAY"),
            "use crate::ui::palette or ui.visuals() instead"
        );
    }
    #[test]
    fn a_banned_row_gets_its_own_filter() {
        let (mut app, _) = app();
        push(
            &app,
            42,
            40000,
            Category::DnsRefused,
            "example.com",
            "REFUSED",
        );
        app.history.push(Entry::device(
            SocketAddr::from(([192, 168, 1, 42], 5353)),
            Category::Banned,
            "DNS UDP",
            "nintendo.com",
            "A",
            "Banni",
        ));
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Device(IpAddr::from(D42)));
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The banned filter appears once it holds something.
        assert!(find(&out, "Bannis · 1").is_some());
        click(&mut app, &ctx, find(&out, "Bannis · 1").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "nintendo.com").is_some());
        assert!(find(&out, "Banni").is_some());
        assert!(find(&out, "example.com").is_none());
        assert!(find(&out, "1 ligne(s)").is_some());
    }
    #[test]
    fn ctrl_w_closes_a_traffic_window() {
        // The keyboard way out, driven like eframe would.
        let ctx = egui::Context::default();
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(820.0, 420.0),
            )),
            events,
            ..Default::default()
        };
        let mut view = TrafficView::default();
        let mut allow = TrafficAsk::default();
        let mut drive = |events: Vec<egui::Event>| {
            let mut closed = false;
            let mut out = ctx.run_ui(input(events), |ui| {
                closed = traffic_ui(
                    ui,
                    egui::ViewportClass::Immediate,
                    Language::Fr,
                    "Trafic",
                    &[],
                    &Hidden::default(),
                    &mut view,
                    &mut allow,
                );
            });
            out.textures_delta.clear();
            closed
        };
        assert!(!drive(vec![]));
        // The backend reports the modifier state before the key, like
        // winit does.
        assert!(drive(vec![
            egui::Event::ModifiersChanged(egui::Modifiers {
                command: true,
                ..Default::default()
            }),
            egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers {
                    command: true,
                    ..Default::default()
                },
            },
        ]));
    }
    #[test]
    fn main_window_has_a_visible_border() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 650.0));
        assert_eq!(borders(&out), [screen]);
    }
    #[test]
    fn traffic_row_actions_fit_at_default_and_minimum_widths() {
        let entries = [Entry::device(
            SocketAddr::from(([192, 168, 1, 252], 39944)),
            Category::DnsRefused,
            "DNS UDP",
            "a-very-long-domain-name-for-the-traffic-table.example.com",
            "A",
            "REFUSED",
        )];
        let ctx = egui::Context::default();
        let mut view = TrafficView::default();
        let mut ask = TrafficAsk::default();
        let mut frame = |width| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 420.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                traffic_ui(
                    ui,
                    egui::ViewportClass::Immediate,
                    Language::Fr,
                    "Trafic",
                    &entries,
                    &Hidden::default(),
                    &mut view,
                    &mut ask,
                );
            });
            out.textures_delta.clear();
            out
        };
        for width in [820.0, 480.0, 820.0] {
            frame(width);
            let out = frame(width);
            let allow = find(&out, "Autoriser").expect("visible Allow button");
            assert!(
                allow.right() + 22.0 <= width,
                "row actions overflow at {width}"
            );
        }
    }
    #[test]
    fn native_traffic_window_has_a_visible_border() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 420.0));
        let frame = |class: egui::ViewportClass| {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut view = TrafficView::default();
            let mut allow = TrafficAsk::default();
            let mut out = ctx.run_ui(input, |ui| {
                traffic_ui(
                    ui,
                    class,
                    Language::Fr,
                    "Trafic",
                    &[],
                    &Hidden::default(),
                    &mut view,
                    &mut allow,
                );
            });
            out.textures_delta.clear();
            out
        };
        assert_eq!(borders(&frame(egui::ViewportClass::Immediate)), [screen]);
        // Embedded in the main window, egui's own window frame outlines it.
        assert!(borders(&frame(egui::ViewportClass::EmbeddedWindow)).is_empty());
    }
    /// Leaves the pointer still over `pos` long enough for a tooltip to show.
    fn hover(app: &mut App, ctx: &egui::Context, pos: egui::Pos2) -> egui::FullOutput {
        let mut out = pointer_frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        for _ in 0..90 {
            out = pointer_frame(app, ctx, vec![]);
        }
        out
    }
    #[test]
    fn hovering_an_ip_shows_its_mac_or_says_it_is_unknown() {
        let (mut app, _) = app();
        app.neighbors = Neighbors::fixed(BTreeMap::from([(D42, "98:b6:e9:01:02:03".into())]));
        push(&app, 42, 1000, Category::Http, "x", "y");
        push(&app, 57, 1000, Category::Http, "x", "y");
        app.history.push(Entry::server("DNS UDP", "boom"));
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let rows = pointer_frame(&mut app, &ctx, vec![]);
        let over = |text: &str| find(&rows, text).unwrap().center();
        let known = "MAC : 98:b6:e9:01:02:03";
        let unknown = "Adresse MAC inconnue";
        let out = hover(&mut app, &ctx, over("192.168.1.42"));
        assert!(find(&out, known).is_some());
        assert!(find(&out, unknown).is_none());
        let out = hover(&mut app, &ctx, over("192.168.1.57"));
        assert!(find(&out, unknown).is_some());
        assert!(find(&out, known).is_none());
        let out = hover(&mut app, &ctx, over("serveur"));
        assert!(find(&out, unknown).is_none());
        assert!(find(&out, known).is_none());
    }
    #[test]
    fn a_missing_tray_keeps_traffic_windows_open() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        app.open_traffic(&ctx, Source::Server);
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.hide(ctx));
        assert_eq!(app.traffic.len(), 1);
    }
    /// Opens the Scripts menu on the single device row and returns the frame.
    fn open_scripts_menu(app: &mut App, ctx: &egui::Context) -> egui::FullOutput {
        pointer_frame(app, ctx, vec![]);
        let out = pointer_frame(app, ctx, vec![]);
        click(app, ctx, find(&out, "Scripts").unwrap().center());
        pointer_frame(app, ctx, vec![])
    }
    #[test]
    fn scripts_menu_lists_only_the_visible_scripts() {
        let (mut app, _) = fake_app(Arc::new(FakeRunner::default()));
        app.scripts = vec![
            mk_script("VisibleScript", "https://x/visible", true),
            mk_script("HiddenScript", "https://x/hidden", false),
        ];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        assert!(find(&out, "VisibleScript").is_some());
        assert!(find(&out, "HiddenScript").is_none());
    }
    #[test]
    fn scripts_menu_lists_one_entry_per_command() {
        let (mut app, _) = fake_app(Arc::new(FakeRunner::default()));
        app.scripts = vec![
            mk_commands_script("Sauvegarde", "https://x/save"),
            mk_script("VisibleScript", "https://x/visible", true),
        ];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        // Every visible command is one entry, labelled by script_label:
        // "Script - Command" for a named one, the plain name for a flat
        // script, exactly as before.
        assert!(find(&out, "Sauvegarde - Permanant").is_some());
        assert!(find(&out, "Sauvegarde - Temporaire").is_some());
        assert!(find(&out, "VisibleScript").is_some());
        assert!(
            find(&out, "Sauvegarde").is_none(),
            "the bare script name no longer has an entry of its own"
        );
        // One "Update and run" per command, on that command's own row.
        let mut updates = find_all(&out, "Mettre à jour et lancer");
        updates.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(updates.len(), 3, "one Update and run per command");
        for (label, update) in [
            ("Sauvegarde - Permanant", &updates[0]),
            ("Sauvegarde - Temporaire", &updates[1]),
            ("VisibleScript", &updates[2]),
        ] {
            let row = find(&out, label).unwrap();
            assert!(
                (row.center().y - update.center().y).abs() < 1.0,
                "{label} must share its row with its Update and run"
            );
        }
    }
    #[test]
    fn selecting_a_script_confirms_then_launches_and_remembers_the_source() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        let path = temp_settings("scripts");
        app.path = Some(path.clone());
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "VisibleScript").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The confirmation names the script by its label - the plain
        // name for a flat script - and warns about third-party code.
        assert!(find(&out, "Exécuter du code tiers ?").is_some());
        assert!(find(&out, "VisibleScript").is_some());
        assert!(find(&out, "https://x/visible").is_some());
        assert!(app.pending_run.is_some());
        assert!(fake.launched().is_empty(), "nothing launches before Run");
        click(&mut app, &ctx, find(&out, "Lancer").unwrap().center());
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0].0.name, "VisibleScript");
        assert_eq!(
            launched[0].1, None,
            "a flat script launches its implicit command"
        );
        assert_eq!(launched[0].2, D42);
        assert!(!launched[0].3, "plain Run must not request an update");
        assert!(app.pending_run.is_none());
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.confirmed_sources, ["https://x/visible"]);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn clicking_a_named_command_launches_that_command() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_commands_script("Sauvegarde", "https://x/save")];
        // Trusted source, so the launch needs no confirmation dialog.
        app.confirmed_sources = vec!["https://x/save".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "Sauvegarde - Permanant").unwrap().center(),
        );
        pointer_frame(&mut app, &ctx, vec![]);
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0].0.name, "Sauvegarde");
        assert_eq!(launched[0].1.as_deref(), Some("Permanant"));
        assert_eq!(launched[0].2, D42);
        assert!(!launched[0].3, "plain Run must not request an update");
    }
    #[test]
    fn the_update_action_of_a_named_command_launches_that_command() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_commands_script("Sauvegarde", "https://x/save")];
        // Trusted source, so the launch needs no confirmation dialog.
        app.confirmed_sources = vec!["https://x/save".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        // The first "Update and run" belongs to Permanant, the first row.
        let mut updates = find_all(&out, "Mettre à jour et lancer");
        updates.sort_by(|a, b| a.top().total_cmp(&b.top()));
        click(&mut app, &ctx, updates[0].center());
        pointer_frame(&mut app, &ctx, vec![]);
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0].1.as_deref(), Some("Permanant"));
        assert!(launched[0].3, "Update and run must request an update");
    }
    #[test]
    fn confirming_a_named_command_shows_its_label_and_launches_it() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_commands_script("Sauvegarde", "https://x/save")];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "Sauvegarde - Temporaire").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The confirmation names the chosen command by its label, above
        // the same warning sentence and source as before.
        assert!(find(&out, "Sauvegarde - Temporaire").is_some());
        assert!(find(&out, "Exécuter du code tiers ?").is_some());
        assert!(find(
            &out,
            "Ce script va télécharger et exécuter du code tiers sur cet ordinateur, avec vos droits. Source :"
        )
        .is_some());
        assert!(find(&out, "https://x/save").is_some());
        assert!(fake.launched().is_empty(), "nothing launches before Run");
        click(&mut app, &ctx, find(&out, "Lancer").unwrap().center());
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0].1.as_deref(), Some("Temporaire"));
        assert_eq!(launched[0].2, D42);
        assert!(app.pending_run.is_none());
    }
    #[test]
    fn an_already_confirmed_source_launches_without_the_dialog() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        app.confirmed_sources = vec!["https://x/visible".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "VisibleScript").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(&out, "Exécuter du code tiers ?").is_none(),
            "a trusted source skips the confirmation"
        );
        assert!(app.pending_run.is_none());
        assert_eq!(fake.launched().len(), 1);
        assert_eq!(fake.launched()[0].2, D42);
        assert!(
            !fake.launched()[0].3,
            "plain Run must not request an update"
        );
    }
    #[test]
    fn the_update_action_launches_with_update_true() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        // Trusted source, so no confirmation dialog stands in the way.
        app.confirmed_sources = vec!["https://x/visible".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "Mettre à jour et lancer").unwrap().center(),
        );
        pointer_frame(&mut app, &ctx, vec![]);
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert_eq!(launched[0].0.name, "VisibleScript");
        assert!(launched[0].3, "Update and run must request an update");
    }
    #[test]
    fn toggling_the_private_runtime_checkbox_persists_and_reaches_launch() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        let path = temp_settings("standalone");
        app.path = Some(path.clone());
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        // Trusted source, so the run launches without the confirmation dialog.
        app.confirmed_sources = vec!["https://x/visible".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let label = "Toujours télécharger des runtimes dédiés (ignorer Node.js / Python installés)";

        // The toggle starts off (reuse a compatible system runtime) and
        // lives in the settings window now.
        assert!(!app.force_standalone);
        pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, GEAR);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, label).unwrap().center());
        pointer_frame(&mut app, &ctx, vec![]);

        // Toggling flips the flag and persists it immediately.
        assert!(app.force_standalone, "the checkbox must flip the flag");
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.force_standalone, "the flag must be persisted");

        // The settings window still covers the table: close it before
        // the launch.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, find(&out, "Fermer").unwrap().center());
        // A launch now carries the forced-standalone flag through to the runner.
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "VisibleScript").unwrap().center(),
        );
        pointer_frame(&mut app, &ctx, vec![]);
        let launched = fake.launched();
        assert_eq!(launched.len(), 1);
        assert!(launched[0].4, "launch must receive force_standalone = true");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn the_override_field_persists_valid_values_and_refuses_garbage() {
        let (mut app, _) = app();
        let path = temp_settings("override");
        app.path = Some(path.clone());
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        // The field lives in the folded advanced options of the
        // Services card; its hint names what empty means.
        click(
            &mut app,
            &ctx,
            find(&out, "Options réseau avancées").unwrap().center(),
        );
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let hint = find(&out, "Automatique (DNS du PC)").unwrap();
        click(&mut app, &ctx, hint.center());
        type_text(&mut app, &ctx, "192.168.1.1");
        // A valid value is shared with the relay client and saved at
        // once, without any error banner.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "192.168.1.1").is_some());
        assert_eq!(app.error, None);
        assert_eq!(*app.upstream_override.lock().unwrap(), "192.168.1.1");
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.upstream_override, "192.168.1.1");
        // Garbage is not committed - the editor works on its own
        // buffer - and no banner appears per keystroke: the error
        // only shows under the field, once the focus leaves it.
        type_text(&mut app, &ctx, "nope");
        assert_eq!(app.error, None, "no banner while typing");
        assert_eq!(app.upstream_error, None, "no field error while typing");
        assert_eq!(
            *app.upstream_override.lock().unwrap(),
            "192.168.1.1",
            "refused text must never become the live override"
        );
        // An unrelated save while the junk still sits in the editor
        // must not write it to the file either.
        let _ = app.persist();
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.upstream_override, "192.168.1.1");
        // Leaving the field explains the refusal under itself: Tab
        // hands the focus over, like clicking another field would.
        pointer_frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
        // The traversal applies on the next pass.
        pointer_frame(&mut app, &ctx, vec![]);
        assert!(app.upstream_error.is_some());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Adresse DNS amont invalide.").is_some());
        // The refused text stays in the editor for the user to fix.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "192.168.1.1nope").is_some());
        // Fixing it clears the error and saves the fixed value: click
        // past the end of the field to put the cursor after the text,
        // then remove the junk.
        let field = find(&out, "192.168.1.1nope").unwrap();
        click(
            &mut app,
            &ctx,
            egui::pos2(field.right() + 10.0, field.center().y),
        );
        for _ in 0.."nope".len() {
            backspace(&mut app, &ctx);
        }
        assert_eq!(app.upstream_error, None);
        // Clearing the field returns to automatic discovery and saves.
        // Click past the last character, not the middle of the text, so
        // the cursor lands after it and Backspace deletes the whole
        // string one character at a time.
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let field = find(&out, "192.168.1.1").unwrap();
        let end = egui::pos2(field.right() + 10.0, field.center().y);
        click(&mut app, &ctx, end);
        for _ in 0.."192.168.1.1".len() {
            backspace(&mut app, &ctx);
        }
        assert_eq!(app.error, None);
        assert_eq!(*app.upstream_override.lock().unwrap(), "");
        let saved: Settings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.upstream_override, "");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_run_without_a_data_dir_is_refused_with_a_clear_error() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.data_dir = None;
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        app.confirmed_sources = vec!["https://x/visible".into()];
        push(&app, 42, 1000, Category::Http, "x", "y");
        let ctx = egui::Context::default();
        let out = open_scripts_menu(&mut app, &ctx);
        click(
            &mut app,
            &ctx,
            find(&out, "VisibleScript").unwrap().center(),
        );
        pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            fake.launched().is_empty(),
            "nothing runs without a data dir"
        );
        assert_eq!(
            app.error.as_deref(),
            Some("Répertoire de données introuvable.")
        );
    }
    #[test]
    fn quitting_stops_an_active_run_before_closing() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        fake.set_status(Status::Running {
            script: "VisibleScript".into(),
            ip: D42,
        });
        assert!(app.runner.active());
        let ctx = egui::Context::default();
        app.quit(&ctx);
        assert_eq!(fake.stop_count(), 1, "Quit must stop the active run");
        assert!(!app.runner.active());
        assert!(app.quitting);
    }
    #[test]
    fn a_running_script_shows_its_console_and_disables_the_scripts_menu() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        app.scripts = vec![mk_script("VisibleScript", "https://x/visible", true)];
        push(&app, 42, 1000, Category::Http, "x", "y");
        fake.set_status(Status::Running {
            script: "VisibleScript".into(),
            ip: D42,
        });
        fake.set_console(vec![
            Line {
                stream: Stream::Out,
                text: "hello world".into(),
            },
            Line {
                stream: Stream::Err,
                text: "a warning".into(),
            },
        ]);
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Console").is_some());
        assert!(find(&out, "VisibleScript (192.168.1.42)").is_some());
        assert!(find(&out, "hello world").is_some());
        assert!(find(&out, "a warning").is_some());
        assert!(find(&out, "Arrêter").is_some());
        // The console detail is not the bare script name, so an open menu would
        // be the only source of exactly "VisibleScript".
        assert!(find(&out, "VisibleScript").is_none());
        click(&mut app, &ctx, find(&out, "Scripts").unwrap().center());
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(
            find(&out, "VisibleScript").is_none(),
            "a disabled Scripts menu must not open while a run is active"
        );
        click(&mut app, &ctx, find(&out, "Arrêter").unwrap().center());
        assert_eq!(fake.stop_count(), 1);
    }
    #[test]
    fn a_waiting_gate_prompts_and_continue_confirms() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        fake.set_status(Status::Waiting {
            message: "Wait for \"You just Civ Sevened\"".into(),
            token: 41,
            page: None,
        });
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        assert!(find(&out, "Wait for \"You just Civ Sevened\"").is_some());
        assert!(find(&out, "Continuer").is_some());
        assert!(app.runner.active());
        click(&mut app, &ctx, find(&out, "Continuer").unwrap().center());
        assert_eq!(fake.confirm_count(), 1);
        assert_eq!(fake.confirm_tokens(), vec![41]);
    }
    #[test]
    fn a_waiting_page_renders_blocks_and_links_and_continue_confirms() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        let page = "## Prepare the SD card\n\n- Insert the card\n\nRead [the preparation guide](https://example.com/prepare).";
        fake.set_status(Status::Waiting {
            message: "SD card preparation".into(),
            token: 41,
            page: Some(page.into()),
        });
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        for text in [
            "Prepare the SD card",
            "Insert the card",
            "the preparation guide",
        ] {
            assert!(find(&out, text).is_some(), "Missing: {text}");
        }
        assert!(find(&out, page).is_none(), "Raw markdown must not render");
        assert!(find(&out, "[the preparation guide](https://example.com/prepare)").is_none());
        click(&mut app, &ctx, find(&out, "Continuer").unwrap().center());
        assert_eq!(fake.confirm_count(), 1);
        assert_eq!(fake.confirm_tokens(), vec![41]);
    }
    #[test]
    fn stopping_from_the_waiting_modal_stops_the_run() {
        let fake = Arc::new(FakeRunner::default());
        let (mut app, _) = fake_app(fake.clone());
        fake.set_status(Status::Waiting {
            message: "Wait for \"You just Civ Sevened\"".into(),
            token: 41,
            page: None,
        });
        let ctx = egui::Context::default();
        pointer_frame(&mut app, &ctx, vec![]);
        let out = pointer_frame(&mut app, &ctx, vec![]);
        let stops = find_all(&out, "Arrêter");
        assert_eq!(stops.len(), 2);
        click(&mut app, &ctx, stops.last().unwrap().center());
        assert_eq!(fake.stop_count(), 1);
    }
}
