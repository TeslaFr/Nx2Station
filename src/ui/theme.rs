//! Theme choice, semantic palette and the shared typography and
//! spacing, applied once at startup to both the light and dark
//! styles. The palette is picked per frame from the active visuals,
//! so a System theme that follows the desktop switches cleanly.

use eframe::egui::{self, Color32, Context};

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

/// The semantic colours, one set per theme, used by role only: the
/// success green doubles as the "services running" colour, the warning
/// orange marks refused traffic and non-zero refusals, the error red
/// is reserved for failures, and muted text fades footnotes. Chosen
/// for a contrast of at least 4.5:1 on egui's own backgrounds.
pub struct Palette {
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub muted: Color32,
    /// Text and glyphs on a full accent fill (Start button): a very
    /// dark green on the bright dark-theme accent, white on the deep
    /// light-theme accent. Contrast on the success fill: ≈ 8.9:1 in
    /// dark (on #48D3A8), ≈ 5.4:1 in light (on #0B7A5A).
    pub on_accent: Color32,
}
const DARK: Palette = Palette {
    success: Color32::from_rgb(0x48, 0xD3, 0xA8),
    warning: Color32::from_rgb(0xFF, 0xB5, 0x68),
    error: Color32::from_rgb(0xFF, 0x7B, 0x72),
    muted: Color32::from_gray(160),
    on_accent: Color32::from_rgb(0x06, 0x24, 0x1B),
};
const LIGHT: Palette = Palette {
    success: Color32::from_rgb(0x0B, 0x7A, 0x5A),
    warning: Color32::from_rgb(0xB4, 0x53, 0x09),
    error: Color32::from_rgb(0xB9, 0x1C, 0x1C),
    muted: Color32::from_gray(90),
    on_accent: Color32::WHITE,
};
/// The palette of whatever theme egui is painting with right now.
pub fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

/// Apply the theme preference, the zoom level and the shared
/// typography and spacing to both styles at once. Replaces the forced
/// dark visuals: a System theme follows the desktop from now on.
pub fn apply_appearance(ctx: &Context, theme: ThemeChoice, zoom: f32) {
    ctx.set_theme(match theme {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
    });
    ctx.set_zoom_factor(zoom);
    ctx.all_styles_mut(|style| {
        use egui::{FontFamily, FontId, TextStyle};
        // Never below 12 px; data (hours, counters) in monospace.
        style.text_styles = [
            (
                TextStyle::Small,
                FontId::new(12.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(14.0, FontFamily::Proportional),
            ),
            // The headings draw in the semibold family, registered
            // by install_fonts below.
            (
                TextStyle::Heading,
                FontId::new(20.0, FontFamily::Name("semibold".into())),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
        // A 4/8 px grid, roomier controls than the developer-tool
        // defaults the interface inherited.
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 5.0);
        style.spacing.interact_size.y = 28.0;
    });
}

/// The interface fonts: Inter Regular for the text, Inter SemiBold
/// behind the 'semibold' family for every heading, card and dialog
/// title, column header and main button label. Callers without these
/// fonts fall back to egui's defaults through the Heading style.
pub fn install_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "Inter".into(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/Inter-Regular.ttf")).into(),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "Inter".into());
    fonts.font_data.insert(
        "Inter-SemiBold".into(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")).into(),
    );
    fonts
        .families
        .entry(egui::FontFamily::Name("semibold".into()))
        .or_default()
        .insert(0, "Inter-SemiBold".into());
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_palettes_stay_defined_by_role() {
        // The roles exist in both themes; the values differ, so a
        // light background never gets the dark-only orange.
        assert_ne!(DARK.success, LIGHT.success);
        assert_ne!(DARK.error, LIGHT.error);
    }

    #[test]
    fn settings_round_trip_a_theme_choice() {
        // `System` is the default written as "system", so a fresh
        // settings file reads back as System.
        let text = serde_json::to_string(&ThemeChoice::System).unwrap();
        assert_eq!(text, r#""system""#);
        assert_eq!(
            serde_json::from_str::<ThemeChoice>(&text).unwrap(),
            ThemeChoice::System
        );
        assert_eq!(
            serde_json::from_str::<ThemeChoice>(r#""dark""#).unwrap(),
            ThemeChoice::Dark
        );
    }
}
