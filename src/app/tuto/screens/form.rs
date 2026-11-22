//! The console's manual-setup form: its rows, which [`rows`] works out
//! without drawing, scrolled inside a viewport, the Save button, and the
//! pop-up list or the dialog drawn over them.

use super::{
    ACCENT, CURSOR_FILL, Canvas, DARK_INK, INK, KEY_BLUE, ROW_SEPARATOR, Ring, SCREEN_RADIUS,
    SCROLLBAR, SECTION_BAR,
};
use crate::app::tuto::steps::{FormState, Link, Mode, Popup, Screen, Values, form_state, pad_ip};
use crate::app::tuto::texts::Texts;
use eframe::egui;
use egui::{Align2, Color32, Rect, Stroke, pos2};
use std::net::Ipv4Addr;

const DISABLED_LABEL: Color32 = super::rgb(0x6a6a6a);
const DISABLED_VALUE: Color32 = super::rgb(0x2a6888);
const TOGGLE_ON: Color32 = super::rgb(0x1aa8ee);
const TOGGLE_KNOB: Color32 = Color32::WHITE;
const RADIO_RING: Color32 = super::rgb(0x7a7a7a);
const RADIO_DOT: Color32 = Color32::WHITE;
/// The veil over the form behind the dialog, `rgba(0, 0, 0, .62)`.
const OVERLAY: Color32 = Color32::from_black_alpha(158);
const DIALOG: Color32 = super::rgb(0x262628);

/// The viewport the rows scroll in, on the grid.
const VIEW_TOP: f32 = 95.0;
const VIEW_W: f32 = 850.0;
const VIEW_H: f32 = 545.0;
/// The space above the first row and below the last one.
const PAD_TOP: f32 = 33.0;
const PAD_BOTTOM: f32 = 30.0;
/// The column of the rows (`left: 6em; width: 41.625em`) and the indent
/// of the address rows under their setting (`margin-left: 2.625em`).
const ROWS_LEFT: f32 = 96.0;
const ROWS_W: f32 = 666.0;
const SUB_INDENT: f32 = 42.0;
/// Each row's inner padding, left and right.
const ROW_PAD: f32 = 16.0;
const LABEL_SIZE: f32 = 23.0;

/// What a line of the form is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A setting.
    Row,
    /// A setting indented under the one above it.
    Sub,
    /// A section title.
    Section,
    /// Empty space between settings.
    Gap,
}

impl Kind {
    /// Its height on the grid.
    fn height(self) -> f32 {
        match self {
            Kind::Row | Kind::Sub => 75.0,
            Kind::Section => 86.0,
            Kind::Gap => 55.0,
        }
    }
}

/// What a row shows on its right.
#[derive(Clone, Debug, PartialEq)]
enum Right {
    Nothing,
    /// A value as typed in: a name, an address.
    Text(String),
    /// A value that is a console label (its key).
    Label(&'static str),
    /// A hidden password, as so many dots.
    Dots(usize),
    /// An on/off switch.
    Toggle(bool),
}

/// One line of the form.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// The id the steps name it by (`top`, `focus`).
    id: &'static str,
    kind: Kind,
    /// The console label's key; empty for a gap.
    label: &'static str,
    right: Right,
    disabled: bool,
    /// Its top, from the top of the first row.
    y: f32,
}

/// The lines of the form in `state`, stacked from 0, as `formRows` lists
/// them. Addresses are zero-padded, as the console shows them, and an
/// address not yet typed in reads as zeros. The cable's form has no
/// connection name and no access point: it starts at the IP address.
fn rows(state: FormState, values: &Values, mode: Mode, link: Link) -> Vec<Row> {
    let row = |id, kind, label, right| Row {
        id,
        kind,
        label,
        right,
        disabled: false,
        y: 0.0,
    };
    let text_if = |shown: bool, text: &str| {
        if shown {
            Right::Text(text.to_owned())
        } else {
            Right::Nothing
        }
    };
    let address =
        |shown: bool, ip| Right::Text(pad_ip(if shown { ip } else { Ipv4Addr::UNSPECIFIED }));
    let manual_or_automatic =
        |manual: bool| Right::Label(if manual { "manual" } else { "automatic" });
    // Without Internet the console is sent to a gateway that leads nowhere.
    let gateway = match mode {
        Mode::Offline => values.fake_gateway,
        Mode::Auto | Mode::Static => values.gateway,
    };

    let mut rows = Vec::new();
    if link == Link::Wifi {
        rows.extend([
            row(
                "connectionName",
                Kind::Row,
                "connectionName",
                text_if(state.name, values.connection_name),
            ),
            row("accessPoint", Kind::Section, "accessPoint", Right::Nothing),
            row("ssid", Kind::Row, "ssid", text_if(state.ssid, values.ssid)),
            row(
                "security",
                Kind::Row,
                "security",
                if state.wpa2 {
                    Right::Text("WPA2-Personal".to_owned())
                } else {
                    Right::Label("securityNone")
                },
            ),
            Row {
                disabled: !state.wpa2,
                ..row(
                    "password",
                    Kind::Row,
                    "password",
                    if state.pwd {
                        Right::Dots(5)
                    } else {
                        Right::Nothing
                    },
                )
            },
            row("hidden", Kind::Row, "hiddenNetworks", Right::Toggle(false)),
        ]);
    }
    rows.extend([
        row("ipAddress", Kind::Section, "ipAddress", Right::Nothing),
        row(
            "ipv6",
            Kind::Row,
            "ipv6Connection",
            Right::Toggle(state.ipv6),
        ),
        row(
            "ipv4",
            Kind::Row,
            "ipv4Settings",
            manual_or_automatic(state.ip_manual),
        ),
    ]);
    if state.ip_manual {
        rows.extend([
            row(
                "staticIp",
                Kind::Sub,
                "ipAddressV4",
                address(state.ia, values.static_ip),
            ),
            row(
                "subnetMask",
                Kind::Sub,
                "subnetMask",
                address(state.im, values.subnet_mask),
            ),
            row(
                "gateway",
                Kind::Sub,
                "gatewayV4",
                address(state.ig, gateway),
            ),
        ]);
    }
    rows.extend([
        row("dns", Kind::Section, "dns", Right::Nothing),
        row(
            "dnsSettings",
            Kind::Row,
            "dnsSettings",
            manual_or_automatic(state.dns_manual),
        ),
    ]);
    if state.dns_manual {
        let v6 = |id, label| Row {
            disabled: true,
            ..row(id, Kind::Sub, label, Right::Text("::".to_owned()))
        };
        rows.extend([
            row(
                "dnsPrimary",
                Kind::Sub,
                "dnsPrimaryV4",
                address(state.p, values.dns_primary),
            ),
            // The assistant never suggests a secondary DNS.
            row(
                "dnsSecondary",
                Kind::Sub,
                "dnsSecondaryV4",
                address(false, Ipv4Addr::UNSPECIFIED),
            ),
            v6("dnsPrimaryV6", "dnsPrimaryV6"),
            v6("dnsSecondaryV6", "dnsSecondaryV6"),
        ]);
    }
    rows.extend([
        row("proxy", Kind::Section, "proxy", Right::Nothing),
        row(
            "proxySettings",
            Kind::Row,
            "proxySettings",
            Right::Toggle(false),
        ),
        row("gap1", Kind::Gap, "", Right::Nothing),
        row("mtu", Kind::Row, "mtu", Right::Text("1400".to_owned())),
        row("gap2", Kind::Gap, "", Right::Nothing),
        row(
            "autoConnect",
            Kind::Row,
            "autoConnect",
            Right::Toggle(state.auto_connect),
        ),
    ]);
    let mut y = 0.0;
    for row in &mut rows {
        row.y = y;
        y += row.kind.height();
    }
    rows
}

/// The height of all the rows.
fn total(rows: &[Row]) -> f32 {
    rows.last().map_or(0.0, |last| last.y + last.kind.height())
}

/// How far the rows scroll at most.
fn max_scroll(rows: &[Row]) -> f32 {
    (PAD_TOP + total(rows) + PAD_BOTTOM - VIEW_H).max(0.0)
}

/// How far the rows are scrolled for `top`: that row just under the top
/// of the viewport, `"end"` the bottom, nothing (or an unknown row) the
/// start.
fn scroll(rows: &[Row], top: Option<&str>) -> f32 {
    match top {
        Some("end") => max_scroll(rows),
        Some(id) => rows
            .iter()
            .find(|r| r.id == id)
            .map_or(0.0, |r| (PAD_TOP + r.y - 10.0).min(max_scroll(rows))),
        None => 0.0,
    }
}

/// The form of a [`Screen::Form`] step: "Paramétrage manuel" on Wi-Fi,
/// the wired connection's own settings on the cable.
pub(super) fn draw(
    c: &Canvas,
    screen: &Screen,
    texts: &Texts,
    values: &Values,
    mode: Mode,
    link: Link,
) {
    let Screen::Form {
        lvl,
        top,
        focus,
        popup,
        dialog_saved,
    } = *screen
    else {
        return;
    };
    let rows = rows(form_state(lvl, mode), values, mode, link);
    let scroll = scroll(&rows, top);
    let screen_y = |row: &Row| VIEW_TOP + PAD_TOP - scroll + row.y;

    let title = match link {
        Link::Wifi => "manualSetup",
        Link::Wired => "wiredConnection",
    };
    c.header(texts.console(title), false);

    // The rows, clipped to the viewport so that the scrolled-out ones
    // stay off the header and footer.
    let view = Canvas {
        painter: c
            .painter
            .with_clip_rect(c.rect(0.0, VIEW_TOP, VIEW_W, VIEW_H)),
        origin: c.origin,
        scale: c.scale,
    };
    for (i, row) in rows.iter().enumerate() {
        let y = screen_y(row);
        if y + row.kind.height() < VIEW_TOP || y > VIEW_TOP + VIEW_H {
            continue;
        }
        let look = if focus != Some(row.id) || dialog_saved {
            Look::Plain
        } else if popup.is_some() {
            Look::Parent
        } else {
            Look::Cursor
        };
        // A row opens with a rule of its own after a title or a gap.
        let ruled = i == 0 || matches!(rows[i - 1].kind, Kind::Section | Kind::Gap);
        draw_row(&view, texts, row, y, ruled, look);
    }

    // The scrollbar, its thumb as tall as the share of the rows in view.
    let full = PAD_TOP + total(&rows) + PAD_BOTTOM;
    let thumb = (VIEW_H * VIEW_H / full).max(60.0);
    let max = max_scroll(&rows);
    let progress = if max > 0.0 { scroll / max } else { 0.0 };
    let thumb_y = VIEW_TOP + (VIEW_H - thumb) * progress;
    c.fill(c.rect(846.0, thumb_y, 3.0, thumb), 1.5, SCROLLBAR);
    c.line(858.0, 95.0, 1.0, 540.0);

    let save = c.rect(899.0, 532.0, 287.0, 74.0);
    c.fill(save, 4.0, KEY_BLUE);
    c.text(
        save.center(),
        Align2::CENTER_CENTER,
        texts.console("save"),
        22.0,
        DARK_INK,
    );

    if let Some(popup) = popup {
        // The list sits beside its row, kept inside the viewport.
        let anchor = rows
            .iter()
            .find(|r| Some(r.id) == focus)
            .map_or(VIEW_TOP + VIEW_H / 2.0 - Kind::Row.height() / 2.0, |r| {
                screen_y(r)
            });
        draw_popup(c, texts, popup, anchor);
    }
    if dialog_saved {
        draw_saved(c, texts);
    }
    c.footer(
        &[("B", texts.console("back")), ("A", texts.console("ok"))],
        true,
    );
}

/// How a row stands out.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    /// Under the console's cursor.
    Cursor,
    /// Outlined: its pop-up list is open.
    Parent,
}

/// A line of the form whose top is at `y` on the grid.
fn draw_row(c: &Canvas, texts: &Texts, row: &Row, y: f32, ruled: bool, look: Look) {
    let height = row.kind.height();
    let left = match row.kind {
        Kind::Sub => ROWS_LEFT + SUB_INDENT,
        _ => ROWS_LEFT,
    };
    let width = ROWS_LEFT + ROWS_W - left;
    match row.kind {
        Kind::Gap => return,
        Kind::Section => {
            // A 1.2em title over a .17em bar, 1.35em above the bottom.
            let bottom = y + height - 21.6;
            c.fill(c.rect(left, bottom - 19.2, 3.264, 19.2), 0.0, SECTION_BAR);
            c.text(
                c.at(left + 3.264 + 9.6, bottom - 9.6),
                Align2::LEFT_CENTER,
                texts.console(row.label),
                19.2,
                INK,
            );
            return;
        }
        Kind::Row | Kind::Sub => {}
    }

    let area = c.rect(left, y, width, height);
    match look {
        Look::Cursor => c.cursor(area, Ring::Wide, CURSOR_FILL),
        Look::Parent => c.parent(area),
        Look::Plain => {}
    }
    if ruled {
        c.fill(c.rect(left, y, width, 1.0), 0.0, ROW_SEPARATOR);
    }
    c.fill(
        c.rect(left, y + height - 1.0, width, 1.0),
        0.0,
        ROW_SEPARATOR,
    );

    let middle = y + height / 2.0;
    let (label, value) = if row.disabled {
        (DISABLED_LABEL, DISABLED_VALUE)
    } else {
        (INK, ACCENT)
    };
    c.text(
        c.at(left + ROW_PAD, middle),
        Align2::LEFT_CENTER,
        texts.console(row.label),
        LABEL_SIZE,
        label,
    );
    let right = left + width - ROW_PAD;
    match &row.right {
        Right::Nothing => {}
        Right::Text(text) => {
            c.text(
                c.at(right, middle),
                Align2::RIGHT_CENTER,
                text,
                LABEL_SIZE,
                value,
            );
        }
        Right::Label(key) => {
            c.text(
                c.at(right, middle),
                Align2::RIGHT_CENTER,
                texts.console(key),
                LABEL_SIZE,
                value,
            );
        }
        Right::Dots(count) => {
            // .56em dots, .16em apart, in the value's 23 px.
            let (dot, gap) = (12.88, 3.68);
            for i in 0..*count {
                let x = right - dot / 2.0 - i as f32 * (dot + gap);
                c.painter
                    .circle_filled(c.at(x, middle), c.len(dot / 2.0), value);
            }
        }
        Right::Toggle(on) => {
            // A 3.125em × 1.7em track and a 1.3em knob, .2em in.
            let track = c.rect(right - 50.0, middle - 13.6, 50.0, 27.2);
            c.fill(track, 13.6, if *on { TOGGLE_ON } else { SCROLLBAR });
            let knob_x = if *on { 26.0 } else { 3.2 } + 10.4;
            c.painter.circle_filled(
                c.at(right - 50.0 + knob_x, middle),
                c.len(10.4),
                TOGGLE_KNOB,
            );
        }
    }
}

/// The pop-up list of `popup`, beside the row whose top is at `row_y`,
/// the current choice selected.
fn draw_popup(c: &Canvas, texts: &Texts, popup: Popup, row_y: f32) {
    let (options, selected): (Vec<&str>, usize) = match popup {
        Popup::Security => (
            vec![
                texts.console("securityNone"),
                "WPA-Personal",
                "WPA2-Personal",
                "WPA3-Personal",
            ],
            2,
        ),
        Popup::Ipv4 | Popup::Dns => (vec![texts.console("automatic"), texts.console("manual")], 1),
    };
    let (option_h, padding) = (62.0, 8.0);
    let height = options.len() as f32 * option_h + 2.0 * padding;
    let centred = row_y + Kind::Row.height() / 2.0 - height / 2.0;
    let y = centred.min(VIEW_TOP + VIEW_H - height - 5.0).max(100.0);
    c.popup(c.rect(423.0, y, 350.0, height));

    for (i, option) in options.iter().enumerate() {
        let item = c.rect(
            423.0 + padding,
            y + padding + i as f32 * option_h,
            350.0 - 2.0 * padding,
            option_h,
        );
        let chosen = i == selected;
        if chosen {
            c.cursor(item, Ring::Snug(9.6), CURSOR_FILL);
        }
        c.text(
            pos2(item.left() + c.len(25.6), item.center().y),
            Align2::LEFT_CENTER,
            option,
            LABEL_SIZE,
            if chosen { ACCENT } else { INK },
        );
        // A 2em radio, .9em from the right.
        let radio = pos2(item.right() - c.len(14.4 + 16.0), item.center().y);
        if chosen {
            c.painter.circle_filled(radio, c.len(16.0), ACCENT);
            c.painter.circle_filled(radio, c.len(4.8), RADIO_DOT);
        } else {
            c.painter
                .circle_stroke(radio, c.len(15.0), Stroke::new(c.len(2.0), RADIO_RING));
        }
    }
}

/// The "settings saved" dialog over the dimmed form, its OK selected.
fn draw_saved(c: &Canvas, texts: &Texts) {
    let screen: Rect = c.rect(0.0, 0.0, 1280.0, 720.0);
    c.painter.rect_filled(screen, SCREEN_RADIUS, OVERLAY);
    let dialog = c.rect(283.0, 219.0, 714.0, 284.0);
    c.fill(dialog, 11.2, DIALOG);
    // The message fills what the 4.9em button leaves.
    let button_h = 78.4;
    let message = c.rect(283.0, 219.0, 714.0, 284.0 - button_h);
    c.text(
        message.center(),
        Align2::CENTER_CENTER,
        texts.console("saved"),
        20.8,
        INK,
    );
    let button = c.rect(283.0, 219.0 + 284.0 - button_h, 714.0, button_h);
    c.cursor(button, Ring::Snug(8.8), CURSOR_FILL);
    c.text(
        button.center(),
        Align2::CENTER_CENTER,
        texts.console("ok"),
        22.0,
        ACCENT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> Values {
        Values::for_pc([192, 168, 1, 27].into())
    }

    fn model(lvl: u8, mode: Mode) -> Vec<Row> {
        rows(form_state(lvl, mode), &values(), mode, Link::Wifi)
    }

    #[test]
    fn the_wired_form_starts_at_the_ip_address_section() {
        let wired = rows(
            form_state(5, Mode::Auto),
            &values(),
            Mode::Auto,
            Link::Wired,
        );
        let wifi = model(5, Mode::Auto);
        assert_eq!(wired.first().map(|r| r.id), Some("ipAddress"));
        for id in [
            "connectionName",
            "accessPoint",
            "ssid",
            "security",
            "password",
            "hidden",
        ] {
            assert!(!ids(&wired).contains(&id), "{id}");
        }
        // The rest is the Wi-Fi form, moved up.
        let from = ids(&wifi).iter().position(|&id| id == "ipAddress").unwrap();
        assert_eq!(ids(&wired), ids(&wifi)[from..]);
        assert_eq!(wired[0].y, 0.0);
        // Anchors on rows the cable form lacks leave it unscrolled.
        assert_eq!(scroll(&wired, Some("security")), 0.0);
        assert_eq!(scroll(&wired, Some("password")), 0.0);
        assert_eq!(scroll(&wired, Some("end")), max_scroll(&wired));
    }

    fn ids(rows: &[Row]) -> Vec<&'static str> {
        rows.iter().map(|r| r.id).collect()
    }

    fn right(rows: &[Row], id: &str) -> Right {
        rows.iter().find(|r| r.id == id).unwrap().right.clone()
    }

    #[test]
    fn the_automatic_form_has_no_address_rows() {
        let rows = model(5, Mode::Auto);
        assert_eq!(
            ids(&rows),
            [
                "connectionName",
                "accessPoint",
                "ssid",
                "security",
                "password",
                "hidden",
                "ipAddress",
                "ipv6",
                "ipv4",
                "dns",
                "dnsSettings",
                "proxy",
                "proxySettings",
                "gap1",
                "mtu",
                "gap2",
                "autoConnect",
            ]
        );
        assert_eq!(right(&rows, "ipv4"), Right::Label("automatic"));
        assert_eq!(right(&rows, "ipv6"), Right::Toggle(false));
        assert_eq!(right(&rows, "password"), Right::Dots(5));
        assert_eq!(
            right(&rows, "security"),
            Right::Text("WPA2-Personal".into())
        );
    }

    #[test]
    fn rows_stack_by_their_heights() {
        let rows = model(5, Mode::Auto);
        let ys: Vec<f32> = rows.iter().take(4).map(|r| r.y).collect();
        assert_eq!(ys, [0.0, 75.0, 161.0, 236.0]);
        assert_eq!(total(&rows), 1279.0);
        // 33 above the rows, 30 below, in a 545 high viewport.
        assert_eq!(max_scroll(&rows), 797.0);
    }

    #[test]
    fn an_empty_form_shows_no_values_and_a_disabled_password() {
        let rows = model(1, Mode::Auto);
        assert_eq!(
            right(&rows, "connectionName"),
            Right::Text("Switch-DNS".into())
        );
        assert_eq!(right(&rows, "ssid"), Right::Nothing);
        assert_eq!(right(&rows, "security"), Right::Label("securityNone"));
        assert_eq!(right(&rows, "password"), Right::Nothing);
        assert!(rows.iter().find(|r| r.id == "password").unwrap().disabled);
        assert_eq!(right(&rows, "ipv6"), Right::Toggle(true));
        assert_eq!(right(&rows, "autoConnect"), Right::Toggle(true));
    }

    #[test]
    fn a_fixed_address_shows_its_padded_values_and_the_gateway_of_its_mode() {
        let rows = model(9, Mode::Static);
        assert_eq!(
            right(&rows, "staticIp"),
            Right::Text("192.168.001.050".into())
        );
        assert_eq!(
            right(&rows, "subnetMask"),
            Right::Text("255.255.255.000".into())
        );
        assert_eq!(
            right(&rows, "gateway"),
            Right::Text("192.168.001.001".into())
        );
        let offline = model(9, Mode::Offline);
        assert_eq!(
            right(&offline, "gateway"),
            Right::Text("192.168.001.250".into())
        );
        let early = model(7, Mode::Offline);
        // The cable's form shows the same addresses.
        let wired = super::rows(
            form_state(9, Mode::Offline),
            &values(),
            Mode::Offline,
            Link::Wired,
        );
        assert_eq!(
            right(&wired, "gateway"),
            Right::Text("192.168.001.250".into())
        );
        assert_eq!(
            right(&early, "subnetMask"),
            Right::Text("000.000.000.000".into())
        );
        assert_eq!(right(&early, "dnsSettings"), Right::Label("manual"));
    }

    #[test]
    fn manual_dns_rows_show_the_console_values() {
        let rows = model(13, Mode::Auto);
        assert_eq!(
            right(&rows, "dnsPrimary"),
            Right::Text("192.168.001.027".into())
        );
        // No secondary DNS is ever suggested: the console shows an
        // empty one as zeros.
        assert_eq!(
            right(&rows, "dnsSecondary"),
            Right::Text("000.000.000.000".into())
        );
        let v6 = rows.iter().find(|r| r.id == "dnsPrimaryV6").unwrap();
        assert!(v6.disabled && v6.right == Right::Text("::".into()));
        assert_eq!(right(&rows, "autoConnect"), Right::Toggle(false));
        assert!(!ids(&model(9, Mode::Auto)).contains(&"dnsPrimary"));
    }

    #[test]
    fn the_scroll_puts_the_top_row_just_under_the_viewport_edge() {
        let rows = model(5, Mode::Auto);
        assert_eq!(scroll(&rows, None), 0.0);
        assert_eq!(scroll(&rows, Some("end")), max_scroll(&rows));
        // `security` sits at 236: 33 + 236 - 10.
        assert_eq!(scroll(&rows, Some("security")), 259.0);
        assert_eq!(scroll(&rows, Some("autoConnect")), max_scroll(&rows));
        assert_eq!(scroll(&rows, Some("nowhere")), 0.0);
        assert!(PAD_TOP + total(&rows) + PAD_BOTTOM - VIEW_H == max_scroll(&rows));
    }
}
