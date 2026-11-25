use nx2_station::config::Config;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The interface's languages, one file of `lang/` each. The code
/// names a text by its English wording and every file, English
/// included, says how it reads. English is what shows for anything a
/// file does not translate, and for a system language that is none of
/// these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Fr,
    Es,
    De,
    It,
    Pt,
    Id,
    Zh,
    Hi,
    Bn,
    Ar,
    Ur,
}
impl Language {
    /// Every language, in the order the dropdown lists them.
    pub const ALL: [Self; 12] = [
        Self::En,
        Self::Fr,
        Self::Es,
        Self::De,
        Self::It,
        Self::Pt,
        Self::Id,
        Self::Zh,
        Self::Hi,
        Self::Bn,
        Self::Ar,
        Self::Ur,
    ];
    /// The ISO 639-1 code: the settings value and the file name.
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::De => "de",
            Self::It => "it",
            Self::Pt => "pt",
            Self::Id => "id",
            Self::Zh => "zh",
            Self::Hi => "hi",
            Self::Bn => "bn",
            Self::Ar => "ar",
            Self::Ur => "ur",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| language.code().eq_ignore_ascii_case(code))
    }
    /// The language's own name for itself, so anyone finds theirs
    /// whatever the interface currently speaks.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Fr => "Français",
            Self::Es => "Español",
            Self::De => "Deutsch",
            Self::It => "Italiano",
            Self::Pt => "Português",
            Self::Id => "Bahasa Indonesia",
            Self::Zh => "中文",
            Self::Hi => "हिन्दी",
            Self::Bn => "বাংলা",
            Self::Ar => "العربية",
            Self::Ur => "اردو",
        }
    }
    /// Written right to left.
    pub fn rtl(self) -> bool {
        matches!(self, Self::Ar | Self::Ur)
    }
    /// The language of a locale name such as `pt_BR.UTF-8` or `zh-CN`;
    /// English for anything else.
    pub fn from_locale(locale: &str) -> Self {
        match locale.trim().split(['-', '_', '.', '@']).next() {
            // The pre-1989 code some systems still report for Indonesian.
            Some(code) if code.eq_ignore_ascii_case("in") => Self::Id,
            Some(code) => Self::from_code(code).unwrap_or(Self::En),
            None => Self::En,
        }
    }
    #[cfg(any(test, target_os = "linux", target_os = "macos"))]
    pub fn from_sources(all: Option<&str>, messages: Option<&str>, lang: Option<&str>) -> Self {
        [all, messages, lang]
            .into_iter()
            .flatten()
            .find(|s| !s.trim().is_empty())
            .map(Self::from_locale)
            .unwrap_or(Self::En)
    }
    /// The text in this language. `key` is the text's English wording,
    /// which every file of `lang/` maps to its own, `lang/en.json`
    /// included; two different texts that English words alike carry a
    /// context before a bar (`filter|Refused`). A text a file lacks
    /// shows as the English file has it, and failing that as the key
    /// without its context.
    pub fn text(self, key: &str) -> &str {
        let found = |language: Self| {
            language
                .table()
                .get(key)
                .map(String::as_str)
                .filter(|text| !text.is_empty())
        };
        found(self)
            .or_else(|| found(Self::En))
            .unwrap_or_else(|| key.rsplit('|').next().unwrap_or(key))
    }
    /// The language file, parsed on first use and kept for good.
    fn table(self) -> &'static std::collections::HashMap<String, String> {
        static TABLES: [std::sync::OnceLock<std::collections::HashMap<String, String>>; 12] =
            [const { std::sync::OnceLock::new() }; 12];
        let index = Self::ALL
            .iter()
            .position(|language| *language == self)
            .unwrap_or(0);
        TABLES[index].get_or_init(|| {
            // A file that does not parse leaves the language in
            // English; the tests make sure none ships that way.
            let mut table: std::collections::HashMap<String, String> =
                serde_json::from_str(self.file()).unwrap_or_default();
            if self.rtl() && DISPLAY_ORDER.load(std::sync::atomic::Ordering::Relaxed) {
                for text in table.values_mut() {
                    *text = visual_order(text);
                }
            }
            table
        })
    }
    /// The language file, embedded at build time:
    /// `{ "English wording": "this language's wording" }`.
    pub fn file(self) -> &'static str {
        match self {
            Self::En => include_str!("../lang/en.json"),
            Self::Fr => include_str!("../lang/fr.json"),
            Self::Es => include_str!("../lang/es.json"),
            Self::De => include_str!("../lang/de.json"),
            Self::It => include_str!("../lang/it.json"),
            Self::Pt => include_str!("../lang/pt.json"),
            Self::Id => include_str!("../lang/id.json"),
            Self::Zh => include_str!("../lang/zh.json"),
            Self::Hi => include_str!("../lang/hi.json"),
            Self::Bn => include_str!("../lang/bn.json"),
            Self::Ar => include_str!("../lang/ar.json"),
            Self::Ur => include_str!("../lang/ur.json"),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub network: Config,
    #[serde(
        default,
        deserialize_with = "read_language",
        skip_serializing_if = "Option::is_none"
    )]
    pub language: Option<Language>,
    #[serde(
        default,
        deserialize_with = "read_devices",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub devices: Vec<SavedDevice>,
    /// Script source URLs the user has confirmed, so the run warning for a
    /// source is shown once and not on every launch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed_sources: Vec<String>,
    /// Always provision the private, downloaded runtime for a script, instead of
    /// reusing a compatible system runtime (the default) when one is present.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub force_standalone: bool,
    /// DNS names allowed through to the real upstream resolver.
    #[serde(
        default,
        deserialize_with = "read_rules",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub dns_rules: Vec<SavedRule>,
    /// Manual upstream DNS server; empty means the system's own resolvers.
    #[serde(default)]
    pub upstream_override: String,
    /// ETag of the last fetched 90DNS ban list; empty means none is
    /// stored, so the next startup fetches unconditionally.
    #[serde(default)]
    pub banned_etag: String,
    /// Theme preference; the default follows the desktop's.
    #[serde(default)]
    pub theme: crate::ui::theme::ThemeChoice,
    /// Interface zoom factor chosen in Settings; the Ctrl +/- shortcuts
    /// change it too and their result is persisted back.
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    /// Whether the one-time "still running in the notification area"
    /// hint has been shown after the first hide.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_hinted: bool,
    /// What the window's close button does while the services run,
    /// once the user ticked "don't ask again"; absent, it asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_action: Option<CloseAction>,
    /// Domains the user hid from the traffic windows.
    #[serde(
        default,
        deserialize_with = "read_rules",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hidden_domains: Vec<SavedRule>,
    /// Show the traffic of the 90DNS block list too; hidden by
    /// default, it is noise the user can do nothing about.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_banned_traffic: bool,
    /// The setup assistant is still to be done: set when the settings
    /// file is missing, cleared once it is finished or skipped. A file
    /// written meanwhile (language, theme) keeps it, and a file
    /// without it never opens the assistant.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setup_pending: bool,
}
/// The remembered answer to "hide or quit?".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    /// Hide the window; the services keep running.
    Hide,
    /// Stop the services and leave.
    Quit,
}
fn default_zoom() -> f32 {
    1.0
}
/// The settings of an empty file: a missing or unreadable one starts
/// at normal size, not at the derived zoom of 0.
impl Default for Settings {
    fn default() -> Self {
        Self {
            network: Config::default(),
            language: None,
            devices: Vec::new(),
            confirmed_sources: Vec::new(),
            force_standalone: false,
            dns_rules: Vec::new(),
            upstream_override: String::new(),
            banned_etag: String::new(),
            theme: crate::ui::theme::ThemeChoice::default(),
            zoom: default_zoom(),
            hide_hinted: false,
            close_action: None,
            hidden_domains: Vec::new(),
            show_banned_traffic: false,
            setup_pending: false,
        }
    }
}
/// A device remembered across sessions because the user added or named it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDevice {
    pub ip: std::net::Ipv4Addr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
}
/// A DNS forwarding rule remembered across sessions: names matching the
/// pattern are relayed to the real upstream resolver.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRule {
    pub pattern: String,
    #[serde(default)]
    pub subdomains: bool,
}
pub fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("org", "NX2Station", "NX2Station")
        .map(|d| d.config_dir().join("settings.json"))
}
/// Optional `scripts.yaml`, kept next to `settings.json` in the config dir.
pub fn scripts_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("org", "NX2Station", "NX2Station")
        .map(|d| d.config_dir().join("scripts.yaml"))
}
/// `scripts.yaml` next to the running executable, when its path is known. This
/// lets a portable install ship its scripts beside the binary.
pub fn exe_scripts_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|dir| dir.join("scripts.yaml"))
}
/// Choose which `scripts.yaml` to load: the one next to the executable takes
/// precedence when it exists, otherwise the config-dir one (which may itself be
/// absent, meaning no scripts). Pure, so it is tested without the real
/// filesystem or executable path.
pub fn select_scripts_path(
    exe_candidate: Option<PathBuf>,
    config_candidate: Option<PathBuf>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    match exe_candidate {
        Some(path) if exists(&path) => Some(path),
        _ => config_candidate,
    }
}
/// The `scripts.yaml` the app should load: beside the executable first, then the
/// config dir.
pub fn resolve_scripts_path() -> Option<PathBuf> {
    select_scripts_path(exe_scripts_path(), scripts_path(), |path| path.exists())
}
/// Private per-user data directory where runtimes and project trees are cached.
pub fn data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("org", "NX2Station", "NX2Station")
        .map(|d| d.data_dir().to_path_buf())
}

fn read_language<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Language>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.and_then(|value| Language::from_code(&value)))
}
// A hand-edited device list must not make the whole file unreadable: the
// fallback to default settings would then be saved over the network settings.
fn read_devices<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SavedDevice>, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Array(entries) => entries
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
        _ => Vec::new(),
    })
}
// The same leniency for a hand-edited rule list: a malformed entry is
// dropped rather than failing the whole settings parse, and a non-array
// is read as empty.
fn read_rules<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SavedRule>, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Array(entries) => entries
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
        _ => Vec::new(),
    })
}
pub fn system_language() -> Language {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // SAFETY: this Windows query takes no pointers and returns a LANGID.
        let id = unsafe { GetUserDefaultUILanguage() };
        // The primary language of the LANGID.
        Language::from_locale(match id & 0x03ff {
            0x0c => "fr",
            0x0a => "es",
            0x07 => "de",
            0x10 => "it",
            0x16 => "pt",
            0x21 => "id",
            0x04 => "zh",
            0x39 => "hi",
            0x45 => "bn",
            0x01 => "ar",
            0x20 => "ur",
            _ => "en",
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        if let Some(language) = macos_language() {
            return language;
        }
        let all = std::env::var("LC_ALL").ok();
        let messages = std::env::var("LC_MESSAGES").ok();
        let lang = std::env::var("LANG").ok();
        Language::from_sources(all.as_deref(), messages.as_deref(), lang.as_deref())
    }
}
#[cfg(target_os = "macos")]
fn macos_language() -> Option<Language> {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> *const c_void;
        fn CFArrayGetCount(array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
        fn CFStringGetCString(
            string: *const c_void,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(object: *const c_void);
    }
    // SAFETY: the Copy function returns an owned CFArray of CFStrings. We only
    // borrow its first string, check conversion success and release the array
    // exactly once before returning. UTF-8 encoding is kCFStringEncodingUTF8.
    unsafe {
        let languages = CFLocaleCopyPreferredLanguages();
        if languages.is_null() {
            return None;
        }
        let result = if CFArrayGetCount(languages) > 0 {
            let first = CFArrayGetValueAtIndex(languages, 0);
            let mut buffer = [0u8; 256];
            if !first.is_null()
                && CFStringGetCString(
                    first,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as isize,
                    0x08000100,
                ) != 0
            {
                CStr::from_ptr(buffer.as_ptr().cast())
                    .to_str()
                    .ok()
                    .map(Language::from_locale)
            } else {
                None
            }
        } else {
            None
        };
        CFRelease(languages);
        result
    }
}
pub fn load_settings() -> Result<Settings, String> {
    // Without a settings folder nothing could be saved, the end of the
    // assistant included: it is not offered on every launch.
    match config_path() {
        Some(path) => load_settings_from(&path),
        None => Ok(Settings::default()),
    }
}
/// The settings saved at `path`; none there is a first launch, which
/// the setup assistant awaits.
pub fn load_settings_from(path: &Path) -> Result<Settings, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Settings {
                setup_pending: true,
                ..Settings::default()
            });
        }
        Err(e) => return Err(format!("Lecture des paramètres : {e}")),
    };
    serde_json::from_str(&text).map_err(|e| format!("Paramètres illisibles : {e}"))
}
pub fn initial_language() -> Language {
    load_settings()
        .ok()
        .and_then(|s| s.language)
        .unwrap_or_else(system_language)
}
impl Language {
    pub fn history_target(self, target: &str) -> &str {
        if target == "Paquet invalide" {
            self.text("Invalid packet")
        } else {
            target
        }
    }
    // Keep internal diagnostic strings stable; translate them when displayed so
    // switching language also updates an error or history entry already shown.
    pub fn message(self, source: &str) -> String {
        // The diagnostics are produced in French, as stable internal
        // wordings; what shows is each fragment's text in the language.
        let mut result = source.to_owned();
        for (french, key) in ERROR_TEXT {
            if result.contains(french) {
                result = result.replace(french, self.text(key));
            }
        }
        match result.as_str() {
            "serveur" => self.text("server").into(),
            "ERREUR" => self.text("ERROR").into(),
            "REFUS" => self.text("REFUSED").into(),
            _ => result,
        }
    }
}
/// Whether right-to-left texts are rearranged for display when their
/// table loads. egui needs it; a web browser orders text by itself and
/// must get the texts as written.
static DISPLAY_ORDER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Keep every text as its file writes it. To call before the first
/// text is read: the tables are arranged once, when they load.
#[allow(dead_code)]
pub fn keep_reading_order() {
    DISPLAY_ORDER.store(false, std::sync::atomic::Ordering::Relaxed);
}
/// Longest line, in characters, a right-to-left text is given before
/// it is broken here rather than by the layout: see `visual_order`.
const RTL_LINE: usize = 48;
/// A right-to-left text, arranged so that egui 0.37 displays it in
/// reading order.
///
/// egui shapes Arabic script properly, word by word: the letters of a
/// word join and run right to left. But it then lays the words, the
/// spaces, the punctuation and any Latin text out left to right, in
/// the order of the string, so an untouched sentence shows its words
/// backwards. This applies the Unicode bidirectional algorithm and
/// hands egui the pieces in the order they must appear from left to
/// right, each Arabic word still written in its natural order for the
/// shaper.
///
/// The layout breaks long lines after the fact, which would put the
/// end of a reordered sentence on the first line; long texts are
/// therefore broken here first, in reading order, at `RTL_LINE`
/// characters.
fn visual_order(text: &str) -> String {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > RTL_LINE {
                lines.push(visual_line(&line));
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(visual_line(&line));
    }
    lines.join("\n")
}
/// One line of right-to-left text, its pieces in left-to-right order.
fn visual_line(line: &str) -> String {
    /// Drawn by the Arabic font and shaped with its neighbours: the
    /// shaper puts a run of these in visual order by itself.
    fn shaped(c: char) -> bool {
        matches!(c,
            '\u{0600}'..='\u{06FF}'
            | '\u{0750}'..='\u{077F}'
            | '\u{08A0}'..='\u{08FF}'
            | '\u{FB50}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}'
            | '\u{200C}'
            | '\u{200D}')
    }
    /// A bracket inside right-to-left text faces the other way.
    fn mirrored(c: char) -> char {
        match c {
            '(' => ')',
            ')' => '(',
            '[' => ']',
            ']' => '[',
            '«' => '»',
            '»' => '«',
            '<' => '>',
            '>' => '<',
            other => other,
        }
    }
    let info = unicode_bidi::BidiInfo::new(line, Some(unicode_bidi::Level::rtl()));
    let Some(paragraph) = info.paragraphs.first() else {
        return line.to_owned();
    };
    let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
    let mut visual = String::with_capacity(line.len());
    for run in runs {
        let piece = &line[run.clone()];
        if !levels[run.start].is_rtl() {
            // Latin text and numbers already read left to right.
            visual.push_str(piece);
            continue;
        }
        // A right-to-left run reads from its last piece to its first.
        // Each shaped word is one piece, kept as written; anything
        // else (space, punctuation) is a piece of its own.
        let mut pieces: Vec<String> = Vec::new();
        let mut in_word = false;
        for c in piece.chars() {
            if shaped(c) {
                if in_word && let Some(word) = pieces.last_mut() {
                    word.push(c);
                } else {
                    pieces.push(c.to_string());
                }
                in_word = true;
            } else {
                pieces.push(mirrored(c).to_string());
                in_word = false;
            }
        }
        visual.extend(pieces.into_iter().rev());
    }
    visual
}
const ERROR_TEXT: &[(&str, &str)] = &[
    (
        "Arrêtez les services pour modifier ces réglages.",
        "Stop the services to change these settings.",
    ),
    ("Domaine invalide.", "Invalid domain."),
    (
        "Ce domaine est déjà masqué.",
        "This domain is already hidden.",
    ),
    (
        "Un script est déjà en cours.",
        "A script is already running.",
    ),
    (
        "Répertoire de données introuvable.",
        "Data directory not found.",
    ),
    (
        "Les scripts ne sont pas encore pris en charge sur ce système.",
        "Scripts are not supported on this platform yet.",
    ),
    ("Lecture de scripts.yaml", "Could not read scripts.yaml"),
    ("scripts.yaml illisible", "Invalid scripts.yaml"),
    // The named-command validation errors: composed with the script's
    // name mid-sentence, so the fixed pieces around the names are the
    // pairs, and together they rebuild the whole sentence.
    (
        " : définir soit 'commands', soit les phases à plat, pas les deux.",
        ": define either 'commands' or the flat phases, not both.",
    ),
    ("' : commande dupliquée '", "': duplicate command '"),
    (" : nom de commande vide.", ": empty command name."),
    ("' : la commande '", "': command '"),
    ("' doit définir 'exec'.", "' must define 'exec'."),
    ("' : dossier '", "': invalid dir '"),
    ("' invalide pour '", "' for '"),
    (" (relatif, sans '..').", " (relative, no '..')."),
    (
        " : 'commands' ne peut pas être vide.",
        ": 'commands' cannot be empty.",
    ),
    ("' : commande vide dans '", "': blank command in '"),
    ("' de '", "' of '"),
    // Wait-gate validation errors, composed the same way as the named-command
    // errors above.
    (
        " : l'étape d'attente doit suivre une commande dans '",
        ": the wait step must follow a command in '",
    ),
    (" : l'étape d'attente de '", ": the wait step of '"),
    (
        "' doit définir 'confirm' ou 'expect'.",
        "' must define 'confirm' or 'expect'.",
    ),
    (
        " : 'expect' sans 'confirm' doit définir 'error' dans '",
        ": 'expect' without 'confirm' must define 'error' in '",
    ),
    (
        " : texte vide dans une étape d'attente de '",
        ": blank text in a wait step of '",
    ),
    // Instruction-page validation errors, composed the same way as the
    // named-command and wait-gate errors above.
    (
        " : texte vide dans une page d'instructions de '",
        ": blank text in an instruction page of '",
    ),
    (" : lien non-http '", ": non-http link '"),
    (
        "' dans une page d'instructions de '",
        "' in an instruction page of '",
    ),
    (
        "Adresse IPv4 de l'équipement invalide.",
        "Invalid device IPv4 address.",
    ),
    (
        "Cet équipement est déjà ajouté.",
        "This device is already added.",
    ),
    (
        "La zone de notification est indisponible. La fenêtre reste ouverte ; utilisez son bouton Réduire ou Quitter.",
        "The notification area is unavailable. The window stays open; use its Minimize button or Quit.",
    ),
    (
        "Zone de notification indisponible : activer AppIndicator/StatusNotifier sur le bureau et installer gdbus.",
        "System tray unavailable: enable AppIndicator/StatusNotifier on your desktop and install gdbus.",
    ),
    (
        "Les services se sont arrêtés. Consulter la ligne « serveur » avant de redémarrer.",
        "The services have stopped. Check the \"server\" row before restarting.",
    ),
    (
        "L'IP annoncée doit être une adresse IPv4 unicast du PC accessible depuis la console.",
        "The advertised IP must be a unicast IPv4 address of this PC reachable from the console.",
    ),
    (
        "L'autorisation a été accordée mais les droits sur les ports n'ont pas été appliqués. Copier le binaire sur un système de fichiers autorisant les capacités Linux, puis relancer.",
        "Authorization succeeded but the port capability was not applied. Copy the executable to a file system supporting Linux capabilities, then restart.",
    ),
    (
        "Demande des droits administrateur annulée. Relancer l'application pour réessayer.",
        "Administrator authorization was cancelled. Restart the application to try again.",
    ),
    (
        "Autorisation refusée ou impossible. Vérifier Polkit, son agent graphique et la prise en charge des capacités Linux sur le binaire.",
        "Authorization was denied or failed. Check Polkit, its desktop authentication agent and file capability support.",
    ),
    (
        "setcap introuvable. Installer libcap (Arch/Garuda) ou libcap2-bin (Debian/Ubuntu).",
        "setcap was not found. Install libcap (Arch/Garuda) or libcap2-bin (Debian/Ubuntu).",
    ),
    (
        "pkexec introuvable. Installer Polkit et son agent d'authentification graphique.",
        "pkexec was not found. Install Polkit and its desktop authentication agent.",
    ),
    (
        "Répertoire de configuration utilisateur introuvable",
        "User configuration directory not found",
    ),
    ("L'autorisation", "Authorization"),
    (
        "Adresse d'écoute IPv4 invalide",
        "Invalid IPv4 listen address",
    ),
    ("Adresse d'écoute invalide.", "Invalid listen address."),
    (
        "IP annoncée IPv4 invalide",
        "Invalid advertised IPv4 address",
    ),
    ("Paramètres illisibles", "Could not parse settings"),
    ("Lecture des paramètres", "Could not read settings"),
    ("Enregistrement des paramètres", "Could not save settings"),
    ("Répertoire invalide", "Invalid directory"),
    ("Démarrage impossible", "Could not start services"),
    (
        "Vérifier les ports, l'adresse et les permissions.",
        "Check the ports, listen address and permissions.",
    ),
    (
        "Relancement après autorisation impossible",
        "Could not restart after authorization",
    ),
    (
        "Lecture des droits du processus",
        "Could not read process capabilities",
    ),
    (
        "Les capacités du processus sont introuvables.",
        "Process capabilities could not be found.",
    ),
    (
        "Les capacités du processus sont illisibles.",
        "Process capabilities could not be read.",
    ),
    (
        "Demande des droits administrateur",
        "Administrator authorization",
    ),
    (
        "Autorisation nécessaire pour NX2 Station",
        "NX2 Station needs authorization",
    ),
    (
        "NX2 Station n'a pas pu démarrer.",
        "NX2 Station could not start.",
    ),
    (
        "Journal indisponible : aucun fichier accessible.",
        "Log unavailable: no writable file.",
    ),
    ("Écriture du journal impossible", "Could not write the log"),
    ("Erreur interne", "Internal error"),
    ("Journal :", "Log:"),
    (
        "Journal de démarrage indisponible",
        "Startup log unavailable",
    ),
    (
        "Aucun adaptateur Direct3D compatible, matériel ou WARP, n'est disponible.",
        "No compatible Direct3D hardware or WARP adapter is available.",
    ),
    ("En-tête DNS invalide", "Invalid DNS header"),
    ("Nom DNS tronqué", "Truncated DNS name"),
    ("Pointeur tronqué", "Truncated pointer"),
    ("Label DNS invalide", "Invalid DNS label"),
    ("Question tronquée", "Truncated question"),
    ("Nom DNS trop long", "DNS name too long"),
    ("Label tronqué", "Truncated label"),
    ("Label non pris en charge", "Unsupported label"),
    ("Boucle de compression DNS", "DNS compression loop"),
    ("Paquet invalide", "Invalid packet"),
    (
        "Requête annulée ou délai dépassé",
        "Request cancelled or timed out",
    ),
    ("Transmis", "Forwarded"),
    ("Boucle de relais", "Relay loop"),
    ("Amont indisponible", "Upstream unavailable"),
    ("Banni", "Banned"),
    ("Règle DNS invalide.", "Invalid DNS rule."),
    ("Cette règle existe déjà.", "This rule already exists."),
    (
        "Adresse DNS amont invalide.",
        "Invalid upstream DNS address.",
    ),
    (
        "L'IP de ce PC doit être une adresse IPv4 unicast accessible depuis la console.",
        "This PC's IP must be a unicast IPv4 address reachable from the console.",
    ),
    (
        "Adresse d'écoute IPv4 invalide.",
        "Invalid listen IPv4 address.",
    ),
    ("En-têtes HTTP trop longs", "HTTP headers too large"),
    ("Un en-tête Host est requis", "A Host header is required"),
    ("Limite de connexions", "Connection limit"),
    ("Notification :", "System tray:"),
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_first_launch_starts_at_normal_zoom() {
        // The defaults in code are those of an empty file.
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.zoom, 1.0);
        assert_eq!(Settings::default().zoom, empty.zoom);
        // No file at all, the first launch, included.
        let missing = std::env::temp_dir().join(format!(
            "nx2station-zoom-{}-missing.json",
            std::process::id()
        ));
        let settings = load_settings_from(&missing).unwrap();
        assert!(settings.setup_pending);
        assert_eq!(settings.zoom, 1.0);
    }
    #[test]
    fn exe_dir_scripts_take_precedence_over_config() {
        let exe = PathBuf::from("/opt/app/scripts.yaml");
        let cfg = PathBuf::from("/home/u/.config/wnx/scripts.yaml");
        // Present beside the executable: it wins.
        assert_eq!(
            select_scripts_path(Some(exe.clone()), Some(cfg.clone()), |p| p == exe),
            Some(exe.clone())
        );
        // Absent beside the executable: fall back to the config dir.
        assert_eq!(
            select_scripts_path(Some(exe.clone()), Some(cfg.clone()), |_| false),
            Some(cfg.clone())
        );
        // No executable path known: the config dir is used.
        assert_eq!(
            select_scripts_path(None, Some(cfg.clone()), |_| true),
            Some(cfg.clone())
        );
        // Neither candidate: no scripts, and no error.
        assert_eq!(select_scripts_path(None, None, |_| true), None);
    }
    #[test]
    fn system_locales_select_french_or_english() {
        for locale in ["fr", "fr_FR.UTF-8", "fr-CA", "FR_be", " fr_CH "] {
            assert_eq!(Language::from_locale(locale), Language::Fr);
        }
        // English for itself and for anything unknown.
        for locale in ["en-US", "en_GB", "nl_NL", "ja_JP.UTF-8", "C", "C.UTF-8", ""] {
            assert_eq!(Language::from_locale(locale), Language::En);
        }
        for (locale, language) in [
            ("de_DE", Language::De),
            ("es_MX.UTF-8", Language::Es),
            ("pt-BR", Language::Pt),
            ("it_IT@euro", Language::It),
            ("id_ID", Language::Id),
            ("in_ID", Language::Id),
            ("zh_CN.UTF-8", Language::Zh),
            ("hi_IN", Language::Hi),
            ("bn_BD", Language::Bn),
            ("ar_EG", Language::Ar),
            ("ur_PK", Language::Ur),
        ] {
            assert_eq!(Language::from_locale(locale), language, "{locale}");
        }
    }
    #[test]
    fn locale_environment_priority_matches_the_desktop() {
        assert_eq!(
            Language::from_sources(Some("fr_FR"), Some("en_US"), Some("en_US")),
            Language::Fr
        );
        assert_eq!(
            Language::from_sources(Some(""), Some("fr_CA"), Some("en_US")),
            Language::Fr
        );
        assert_eq!(
            Language::from_sources(None, None, Some("fr_FR.UTF-8")),
            Language::Fr
        );
        assert_eq!(
            Language::from_sources(Some("C"), Some("fr_FR"), Some("fr_FR")),
            Language::En
        );
    }
    #[test]
    fn old_settings_keep_network_and_default_to_system_language() {
        let settings: Settings = serde_json::from_str(
            r#"{"listen":"192.168.1.27","answer":"192.168.1.27","dns_port":5353,"http_port":8080}"#,
        )
        .unwrap();
        assert_eq!(settings.language, None);
        assert_eq!(settings.network.listen.to_string(), "192.168.1.27");
        assert_eq!(
            (settings.network.dns_port, settings.network.http_port),
            (53, 80)
        );
    }
    #[test]
    fn explicit_language_is_saved_without_configurable_ports() {
        let settings = Settings {
            language: Some(Language::En),
            ..Settings::default()
        };
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(value["language"], "en");
        assert!(value.get("dns_port").is_none());
        let restored: Settings = serde_json::from_value(value).unwrap();
        assert_eq!(restored.language, Some(Language::En));
        assert_eq!(restored.network.answer, settings.network.answer);
    }
    #[test]
    fn unsupported_saved_language_preserves_the_network_settings() {
        let settings: Settings = serde_json::from_str(
            r#"{"language":"nl","listen":"192.168.1.27","answer":"192.168.1.27"}"#,
        )
        .unwrap();
        assert_eq!(settings.language, None);
        assert_eq!(settings.network.answer.to_string(), "192.168.1.27");
    }
    #[test]
    fn saved_devices_are_optional_and_round_trip() {
        use std::net::Ipv4Addr;
        let old: Settings =
            serde_json::from_str(r#"{"listen":"0.0.0.0","answer":"192.168.1.27"}"#).unwrap();
        assert!(old.devices.is_empty());
        assert!(serde_json::to_value(&old).unwrap().get("devices").is_none());
        let saved: Settings = serde_json::from_str(
            r#"{"answer":"192.168.1.27","devices":[{"ip":"192.168.1.60","name":"Switch","added":true},{"ip":"192.168.1.5","name":"Lite"}]}"#,
        )
        .unwrap();
        assert_eq!(
            saved.devices,
            [
                SavedDevice {
                    ip: Ipv4Addr::new(192, 168, 1, 60),
                    name: Some("Switch".into()),
                    added: true
                },
                SavedDevice {
                    ip: Ipv4Addr::new(192, 168, 1, 5),
                    name: Some("Lite".into()),
                    added: false
                }
            ]
        );
        assert_eq!(saved.network.answer.to_string(), "192.168.1.27");
        let unnamed = SavedDevice {
            ip: Ipv4Addr::new(192, 168, 1, 60),
            name: None,
            added: true,
        };
        assert_eq!(
            serde_json::to_string(&unnamed).unwrap(),
            r#"{"ip":"192.168.1.60","added":true}"#
        );
        assert_eq!(
            Language::En.message("Cet équipement est déjà ajouté."),
            "This device is already added."
        );
        assert_eq!(
            Language::En.message("Adresse IPv4 de l'équipement invalide."),
            "Invalid device IPv4 address."
        );
    }
    #[test]
    fn settings_without_dns_keys_load_empty_rules_and_a_blank_override() {
        let old: Settings =
            serde_json::from_str(r#"{"listen":"192.168.1.27","answer":"192.168.1.27"}"#).unwrap();
        assert!(old.dns_rules.is_empty());
        assert_eq!(old.upstream_override, "");
        // An empty rule list is not written back; the override always is.
        let saved = serde_json::to_value(&old).unwrap();
        assert!(saved.get("dns_rules").is_none());
        assert_eq!(saved["upstream_override"], "");
    }
    #[test]
    fn dns_rules_and_the_override_round_trip() {
        let saved: Settings = serde_json::from_str(
            r#"{"answer":"192.168.1.27","upstream_override":"192.168.1.1:5353","dns_rules":[{"pattern":"github.com"},{"pattern":"example.net","subdomains":true},{"pattern":"*.nintendo.net"}]}"#,
        )
        .unwrap();
        let rule = |pattern: &str, subdomains: bool| SavedRule {
            pattern: pattern.into(),
            subdomains,
        };
        // One rule of each shape; a missing `subdomains` key means false.
        assert_eq!(
            saved.dns_rules,
            [
                rule("github.com", false),
                rule("example.net", true),
                rule("*.nintendo.net", false),
            ]
        );
        assert_eq!(saved.upstream_override, "192.168.1.1:5353");
        let reloaded: Settings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(reloaded.dns_rules, saved.dns_rules);
        assert_eq!(reloaded.upstream_override, saved.upstream_override);
    }
    #[test]
    fn the_banned_etag_round_trips_and_is_always_written() {
        // An old file without the key loads as an empty ETag.
        let old: Settings =
            serde_json::from_str(r#"{"listen":"192.168.1.27","answer":"192.168.1.27"}"#).unwrap();
        assert_eq!(old.banned_etag, "");
        // Like the override, the ETag is always written, empty included.
        let saved = serde_json::to_value(&old).unwrap();
        assert_eq!(saved["banned_etag"], "");
        let saved: Settings = serde_json::from_str(
            r#"{"answer":"192.168.1.27","banned_etag":"\"94055687efd32f68a65b5fc4793c5a45\""}"#,
        )
        .unwrap();
        assert_eq!(saved.banned_etag, "\"94055687efd32f68a65b5fc4793c5a45\"");
        let reloaded: Settings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(reloaded.banned_etag, saved.banned_etag);
    }
    #[test]
    fn malformed_saved_dns_rules_do_not_discard_the_other_settings() {
        // A hand-edited rule list gets the same leniency as devices: the
        // malformed entries are dropped, the rest of the file loads.
        let settings: Settings = serde_json::from_str(
            r#"{"listen":"192.168.1.27","answer":"192.168.1.27","language":"fr","devices":[{"ip":"192.168.1.60","name":"Switch","added":true}],"dns_rules":[{"pattern":5},{"pattern":"github.com","subdomains":true},{"pattern":"example.net","subdomains":"yes"},7]}"#,
        )
        .unwrap();
        assert_eq!(settings.network.listen.to_string(), "192.168.1.27");
        assert_eq!(settings.language, Some(Language::Fr));
        assert_eq!(settings.devices.len(), 1);
        assert_eq!(settings.devices[0].name.as_deref(), Some("Switch"));
        assert_eq!(
            settings.dns_rules,
            [SavedRule {
                pattern: "github.com".into(),
                subdomains: true
            }]
        );
        // A non-array rule list is tolerated as empty, like devices.
        let settings: Settings =
            serde_json::from_str(r#"{"answer":"192.168.1.27","dns_rules":"junk"}"#).unwrap();
        assert!(settings.dns_rules.is_empty());
        assert_eq!(settings.network.answer.to_string(), "192.168.1.27");
    }
    #[test]
    fn malformed_saved_devices_do_not_discard_the_other_settings() {
        let entries = r#"[{"ip":"192.168.1.300"},{"name":"no ip"},{"ip":"192.168.1.5","name":5},{"ip":"192.168.1.6","added":"yes"},{"ip":"::1"},7,{"ip":"192.168.1.60","name":"Dock","added":true}]"#;
        for (devices, kept) in [("null", 0), ("{}", 0), (r#""x""#, 0), (entries, 1)] {
            let text = format!(
                r#"{{"listen":"192.168.1.27","answer":"192.168.1.27","language":"fr","devices":{devices}}}"#
            );
            let settings: Settings =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{devices}: {e}"));
            assert_eq!(settings.network.listen.to_string(), "192.168.1.27");
            assert_eq!(settings.language, Some(Language::Fr));
            assert_eq!(settings.devices.len(), kept, "{devices}");
        }
        let settings: Settings = serde_json::from_str(&format!(
            r#"{{"answer":"192.168.1.27","devices":{entries}}}"#
        ))
        .unwrap();
        assert_eq!(settings.devices[0].name.as_deref(), Some("Dock"));
    }
    #[test]
    fn existing_errors_can_change_language_without_losing_details() {
        let original = "Démarrage impossible : DNS UDP : Address already in use (os error 98). Vérifier les ports, l'adresse et les permissions.";
        let english = Language::En.message(original);
        assert!(english.contains("Could not start services"));
        assert!(english.contains("DNS UDP : Address already in use (os error 98)"));
        assert!(!english.contains("Démarrage"));
        assert_eq!(Language::Fr.message(original), original);
        assert_eq!(
            Language::En.message("ctest.cdn.nintendo.net"),
            "ctest.cdn.nintendo.net"
        );
    }
    #[test]
    fn banned_results_translate() {
        assert_eq!(Language::En.message("Banni"), "Banned");
        assert_eq!(Language::Fr.message("Banni"), "Banni");
    }
    #[test]
    fn relay_results_and_dns_rule_errors_translate() {
        for (french, english) in [
            ("Transmis", "Forwarded"),
            ("Boucle de relais", "Relay loop"),
            ("Amont indisponible", "Upstream unavailable"),
            ("Règle DNS invalide.", "Invalid DNS rule."),
            ("Cette règle existe déjà.", "This rule already exists."),
            (
                "Adresse DNS amont invalide.",
                "Invalid upstream DNS address.",
            ),
        ] {
            assert_eq!(Language::En.message(french), english, "{french}");
            assert_eq!(Language::Fr.message(french), french);
        }
    }
    #[test]
    fn script_command_errors_translate() {
        // The seven validation errors of scripts.yaml's commands, as
        // composed for a script 'T' with the command 'build'.
        for (french, english) in [
            (
                "Script 'T' : définir soit 'commands', soit les phases à plat, pas les deux.",
                "Script 'T': define either 'commands' or the flat phases, not both.",
            ),
            (
                "Script 'T' : commande dupliquée 'build'.",
                "Script 'T': duplicate command 'build'.",
            ),
            (
                "Script 'T' : nom de commande vide.",
                "Script 'T': empty command name.",
            ),
            (
                "Script 'T' : la commande 'build' doit définir 'exec'.",
                "Script 'T': command 'build' must define 'exec'.",
            ),
            (
                "Script 'T' : dossier 'a//b' invalide pour 'build' (relatif, sans '..').",
                "Script 'T': invalid dir 'a//b' for 'build' (relative, no '..').",
            ),
            (
                "Script 'T' : 'commands' ne peut pas être vide.",
                "Script 'T': 'commands' cannot be empty.",
            ),
            (
                "Script 'T' : commande vide dans 'pre-exec' de 'build'.",
                "Script 'T': blank command in 'pre-exec' of 'build'.",
            ),
        ] {
            assert_eq!(Language::En.message(french), english, "{french}");
            assert_eq!(Language::Fr.message(french), french);
        }
    }
    /// Every key handed to `.text(` as a string literal in the non-test
    /// code, read from the sources, plus the keys of the diagnostics.
    fn texts_of_the_code() -> Vec<String> {
        /// A Rust string literal starting at `at`; its value and end.
        fn literal(source: &[char], mut at: usize) -> Option<(String, usize)> {
            if source.get(at) != Some(&'"') {
                return None;
            }
            at += 1;
            let mut value = String::new();
            loop {
                match *source.get(at)? {
                    '"' => return Some((value, at + 1)),
                    '\\' => match *source.get(at + 1)? {
                        'n' => {
                            value.push('\n');
                            at += 2;
                        }
                        '\n' => {
                            // A line continuation eats the indentation.
                            at += 2;
                            while source.get(at)?.is_whitespace() {
                                at += 1;
                            }
                        }
                        'u' => {
                            let end = (at..).find(|i| source.get(*i) == Some(&'}'))?;
                            let hex: String = source[at + 3..end].iter().collect();
                            value.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                            at = end + 1;
                        }
                        escaped => {
                            value.push(escaped);
                            at += 2;
                        }
                    },
                    plain => {
                        value.push(plain);
                        at += 1;
                    }
                }
            }
        }
        fn blank(source: &[char], mut at: usize) -> usize {
            while source.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            at
        }
        fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    // The tests' own files hold no interface text.
                    if path.file_name().is_some_and(|name| name != "tests") {
                        sources(&path, found);
                    }
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    found.push(path);
                }
            }
        }
        let mut files = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut pairs = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            // Stop at the unit tests: they quote texts, they show none.
            let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
            let source: Vec<char> = text.chars().collect();
            let call: Vec<char> = ".text(".chars().collect();
            let mut at = 0;
            while at + call.len() <= source.len() {
                if source[at..at + call.len()] != call[..] {
                    at += 1;
                    continue;
                }
                at += call.len();
                let start = blank(&source, at);
                let Some((key, _)) = literal(&source, start) else {
                    continue;
                };
                pairs.push(key);
            }
        }
        pairs.extend(ERROR_TEXT.iter().map(|(_, key)| (*key).to_owned()));
        // The web page names its texts the same way: `t("key")`.
        let page = include_str!("web/index.html");
        let mut rest = page;
        while let Some(at) = rest.find("t(\"") {
            // A letter before the call means another function (`act(`).
            let own = !rest[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
            rest = &rest[at + 3..];
            if let (true, Some(end)) = (own, rest.find('"')) {
                pairs.push(rest[..end].to_owned());
            }
        }
        pairs
    }
    fn file_of(language: Language) -> std::collections::BTreeMap<String, String> {
        let code = language.code();
        serde_json::from_str(language.file())
            .unwrap_or_else(|error| panic!("lang/{code}.json does not parse: {error}"))
    }
    #[test]
    fn the_english_file_lists_exactly_the_texts_of_the_code() {
        let keys = texts_of_the_code();
        // The scan really finds the interface: a broken scanner would
        // otherwise pass by listing nothing.
        assert!(keys.len() > 200, "only {} texts found", keys.len());
        let english = file_of(Language::En);
        let used: std::collections::BTreeSet<&str> = keys.iter().map(String::as_str).collect();
        let missing: Vec<&&str> = used
            .iter()
            .filter(|key| !english.contains_key(**key))
            .collect();
        assert!(
            missing.is_empty(),
            "texts of the code missing from lang/en.json: {missing:#?}"
        );
        let unused: Vec<&String> = english
            .keys()
            .filter(|key| !used.contains(key.as_str()))
            .collect();
        assert!(
            unused.is_empty(),
            "lang/en.json lists texts the code no longer has: {unused:#?}"
        );
    }
    #[test]
    fn every_language_file_translates_every_text() {
        let english = file_of(Language::En);
        for language in Language::ALL {
            let code = language.code();
            let table = file_of(language);
            let missing: Vec<&String> = english
                .keys()
                .filter(|key| table.get(*key).is_none_or(|value| value.trim().is_empty()))
                .collect();
            assert!(missing.is_empty(), "lang/{code}.json lacks: {missing:#?}");
            let extra: Vec<&String> = table
                .keys()
                .filter(|key| !english.contains_key(*key))
                .collect();
            assert!(
                extra.is_empty(),
                "lang/{code}.json has unknown keys: {extra:#?}"
            );
            // Direction marks would fight the layout's own ordering.
            for (key, value) in &table {
                assert!(
                    !value.chars().any(|c| matches!(
                        c,
                        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                    )),
                    "lang/{code}.json: direction mark in the text of {key:?}"
                );
            }
        }
    }
    #[test]
    fn a_text_reads_from_its_language_file_and_falls_back_to_english() {
        assert_eq!(Language::Fr.text("Services"), "Services");
        assert_eq!(Language::Fr.text("Close"), "Fermer");
        assert_eq!(Language::En.text("Close"), "Close");
        assert_eq!(Language::De.text("Close"), "Schließen");
        // The same English word, two texts: the context tells them apart
        // and never shows.
        assert_eq!(Language::Fr.text("Refused"), "Refus");
        assert_eq!(Language::Fr.text("filter|Refused"), "Refusés");
        assert_eq!(Language::En.text("filter|Refused"), "Refused");
        // A text no file knows shows as its key, without the context.
        assert_eq!(
            Language::De.text("Text unknown to the files"),
            "Text unknown to the files"
        );
        assert_eq!(Language::De.text("somewhere|Unknown"), "Unknown");
        // Codes round-trip, and every language names itself.
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
            assert!(!language.native_name().is_empty());
        }
        assert_eq!(Language::from_code("xx"), None);
    }
    #[test]
    fn right_to_left_texts_are_handed_over_in_display_order() {
        // Three words: last word first, each word as written.
        assert_eq!(visual_line("لا توجد بعد"), "بعد توجد لا");
        // The full stop ends the sentence, on the left.
        assert_eq!(visual_line("لا توجد."), ".توجد لا");
        // Latin text keeps its own order, and sits where the sentence
        // puts it: here at its end, hence on the left.
        assert_eq!(visual_line("ابدأ DNS + HTTP"), "DNS + HTTP ابدأ");
        // A number is read left to right inside the sentence.
        assert_eq!(visual_line("منفذ 53 مغلق"), "مغلق 53 منفذ");
        // Brackets turn around with the text they hold.
        assert_eq!(visual_line("نص (بعد)"), "(بعد) نص");
        // The Arabic question mark belongs to its word's run: the
        // shaper places it.
        assert_eq!(visual_line("بعد؟"), "بعد؟");
        // A purely left-to-right line is left alone.
        assert_eq!(visual_line("192.168.1.27"), "192.168.1.27");
    }
    #[test]
    fn long_right_to_left_texts_break_in_reading_order() {
        let word = "كلمة";
        let text = vec![word; 30].join(" ");
        let shown = visual_order(&text);
        let lines: Vec<&str> = shown.split('\n').collect();
        assert!(lines.len() > 1);
        for line in &lines {
            assert!(line.chars().count() <= RTL_LINE, "{line}");
        }
        // Nothing lost: the same thirty words.
        assert_eq!(shown.split_whitespace().count(), 30);
        // The first line holds the start of the text: marked here by a
        // different first word, which must sit at its right end.
        let marked = format!("بداية {text}");
        let shown = visual_order(&marked);
        assert!(shown.split('\n').next().unwrap().ends_with("بداية"));
    }
    #[test]
    fn only_the_right_to_left_languages_are_reordered() {
        assert!(Language::Ar.rtl() && Language::Ur.rtl());
        for language in Language::ALL {
            if !language.rtl() {
                assert_eq!(language.text("Close"), file_of(language)["Close"]);
            }
        }
        // The loaded Arabic table is in display order, not as filed.
        let filed = &file_of(Language::Ar)["No device yet."];
        assert_eq!(Language::Ar.text("No device yet."), visual_order(filed));
        assert_ne!(Language::Ar.text("No device yet."), filed.as_str());
    }
}
