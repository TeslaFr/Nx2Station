//! The on-screen keyboard of a text field (`screenKeyboard` of `tuto.js`):
//! the connection name as typed, or the password as dots, over the keys
//! of the language's layout.

use super::{
    ACCENT, BACKDROP, Canvas, DARK_INK, INK, Icon, KEY, KEY_BLUE, KEY_BLUE_BADGE_INK, Ring,
    SCREEN_RADIUS, STICK,
};
use crate::app::tuto::steps::{Field, Values};
use crate::app::tuto::texts::Texts;
use eframe::egui;
use egui::{Align2, Color32, FontId, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

/// The password's dots, white where the form's are blue.
const PASSWORD_DOT: Color32 = Color32::WHITE;
const CHECKBOX: Color32 = super::rgb(0x9a9a9a);
/// The Enter key, unavailable on a single-line field.
const KEY_DISABLED: Color32 = super::rgb(0x1f1f22);
const KEY_DISABLED_INK: Color32 = super::rgb(0x6b6b6b);

/// The size of a key's label (`1.5em`).
const KEY_TEXT: f32 = 24.0;

/// The keyboard of `field`, the value typed in so far.
pub(super) fn draw(c: &Canvas, texts: &Texts, values: &Values, field: Field) {
    let password = match field {
        Field::ConnectionName => false,
        Field::Password => true,
        // Addresses use the keypad, never this keyboard.
        Field::StaticIp | Field::DnsPrimary => return,
    };
    let screen = c.rect(0.0, 0.0, 1280.0, 720.0);
    c.painter.rect_filled(screen, SCREEN_RADIUS, BACKDROP);
    if password {
        password_box(c);
    } else {
        let name = values.connection_name;
        c.entry(126.0, name);
        let count = format!("{}/15", name.chars().count());
        c.text(c.at(1030.0, 195.0), Align2::RIGHT_CENTER, &count, 20.0, INK);
    }

    c.panel(300.0);
    if password {
        show_checkbox(c, texts.console("show"));
    }

    // Four rows of eleven keys; a short row leaves its last keys blank.
    for (row, chars) in texts.keyboard_rows().iter().enumerate() {
        let mut chars = chars.chars();
        for column in 0..11 {
            let key = c.rect(
                89.0 + column as f32 * 89.0,
                380.0 + row as f32 * 51.0,
                85.0,
                47.0,
            );
            c.fill(key, 4.0, KEY);
            if let Some(char) = chars.next() {
                let label = char.to_string();
                c.text(key.center(), Align2::CENTER_CENTER, &label, KEY_TEXT, INK);
            }
        }
    }

    // The bottom row: language, shift, letters (the current set),
    // symbols, space.
    let icon_key = |x: f32, icon: Icon| {
        let key = c.rect(x, 589.0, 85.0, 46.0);
        c.fill(key, 4.0, KEY);
        let area = Rect::from_center_size(key.center(), Vec2::splat(c.len(32.0)));
        c.icon(icon, area, INK);
    };
    icon_key(89.0, Icon::Globe);
    icon_key(178.0, Icon::Shift);
    let letters = c.rect(267.0, 589.0, 85.0, 46.0);
    c.fill(letters, 4.0, KEY);
    let abc = c.text(
        letters.center(),
        Align2::CENTER_CENTER,
        "ABC",
        KEY_TEXT,
        ACCENT,
    );
    // Underlined .25em below the letters.
    let underline = Rect::from_min_size(
        pos2(abc.left(), abc.bottom() + c.len(1.0)),
        vec2(abc.width(), c.len(1.5)),
    );
    c.fill(underline, 0.0, ACCENT);
    let symbols = c.rect(356.0, 589.0, 85.0, 46.0);
    c.fill(symbols, 4.0, KEY);
    c.text(
        symbols.center(),
        Align2::CENTER_CENTER,
        "#+=",
        KEY_TEXT,
        INK,
    );
    space_key(c, texts.console("space"));

    // The column on the right: backspace, Enter (unavailable), OK.
    let back = c.rect(1078.0, 380.0, 113.0, 47.0);
    c.fill(back, 4.0, KEY);
    let icon = Rect::from_center_size(back.center(), Vec2::splat(c.len(32.0)));
    c.icon(Icon::Backspace, icon, INK);
    c.badge(back, "B", INK, DARK_INK);
    let enter = c.rect(1078.0, 431.0, 113.0, 96.0);
    c.fill(enter, 4.0, KEY_DISABLED);
    c.text(
        enter.center(),
        Align2::CENTER_CENTER,
        texts.console("enterKey"),
        KEY_TEXT,
        KEY_DISABLED_INK,
    );
    let ok = c.rect(1078.0, 531.0, 113.0, 104.0);
    c.cursor(ok, Ring::Tight, KEY_BLUE);
    c.fill(ok, 4.0, KEY_BLUE);
    c.text(
        ok.center(),
        Align2::CENTER_CENTER,
        texts.console("kbOk"),
        KEY_TEXT,
        DARK_INK,
    );
    c.badge(ok, "+", DARK_INK, KEY_BLUE_BADGE_INK);

    c.footer(
        &[
            (STICK, texts.console("caps")),
            ("X", texts.console("quit")),
            ("A", texts.console("enter")),
        ],
        false,
    );
}

/// The framed password, ten dots and the caret, and its counter.
fn password_box(c: &Canvas) {
    let frame = c.rect(86.0, 54.0, 1108.0, 187.0);
    c.painter.rect_stroke(
        frame,
        c.len(9.6),
        Stroke::new(c.len(2.0), INK),
        StrokeKind::Inside,
    );
    // Inside the .125em border and the 1.3em × 1em padding, at the top.
    let (left, top) = (86.0 + 2.0 + 16.0, 54.0 + 2.0 + 20.8);
    let (dot, gap) = (22.4, 2.56);
    let count = 10;
    for i in 0..count {
        let x = left + dot / 2.0 + i as f32 * (dot + gap);
        c.painter
            .circle_filled(c.at(x, top + dot / 2.0), c.len(dot / 2.0), PASSWORD_DOT);
    }
    let dots = count as f32 * dot + (count - 1) as f32 * gap;
    c.fill(c.rect(left + dots + 1.6, top, 2.72, 28.8), 0.0, ACCENT);
    c.text(
        c.at(1194.0, 259.0),
        Align2::RIGHT_CENTER,
        "10/64",
        20.0,
        INK,
    );
}

/// "Show": an empty checkbox and its label, centred over the keys.
fn show_checkbox(c: &Canvas, label: &str) {
    let galley = c
        .painter
        .layout_no_wrap(label.to_owned(), FontId::proportional(c.len(20.8)), INK);
    let (side, gap) = (c.len(30.4), c.len(9.6));
    let centre = c.at(710.0, 339.0);
    let left = centre.x - (side + gap + galley.size().x) / 2.0;
    let check = Rect::from_min_size(pos2(left, centre.y - side / 2.0), Vec2::splat(side));
    c.painter.rect_stroke(
        check,
        c.len(4.0),
        Stroke::new(c.len(1.6), CHECKBOX),
        StrokeKind::Inside,
    );
    let text = pos2(check.right() + gap, centre.y - galley.size().y / 2.0);
    c.painter.galley(text, galley, INK);
}

/// The space bar: its label and, raised beside it, the Y button.
fn space_key(c: &Canvas, label: &str) {
    let key = c.rect(445.0, 589.0, 622.0, 46.0);
    c.fill(key, 4.0, KEY);
    let galley =
        c.painter
            .layout_no_wrap(label.to_owned(), FontId::proportional(c.len(KEY_TEXT)), INK);
    // A .9em badge, .15em after the label.
    let (gap, badge) = (c.len(2.4), c.len(14.4));
    let left = key.center().x - (galley.size().x + gap + badge) / 2.0;
    let text = pos2(left, key.center().y - galley.size().y / 2.0);
    let right = text.x + galley.size().x;
    c.painter.galley(text, galley, INK);
    let centre = pos2(right + gap + badge / 2.0, key.center().y - c.len(5.0));
    c.painter.circle_filled(centre, badge / 2.0, INK);
    c.bold(centre, "Y", 11.2, DARK_INK);
}
