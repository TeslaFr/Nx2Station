//! The theme preference, on its own so that the window and the web
//! page, which share `settings.json`, share its definition too.

/// The user's theme preference, stored in `settings.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Follow the desktop's preference (the default).
    #[default]
    System,
    Light,
    Dark,
}
