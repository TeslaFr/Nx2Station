//! The console screens of the tutorial, drawn natively. Every position,
//! size and colour is given on the console's 1280 × 720 layout grid;
//! [`Canvas`] maps that grid onto whatever rectangle the assistant gives
//! the screen.
//!
//! The console screen is dark whatever the app's theme, so this module
//! (this file, `form.rs` and `keyboard.rs`), and only it, names its own
//! colours.

mod form;
mod keyboard;

use super::steps::{Field, Link, Mode, Screen, Values, WiredItem};
use super::texts::Texts;
use eframe::egui;
use egui::epaint::{CubicBezierShape, Mesh, PathShape, PathStroke, RoundedRect, Shadow};
use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    pos2, vec2,
};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The corners of the screen, in points whatever its size, as on the page.
const SCREEN_RADIUS: f32 = 6.0;
/// The screen behind the menus.
const SCREEN: Color32 = rgb(0x121212);
/// The backdrop of the keypad and keyboard: the console's dark radial
/// gradient, flattened.
const BACKDROP: Color32 = rgb(0x0b0b0c);
const INK: Color32 = rgb(0xf0f0f0);
/// Text on a light or blue surface: glyphs, badges, the blue key.
const DARK_INK: Color32 = rgb(0x111111);
const ACCENT: Color32 = rgb(0x29b6f6);
const SEPARATOR: Color32 = rgb(0x444444);
const ROW_SEPARATOR: Color32 = rgb(0x3a3a3a);
const MUTED: Color32 = rgb(0xb5b5b5);
const HIGHLIGHT_ROW: Color32 = rgb(0x262628);
const SECTION_BAR: Color32 = rgb(0xeeeeee);
const HELP_RING: Color32 = rgb(0xdddddd);
const SCROLLBAR: Color32 = rgb(0x5a5a5c);
const STATUS_ICON: Color32 = rgb(0xbbbbbb);
const BATTERY_LEVEL: Color32 = rgb(0x4cd964);
const DOCK: Color32 = rgb(0x2a2a2d);
const DOCK_MONO: Color32 = rgb(0xc8c8c8);
const AVATAR_RING: Color32 = rgb(0x3a3a3a);
const PANEL: Color32 = rgb(0x2b2b2e);
const KEY: Color32 = rgb(0x3d3d41);
const KEY_BLUE: Color32 = rgb(0x18aef0);
const ONLINE_RED: Color32 = rgb(0xe4252b);
const ONLINE_STAR: Color32 = Color32::WHITE;
/// The letter of the badge on the blue key, white on black.
const KEY_BLUE_BADGE_INK: Color32 = Color32::WHITE;
/// The dock of the home menu, left to right, each icon in its colour
/// from the SVGs (the online icon brings its own red and white).
const DOCK_ICONS: [(Icon, Color32); 10] = [
    (Icon::Online, ONLINE_STAR),
    (Icon::Chat, rgb(0xf0892b)),
    (Icon::News, rgb(0x2fb24c)),
    (Icon::Shop, rgb(0xf0602b)),
    (Icon::Album, rgb(0x3b8ff0)),
    (Icon::Cards, rgb(0x20b7c8)),
    (Icon::Controller, rgb(0xbdbdbd)),
    (Icon::Device, rgb(0xbdbdbd)),
    (Icon::Gear, DOCK_MONO),
    (Icon::Power, DOCK_MONO),
];

/// The selection cursor: a fill behind the item, a ring in a conic
/// gradient and a blue glow (`rgba(120, 165, 255, .5)`, premultiplied).
const CURSOR_FILL: Color32 = rgb(0x303034);
const CURSOR_FILL_ROUND: Color32 = rgb(0x1f1f22);
const CURSOR_GLOW: Color32 = Color32::from_rgba_premultiplied(60, 83, 128, 128);
const CURSOR_RING: [Color32; 7] = [
    rgb(0x4aa3ff),
    rgb(0xa48dff),
    rgb(0xf5b4ea),
    rgb(0xffffff),
    rgb(0xa6e6ff),
    rgb(0x3d8bff),
    rgb(0x4aa3ff),
];

/// The game tiles and the avatars of the home menu: flat colours that
/// stand for the console's gradients.
const TILES: [Color32; 5] = [
    rgb(0xd9472f),
    rgb(0xd96a8d),
    rgb(0xe8e2d6),
    rgb(0x161616),
    rgb(0x3fa34d),
];
const TILE_SUN: Color32 = rgb(0xffd35c);
const TILE_GLARE: Color32 = Color32::from_rgba_premultiplied(128, 128, 128, 128);
const TILE_RING: Color32 = rgb(0xc7b98f);
const TILE_RED: Color32 = rgb(0xe8392b);
const TILE_FLOOR: Color32 = rgb(0x222222);
const AVATARS: [(Color32, Color32); 2] = [
    (rgb(0x356645), rgb(0xf3d9b8)),
    (rgb(0x3f4fa0), rgb(0xf6dcc0)),
];

/// The outline of the item whose pop-up list or menu is open.
const PARENT_RING: Color32 = rgb(0x1f4b70);
/// The pop-up lists and menus: their surface, edge and shadow
/// (`0 .6em 1.8em rgba(0, 0, 0, .55)`).
const POPUP: Color32 = rgb(0x2a2a2d);
const POPUP_BORDER: Color32 = rgb(0x3e3e42);
const POPUP_SHADOW: Color32 = Color32::from_black_alpha(140);

/// The glyph of the footer drawn as the left stick rather than a button.
const STICK: &str = "stick";

/// Draws the screen of a step in a 16:9 rectangle `width` wide and
/// returns that rectangle. The link picks the form: the cable has no
/// access point settings.
pub fn show(
    ui: &mut egui::Ui,
    width: f32,
    screen: &Screen,
    texts: &Texts,
    values: &Values,
    mode: Mode,
    link: Link,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0), egui::Sense::hover());
    let canvas = Canvas {
        painter: ui.painter_at(rect),
        origin: rect.min,
        scale: width / 1280.0,
    };
    canvas.painter.rect_filled(rect, SCREEN_RADIUS, SCREEN);
    match *screen {
        Screen::Home => home(&canvas, texts),
        Screen::Settings => settings(&canvas, texts),
        Screen::Networks { with_new, menu } => networks(&canvas, texts, values, with_new, menu),
        Screen::Keypad { field } => keypad(&canvas, texts, values, field),
        Screen::Keyboard { field } => keyboard::draw(&canvas, texts, values, field),
        Screen::Form { .. } => form::draw(&canvas, screen, texts, values, mode, link),
    }
    rect
}

/// Where a screen is drawn: the painter, clipped to the screen, and the
/// mapping from the console's 1280 × 720 layout grid.
struct Canvas {
    painter: egui::Painter,
    origin: Pos2,
    scale: f32,
}

/// How far the cursor ring stands out of its item.
#[derive(Clone, Copy)]
enum Ring {
    /// Menu rows: wider than tall (`inset: -.22em -.5em`).
    Wide,
    /// Keys: the same all round (`inset: -.25em`).
    Tight,
    /// The round dock icons.
    Round,
    /// Pop-up options and dialog buttons: just outside the item
    /// (`inset: -.1em`), with corners of this radius.
    Snug(f32),
}

/// The line icons of the console, drawn from 24 × 24 line paths.
#[derive(Clone, Copy)]
enum Icon {
    Wifi,
    Lock,
    Gear,
    Power,
    Battery,
    Backspace,
    Online,
    Chat,
    News,
    Shop,
    Album,
    Cards,
    Controller,
    Device,
    Globe,
    Shift,
}

impl Canvas {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w, h) * self.scale)
    }

    /// A length of the grid, on screen.
    fn len(&self, grid: f32) -> f32 {
        grid * self.scale
    }

    fn fill(&self, rect: Rect, radius: f32, colour: Color32) {
        self.painter.rect_filled(rect, self.len(radius), colour);
    }

    /// A 1 px separator (`.swt-line`).
    fn line(&self, x: f32, y: f32, w: f32, h: f32) {
        self.fill(self.rect(x, y, w, h), 0.0, SEPARATOR);
    }

    /// Text of `size` grid pixels; an `em`, as the cursor rings count
    /// it, is 16 of them.
    fn text(&self, pos: Pos2, align: Align2, text: &str, size: f32, colour: Color32) -> Rect {
        let font = FontId::proportional(self.len(size));
        self.painter.text(pos, align, text, font, colour)
    }

    /// The bold letters of glyphs and badges.
    fn bold(&self, pos: Pos2, text: &str, size: f32, colour: Color32) -> Rect {
        let font = FontId::new(self.len(size), FontFamily::Name("semibold".into()));
        self.painter
            .text(pos, Align2::CENTER_CENTER, text, font, colour)
    }

    /// The title of a settings page and the rule under it.
    fn header(&self, title: &str, gear: bool) {
        let mut x = 80.0;
        if gear {
            // A 2.1em icon, then a .5em gap.
            self.icon(Icon::Gear, self.rect(x, 32.2, 33.6, 33.6), INK);
            x += 33.6 + 8.0;
        }
        self.text(self.at(x, 49.0), Align2::LEFT_CENTER, title, 28.0, INK);
        self.line(48.0, 85.0, 1184.0, 1.0);
    }

    /// The controller hints, right-aligned at the bottom, over a rule
    /// when `rule` is set.
    fn footer(&self, hints: &[(&str, &str)], rule: bool) {
        if rule {
            self.line(48.0, 645.0, 1184.0, 1.0);
        }
        let mut right = self.at(1215.0, 680.0);
        for (glyph, label) in hints.iter().rev() {
            let label = self.text(right, Align2::RIGHT_CENTER, label, 22.0, INK);
            // A 1em glyph (22 px) and a .35em gap before the label.
            let centre = pos2(label.left() - self.len(7.7 + 11.0), right.y);
            self.glyph(centre, glyph);
            // The 1.5em gap to the next hint.
            right.x = centre.x - self.len(11.0 + 24.0);
        }
    }

    /// A controller button: a white disc with its letter, or the stick.
    fn glyph(&self, centre: Pos2, glyph: &str) {
        if glyph == STICK {
            let width = self.len(3.08);
            self.painter.circle_stroke(
                centre,
                self.len(11.0) - width / 2.0,
                Stroke::new(width, INK),
            );
            self.painter.circle_filled(centre, self.len(3.85), INK);
        } else {
            self.painter.circle_filled(centre, self.len(11.0), INK);
            self.bold(centre, glyph, 13.6, DARK_INK);
        }
    }

    /// The button a key answers to, in its top right corner.
    fn badge(&self, key: Rect, letter: &str, fill: Color32, ink: Color32) {
        let centre = key.right_top() + vec2(-14.8, 14.8) * self.scale;
        self.painter.circle_filled(centre, self.len(9.2), fill);
        self.bold(centre, letter, 11.2, ink);
    }

    /// The console's selection cursor around `item`: glow, `fill` behind
    /// the item, and the gradient ring. Drawn before the item itself.
    fn cursor(&self, item: Rect, ring: Ring, fill: Color32) {
        let (outer, radius) = match ring {
            Ring::Wide => (item.expand2(vec2(8.0, 3.52) * self.scale), self.len(9.6)),
            Ring::Tight => (item.expand(self.len(4.0)), self.len(7.2)),
            Ring::Round => {
                let outer = item.expand(self.len(4.8));
                (outer, outer.width() / 2.0)
            }
            Ring::Snug(radius) => (item.expand(self.len(1.6)), self.len(radius)),
        };
        let glow = Shadow {
            offset: [0, 0],
            blur: self.len(14.4).round().clamp(1.0, 255.0) as u8,
            spread: 0,
            color: CURSOR_GLOW,
        };
        self.painter.add(glow.as_shape(outer, radius));
        // The ring sits inside the cursor's box, as a CSS border does.
        let width = self.len(3.52);
        let mut points = Vec::new();
        egui::epaint::tessellator::path::rounded_rectangle(
            &mut points,
            RoundedRect::new(outer.shrink(width / 2.0), radius - width / 2.0),
        );
        self.painter.add(PathShape {
            points,
            closed: true,
            fill,
            stroke: PathStroke::new_uv(width, |bounds, pos| conic(bounds.center(), pos)),
        });
    }

    /// The dark-blue outline of an item whose pop-up is open over it.
    fn parent(&self, item: Rect) {
        self.painter.rect_stroke(
            item.expand2(vec2(8.0, 3.2) * self.scale),
            self.len(9.6),
            Stroke::new(self.len(2.24), PARENT_RING),
            StrokeKind::Inside,
        );
    }

    /// The surface of a pop-up list or menu, with its shadow and edge.
    fn popup(&self, frame: Rect) {
        let shadow = Shadow {
            offset: [0, self.len(9.6).round() as i8],
            blur: self.len(28.8).round().clamp(1.0, 255.0) as u8,
            spread: 0,
            color: POPUP_SHADOW,
        };
        self.painter.add(shadow.as_shape(frame, self.len(9.6)));
        self.fill(frame, 9.6, POPUP);
        self.painter.rect_stroke(
            frame,
            self.len(9.6),
            Stroke::new(self.len(1.0), POPUP_BORDER),
            StrokeKind::Inside,
        );
    }

    /// A text field of the keyboard or keypad whose top is at `top`:
    /// the value typed in, the caret after it, the underline.
    fn entry(&self, top: f32, value: &str) {
        let field = self.rect(250.0, top, 780.0, 54.0);
        let typed = self.text(
            field.left_bottom() + vec2(6.0, -6.0) * self.scale,
            Align2::LEFT_BOTTOM,
            value,
            34.4,
            INK,
        );
        let caret = Rect::from_min_size(
            pos2(typed.right() + self.len(1.6), self.at(0.0, top + 8.0).y),
            vec2(2.72, 38.4) * self.scale,
        );
        self.fill(caret, 0.0, ACCENT);
        self.fill(
            Rect::from_min_max(field.left_bottom() - vec2(0.0, self.len(2.0)), field.max),
            0.0,
            INK,
        );
    }

    /// The panel of the keyboard or keypad, from `top` to the bottom of
    /// the screen, whose corners its own follow.
    fn panel(&self, top: f32) {
        let radius = self.len(20.0) as u8;
        let corner = SCREEN_RADIUS as u8;
        self.painter.rect_filled(
            self.rect(0.0, top, 1280.0, 720.0 - top),
            CornerRadius {
                nw: radius,
                ne: radius,
                sw: corner,
                se: corner,
            },
            PANEL,
        );
    }

    /// One of the console's line icons, filling `rect` (a 24 × 24 box).
    fn icon(&self, icon: Icon, rect: Rect, colour: Color32) {
        let unit = rect.width() / 24.0;
        let p = |x: f32, y: f32| rect.min + vec2(x, y) * unit;
        let stroke = |width: f32| Stroke::new(width * unit, colour);
        let painter = &self.painter;
        let segment = |a: (f32, f32), b: (f32, f32), width: f32| {
            painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke(width));
        };
        let outline = |points: &[(f32, f32)], width: f32| {
            let points = points.iter().map(|&(x, y)| p(x, y)).collect();
            painter.add(Shape::closed_line(points, stroke(width)));
        };
        let frame = |x: f32, y: f32, w: f32, h: f32, r: f32, width: f32| {
            let area = Rect::from_min_size(p(x, y), vec2(w, h) * unit);
            painter.rect_stroke(area, r * unit, stroke(width), StrokeKind::Middle);
        };
        match icon {
            Icon::Wifi => {
                let centre = p(12.0, 19.5);
                let mut wedge = vec![centre];
                wedge.extend(arc(centre, 4.9 * unit, -135.0, -45.0));
                painter.add(Shape::convex_polygon(wedge, colour, Stroke::NONE));
                for radius in [7.85, 11.95] {
                    let band = arc(centre, radius * unit, -135.0, -45.0);
                    painter.add(Shape::line(band, stroke(2.3)));
                }
            }
            Icon::Lock => {
                let mut shackle = vec![p(8.1, 10.5)];
                shackle.extend(arc(p(12.0, 7.5), 3.9 * unit, 180.0, 360.0));
                shackle.push(p(15.9, 10.5));
                painter.add(Shape::line(shackle, stroke(2.2)));
                let body = Rect::from_min_max(p(5.0, 10.0), p(19.0, 21.0));
                painter.rect_filled(body, 1.2 * unit, colour);
                painter.circle_filled(p(12.0, 14.6), 1.5 * unit, SCREEN);
                let slot = Rect::from_min_size(p(11.3, 15.0), vec2(1.4, 3.0) * unit);
                painter.rect_filled(slot, 0.0, SCREEN);
            }
            Icon::Gear => {
                for radius in [5.6, 2.3] {
                    painter.circle_stroke(p(12.0, 12.0), radius * unit, stroke(1.7));
                }
                for (a, b) in [
                    ((12.0, 2.6), (12.0, 4.8)),
                    ((12.0, 19.2), (12.0, 21.4)),
                    ((2.6, 12.0), (4.8, 12.0)),
                    ((19.2, 12.0), (21.4, 12.0)),
                    ((5.4, 5.4), (7.0, 7.0)),
                    ((17.0, 17.0), (18.6, 18.6)),
                    ((5.4, 18.6), (7.0, 17.0)),
                    ((17.0, 7.0), (18.6, 5.4)),
                ] {
                    segment(a, b, 1.7);
                }
            }
            Icon::Power => {
                segment((12.0, 3.5), (12.0, 11.5), 1.8);
                // Round the bottom, open at the top.
                let ring = arc(p(12.0, 12.15), 7.6 * unit, -135.8, -404.2);
                painter.add(Shape::line(ring, stroke(1.8)));
            }
            Icon::Battery => {
                frame(2.5, 7.0, 17.0, 10.0, 2.0, 1.6);
                segment((21.5, 10.5), (21.5, 13.5), 1.6);
                let level = Rect::from_min_max(p(4.5, 9.0), p(15.5, 15.0));
                painter.rect_filled(level, unit, BATTERY_LEVEL);
            }
            Icon::Backspace => {
                outline(
                    &[
                        (9.0, 5.5),
                        (20.0, 5.5),
                        (20.0, 18.5),
                        (9.0, 18.5),
                        (3.0, 12.0),
                    ],
                    1.8,
                );
                segment((12.0, 9.3), (17.0, 14.7), 1.8);
                segment((17.0, 9.3), (12.0, 14.7), 1.8);
            }
            Icon::Online => {
                painter.circle_filled(p(12.0, 12.0), 11.0 * unit, ONLINE_RED);
                let star = [
                    (12.0, 6.3),
                    (13.6, 9.7),
                    (17.3, 10.2),
                    (14.6, 12.8),
                    (15.3, 16.5),
                    (12.0, 14.7),
                    (8.7, 16.5),
                    (9.4, 12.8),
                    (6.7, 10.2),
                    (10.4, 9.7),
                ];
                // Not convex: a fan of triangles from the centre, as a
                // mesh so the triangles join without seams.
                let mut mesh = Mesh::default();
                mesh.colored_vertex(p(12.0, 12.0), ONLINE_STAR);
                for (x, y) in star {
                    mesh.colored_vertex(p(x, y), ONLINE_STAR);
                }
                for i in 1..=star.len() as u32 {
                    mesh.add_triangle(0, i, i % star.len() as u32 + 1);
                }
                painter.add(Shape::mesh(mesh));
            }
            Icon::Chat => {
                outline(
                    &[
                        (4.0, 5.0),
                        (20.0, 5.0),
                        (20.0, 16.0),
                        (10.0, 16.0),
                        (6.0, 19.5),
                        (6.0, 16.0),
                        (4.0, 16.0),
                    ],
                    1.7,
                );
                segment((8.0, 9.5), (16.0, 9.5), 1.7);
                segment((8.0, 12.5), (13.0, 12.5), 1.7);
            }
            Icon::News => {
                frame(5.0, 3.5, 14.0, 17.0, 1.5, 1.7);
                segment((8.5, 8.0), (15.5, 8.0), 1.7);
                segment((8.5, 11.5), (15.5, 11.5), 1.7);
                segment((8.5, 15.0), (13.0, 15.0), 1.7);
            }
            Icon::Shop => {
                outline(&[(4.5, 8.0), (19.5, 8.0), (18.5, 20.0), (5.5, 20.0)], 1.7);
                let mut handle = vec![p(9.0, 10.0)];
                handle.extend(arc(p(12.0, 6.5), 3.0 * unit, 180.0, 360.0));
                handle.push(p(15.0, 10.0));
                painter.add(Shape::line(handle, stroke(1.7)));
            }
            Icon::Album => {
                frame(3.5, 5.0, 17.0, 14.0, 1.5, 1.7);
                let hills = [
                    (6.5, 16.0),
                    (10.5, 11.5),
                    (13.5, 14.5),
                    (15.5, 12.5),
                    (18.0, 16.0),
                ];
                let hills = hills.iter().map(|&(x, y)| p(x, y)).collect();
                painter.add(Shape::line(hills, stroke(1.7)));
            }
            Icon::Cards => {
                frame(4.0, 11.0, 16.0, 8.0, 1.5, 1.7);
                segment((5.5, 8.0), (18.5, 8.0), 1.7);
                segment((7.0, 5.0), (17.0, 5.0), 1.7);
            }
            Icon::Controller => {
                // The SVG's curves, followed through a few points.
                outline(
                    &[
                        (7.0, 7.0),
                        (17.0, 7.0),
                        (19.5, 7.8),
                        (21.0, 9.8),
                        (21.3, 12.8),
                        (20.3, 16.2),
                        (18.8, 17.6),
                        (16.3, 17.2),
                        (14.0, 15.0),
                        (10.0, 15.0),
                        (7.7, 17.2),
                        (5.2, 17.6),
                        (3.7, 16.2),
                        (2.7, 12.8),
                        (3.0, 9.8),
                        (4.5, 7.8),
                    ],
                    1.7,
                );
                segment((7.5, 10.2), (7.5, 13.2), 1.7);
                segment((6.0, 11.7), (9.0, 11.7), 1.7);
                painter.circle_filled(p(16.0, 11.0), 0.9 * unit, colour);
                painter.circle_filled(p(17.6, 12.8), 0.9 * unit, colour);
            }
            Icon::Device => {
                frame(6.5, 3.0, 11.0, 18.0, 1.8, 1.7);
                segment((10.5, 18.0), (13.5, 18.0), 1.7);
            }
            Icon::Globe => {
                painter.circle_stroke(p(12.0, 12.0), 8.5 * unit, stroke(1.6));
                segment((3.5, 12.0), (20.5, 12.0), 1.6);
                for bulge in [-3.0, 3.0] {
                    let meridian = [
                        (12.0, 3.5),
                        (12.0 + bulge, 6.7),
                        (12.0 + bulge, 17.3),
                        (12.0, 20.5),
                    ];
                    painter.add(CubicBezierShape::from_points_stroke(
                        meridian.map(|(x, y)| p(x, y)),
                        false,
                        Color32::TRANSPARENT,
                        stroke(1.6),
                    ));
                }
            }
            Icon::Shift => outline(
                &[
                    (12.0, 4.0),
                    (19.5, 12.0),
                    (15.0, 12.0),
                    (15.0, 19.0),
                    (9.0, 19.0),
                    (9.0, 12.0),
                    (4.5, 12.0),
                ],
                1.7,
            ),
        }
    }
}

/// Points along a circle, from one angle to another in degrees
/// (0 points right, 90 down, as on screen).
fn arc(centre: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|i| {
            let angle = (from + (to - from) * i as f32 / STEPS as f32).to_radians();
            centre + radius * Vec2::angled(angle)
        })
        .collect()
}

/// The colour of the cursor ring at `pos`: `conic-gradient(from 200deg, …)`
/// around `centre`, with its angle measured clockwise from the top.
fn conic(centre: Pos2, pos: Pos2) -> Color32 {
    let d = pos - centre;
    let angle = d.x.atan2(-d.y).to_degrees();
    let t = (angle - 200.0).rem_euclid(360.0) / 360.0 * (CURSOR_RING.len() - 1) as f32;
    let i = (t.floor() as usize).min(CURSOR_RING.len() - 2);
    CURSOR_RING[i].lerp_to_gamma(CURSOR_RING[i + 1], t - i as f32)
}

/// The part of the disc (`centre`, `radius`) that lies inside the disc
/// (`within`, `bound`): an avatar's shoulders, cut by its frame.
fn lens(centre: Pos2, radius: f32, within: Pos2, bound: f32) -> Vec<Pos2> {
    let circle = |c: Pos2, r: f32| arc(c, r, 0.0, 360.0);
    let mut points: Vec<Pos2> = circle(centre, radius)
        .into_iter()
        .filter(|p| p.distance(within) <= bound)
        .chain(
            circle(within, bound)
                .into_iter()
                .filter(|p| p.distance(centre) <= radius),
        )
        .collect();
    let middle = points.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2()) / points.len() as f32;
    points.sort_by(|a, b| {
        let angle = |p: &Pos2| (p.y - middle.y).atan2(p.x - middle.x);
        angle(a).total_cmp(&angle(b))
    });
    points
}

/// The HOME menu, the system settings selected in the dock.
fn home(c: &Canvas, texts: &Texts) {
    for (x, (base, skin)) in [50.0, 125.0].into_iter().zip(AVATARS) {
        let frame = c.rect(x, 45.0, 60.0, 60.0);
        let ring = c.len(3.2);
        c.painter
            .circle_filled(frame.center(), frame.width() / 2.0, AVATAR_RING);
        // The picture, inside the .2em ring.
        let inner = frame.shrink(ring);
        c.painter
            .circle_filled(inner.center(), inner.width() / 2.0, base);
        let head = pos2(inner.center().x, inner.top() + 0.36 * inner.height());
        c.painter.circle_filled(head, c.len(8.7), skin);
        let shoulders = lens(
            pos2(inner.center().x, inner.bottom()),
            c.len(20.4),
            inner.center(),
            inner.width() / 2.0,
        );
        c.painter
            .add(Shape::convex_polygon(shoulders, skin, Stroke::NONE));
    }

    // The status corner, laid out from the right edge with .55em gaps.
    let gap = c.len(8.8);
    let battery = c.rect(1232.0 - 30.4, 60.8, 30.4, 30.4);
    c.icon(Icon::Battery, battery, STATUS_ICON);
    let charge = c.text(
        pos2(battery.left() - gap, battery.center().y),
        Align2::RIGHT_CENTER,
        "84%",
        25.6,
        INK,
    );
    let wifi = Rect::from_min_size(
        pos2(charge.left() - gap - c.len(30.4), battery.top()),
        battery.size(),
    );
    c.icon(Icon::Wifi, wifi, STATUS_ICON);
    c.text(
        pos2(wifi.left() - gap, battery.center().y),
        Align2::RIGHT_CENTER,
        "10:37",
        25.6,
        INK,
    );

    // The game tiles; the last one runs off the screen.
    for (i, x) in [106.0, 377.0, 648.0, 919.0, 1190.0].into_iter().enumerate() {
        let tile = c.rect(x, 200.0, 255.0, 255.0);
        c.fill(tile, 11.2, TILES[i]);
        let spot = |fx: f32, fy: f32| tile.min + tile.size() * vec2(fx, fy);
        match i {
            0 => {
                c.painter
                    .circle_filled(spot(0.3, 0.3), c.len(26.0), TILE_SUN);
            }
            1 => {
                c.painter
                    .circle_filled(spot(0.7, 0.7), c.len(33.0), TILE_GLARE);
            }
            2 => {
                let ring = Stroke::new(c.len(6.0), TILE_RING);
                c.painter.circle_stroke(spot(0.5, 0.55), c.len(52.0), ring);
            }
            3 => {
                c.painter
                    .circle_filled(spot(0.5, 0.7), c.len(42.0), TILE_RED);
                let floor = Rect::from_min_max(spot(0.0, 0.7), tile.max);
                let round = c.len(11.2) as u8;
                let corners = CornerRadius {
                    sw: round,
                    se: round,
                    ..Default::default()
                };
                c.painter.rect_filled(floor, corners, TILE_FLOOR);
            }
            _ => {}
        }
    }

    c.fill(c.rect(222.0, 515.0, 835.0, 90.0), 45.0, DOCK);
    let centres = [
        269.0, 360.0, 441.0, 523.0, 604.0, 686.0, 767.0, 848.0, 930.0, 1011.0,
    ];
    for ((icon, colour), x) in DOCK_ICONS.into_iter().zip(centres) {
        let cell = c.rect(x - 37.0, 523.0, 74.0, 74.0);
        if matches!(icon, Icon::Gear) {
            c.cursor(cell, Ring::Round, CURSOR_FILL_ROUND);
        }
        c.icon(icon, cell.shrink(c.len(15.2)), colour);
    }
    c.text(
        c.at(930.0, 626.0),
        Align2::CENTER_CENTER,
        texts.console("systemSettings"),
        24.0,
        ACCENT,
    );
    c.footer(&[("A", texts.console("ok"))], true);
}

/// The console settings, Internet selected in the menu.
fn settings(c: &Canvas, texts: &Texts) {
    c.header(texts.console("systemSettings"), true);
    let menu = [
        ("menuSupport", 137.0),
        ("menuAirplane", 219.0),
        ("menuBrightness", 300.0),
        ("menuBluetoothAudio", 382.0),
        ("menuInternet", 464.0),
        ("menuParental", 545.0),
        ("menuAccessibility", 627.0),
    ];
    for (key, y) in menu {
        let active = key == "menuInternet";
        if active {
            c.fill(c.rect(108.0, y - 36.0 + 16.8, 4.0, 38.4), 3.2, ACCENT);
        }
        let colour = if active { ACCENT } else { INK };
        c.text(
            c.at(132.8, y),
            Align2::LEFT_CENTER,
            texts.console(key),
            22.0,
            colour,
        );
    }
    c.line(112.0, 179.0, 266.0, 1.0);
    c.line(427.0, 95.0, 1.0, 540.0);
    c.line(469.0, 128.0, 683.0, 1.0);
    c.line(469.0, 203.0, 683.0, 1.0);

    let item = c.rect(469.0, 130.0, 683.0, 72.0);
    c.cursor(item, Ring::Wide, CURSOR_FILL);
    c.text(
        c.at(485.0, 166.0),
        Align2::LEFT_CENTER,
        texts.console("internetSettings"),
        23.0,
        INK,
    );

    c.fill(c.rect(464.0, 259.0, 693.0, 47.0), 0.0, HIGHLIGHT_ROW);
    let y = 282.5;
    c.text(
        c.at(484.8, y),
        Align2::LEFT_CENTER,
        texts.console("connection"),
        20.0,
        INK,
    );
    c.text(
        c.at(1146.6, y),
        Align2::RIGHT_CENTER,
        texts.console("noConnection"),
        20.0,
        INK,
    );
    let y = 325.0;
    c.text(
        c.at(500.8, y),
        Align2::LEFT_CENTER,
        texts.console("macAddress"),
        17.6,
        MUTED,
    );
    c.text(
        c.at(1146.6, y),
        Align2::RIGHT_CENTER,
        "00-1A-2B-3C-4D-5E",
        17.6,
        MUTED,
    );

    c.footer(
        &[("B", texts.console("back")), ("A", texts.console("ok"))],
        true,
    );
}

/// The registered networks; with the new connection once it is saved;
/// with the wired connection's menu open on `menu`.
fn networks(c: &Canvas, texts: &Texts, values: &Values, with_new: bool, menu: Option<WiredItem>) {
    c.header(texts.console("internetSettings"), false);
    c.fill(c.rect(218.0, 130.0, 3.2, 32.0), 0.0, SECTION_BAR);
    c.text(
        c.at(230.0, 146.0),
        Align2::LEFT_CENTER,
        texts.console("registeredNetworks"),
        19.2,
        INK,
    );

    struct Row<'a> {
        label: &'a str,
        icons: &'a [Icon],
        help: bool,
        focus: bool,
        /// Its menu is open.
        parent: bool,
    }
    let mut rows: Vec<Row> = values
        .networks
        .iter()
        .map(|&label| Row {
            label,
            icons: &[Icon::Wifi, Icon::Lock],
            help: false,
            focus: false,
            parent: false,
        })
        .collect();
    if with_new {
        rows.push(Row {
            label: values.connection_name,
            icons: &[Icon::Lock],
            help: false,
            focus: true,
            parent: false,
        });
    }
    rows.push(Row {
        label: texts.console("wiredConnection"),
        icons: &[],
        help: true,
        focus: false,
        parent: menu.is_some(),
    });
    rows.push(Row {
        label: texts.console("manualSetup"),
        icons: &[],
        help: false,
        focus: !with_new && menu.is_none(),
        parent: false,
    });
    let mut menu_top = None;
    for (i, row) in rows.iter().enumerate() {
        let y = 172.0 + i as f32 * 75.0;
        let area = c.rect(218.0, y, 844.0, 75.0);
        if row.focus {
            c.cursor(area, Ring::Wide, CURSOR_FILL);
        }
        if row.parent {
            c.parent(area);
            menu_top = Some(y + 75.0 + 8.0);
        }
        c.fill(c.rect(218.0, y + 74.0, 844.0, 1.0), 0.0, ROW_SEPARATOR);
        c.text(
            c.at(234.0, y + 37.5),
            Align2::LEFT_CENTER,
            row.label,
            24.0,
            INK,
        );
        // Icons from the right padding, 1.9em each, .9em apart.
        let mut right = 1062.0 - 22.4;
        for icon in row.icons.iter().rev() {
            c.icon(*icon, c.rect(right - 30.4, y + 22.3, 30.4, 30.4), INK);
            right -= 30.4 + 14.4;
        }
        if row.help {
            let ring = c.len(1.92);
            let centre = c.at(1088.0 + 17.5, y + 20.0 + 17.5);
            c.painter.circle_stroke(
                centre,
                c.len(17.5) - ring / 2.0,
                Stroke::new(ring, HELP_RING),
            );
            c.text(centre, Align2::CENTER_CENTER, "?", 20.8, INK);
        }
    }
    c.fill(c.rect(1253.0, 92.0, 4.0, 430.0), 2.0, SCROLLBAR);
    c.footer(
        &[
            ("Y", texts.console("newSearch")),
            ("B", texts.console("back")),
            ("A", texts.console("ok")),
        ],
        true,
    );
    if let (Some(top), Some(selected)) = (menu_top, menu) {
        wired_menu(c, texts, top, selected);
    }
}

/// The menu of the wired connection, under its row and right-aligned
/// with it, over the row below; `selected` under the cursor.
fn wired_menu(c: &Canvas, texts: &Texts, top: f32, selected: WiredItem) {
    let (left, width, option_h, padding) = (667.0, 423.0, 66.0, 15.0);
    let height = WiredItem::ALL.len() as f32 * option_h + 2.0 * padding;
    c.popup(c.rect(left, top, width, height));
    for (i, item) in WiredItem::ALL.into_iter().enumerate() {
        let area = c.rect(
            left + padding,
            top + padding + i as f32 * option_h,
            width - 2.0 * padding,
            option_h,
        );
        if item == selected {
            c.cursor(area, Ring::Snug(9.6), CURSOR_FILL);
        }
        c.text(
            pos2(area.left() + c.len(25.6), area.center().y),
            Align2::LEFT_CENTER,
            texts.console(item.label()),
            23.0,
            INK,
        );
    }
}

/// The numeric keypad of an address field, the address typed in.
fn keypad(c: &Canvas, texts: &Texts, values: &Values, field: Field) {
    let (prompt, value) = match field {
        Field::StaticIp => (texts.console("promptIpAddress"), values.static_ip),
        Field::DnsPrimary => (texts.console("promptDnsPrimary"), values.dns_primary),
        // Names and passwords use the keyboard, never this keypad.
        Field::ConnectionName | Field::Password => return,
    };
    let value = value.to_string();
    let screen = c.rect(0.0, 0.0, 1280.0, 720.0);
    c.painter.rect_filled(screen, SCREEN_RADIUS, BACKDROP);
    c.text(c.at(83.0, 66.0), Align2::LEFT_CENTER, prompt, 26.4, INK);

    c.entry(178.0, &value);
    c.text(
        c.at(1030.0, 248.0),
        Align2::RIGHT_CENTER,
        &format!("{}/15", value.len()),
        20.0,
        INK,
    );

    c.panel(357.0);
    let keys = [
        ["1", "2", "3"],
        ["4", "5", "6"],
        ["7", "8", "9"],
        [".", "0", ""],
    ];
    for (row, keys) in keys.iter().enumerate() {
        for (column, key) in keys.iter().enumerate().filter(|(_, key)| !key.is_empty()) {
            let x = 390.0 + column as f32 * 168.0;
            let area = c.rect(x, 380.0 + row as f32 * 65.0, 163.0, 60.0);
            c.fill(area, 4.0, KEY);
            c.text(area.center(), Align2::CENTER_CENTER, key, 28.0, INK);
        }
    }
    let back = c.rect(901.0, 380.0, 108.0, 60.0);
    c.fill(back, 4.0, KEY);
    let icon = Rect::from_center_size(back.center(), Vec2::splat(c.len(32.0)));
    c.icon(Icon::Backspace, icon, INK);
    c.badge(back, "B", INK, DARK_INK);
    // OK: the blue key, under the console's cursor.
    let ok = c.rect(901.0, 445.0, 108.0, 190.0);
    c.cursor(ok, Ring::Tight, KEY_BLUE);
    c.fill(ok, 4.0, KEY_BLUE);
    c.text(ok.center(), Align2::CENTER_CENTER, "OK", 28.0, DARK_INK);
    c.badge(ok, "+", DARK_INK, KEY_BLUE_BADGE_INK);

    c.footer(
        &[("X", texts.console("quit")), ("A", texts.console("enter"))],
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tuto::steps::{Link, Popup, STEPS};
    use crate::i18n::Language;

    fn values() -> Values {
        Values::for_pc([192, 168, 1, 27].into())
    }

    /// One headless frame of `show`, in French and the offline mode: the
    /// rectangle it returned and everything it painted.
    fn run(screen: &Screen, width: f32) -> (egui::Rect, egui::FullOutput) {
        run_in(screen, width, Language::Fr, Mode::Offline, Link::Wifi)
    }

    /// One headless frame of `show` in `language`, `mode` and `link`.
    fn run_in(
        screen: &Screen,
        width: f32,
        language: Language,
        mode: Mode,
        link: Link,
    ) -> (egui::Rect, egui::FullOutput) {
        let ctx = egui::Context::default();
        crate::ui::theme::install_fonts(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..Default::default()
        };
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            rect = show(
                ui,
                width,
                screen,
                Texts::of(language),
                &values(),
                mode,
                link,
            );
        });
        // No texture is uploaded here: egui insists on being told.
        output.textures_delta.clear();
        (rect, output)
    }

    /// Every text the screen paints, in the offline mode.
    fn painted(screen: &Screen) -> Vec<String> {
        painted_in(screen, Mode::Offline)
    }

    /// Every text the screen paints in `mode`, on Wi-Fi.
    fn painted_in(screen: &Screen, mode: Mode) -> Vec<String> {
        painted_on(screen, mode, Link::Wifi)
    }

    /// Every text the screen paints in `mode` and on `link`.
    fn painted_on(screen: &Screen, mode: Mode, link: Link) -> Vec<String> {
        painted_in_language(screen, Language::Fr, mode, link)
    }

    /// Every text the screen paints in `language`, `mode` and on `link`.
    fn painted_in_language(
        screen: &Screen,
        language: Language,
        mode: Mode,
        link: Link,
    ) -> Vec<String> {
        fn visit(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| visit(s, out)),
                _ => {}
            }
        }
        let (_, output) = run_in(screen, 1280.0, language, mode, link);
        let mut out = Vec::new();
        for clipped in &output.shapes {
            visit(&clipped.shape, &mut out);
        }
        out
    }

    /// Every text of the form at `lvl`, scrolled to `top`, in `mode`.
    fn painted_form(lvl: u8, top: Option<&'static str>, mode: Mode) -> Vec<String> {
        let form = Screen::Form {
            lvl,
            top,
            focus: None,
            popup: None,
            dialog_saved: false,
        };
        painted_in(&form, mode)
    }

    /// The form with `popup` open over the row it belongs to.
    fn form_with_popup(popup: Popup) -> Screen {
        let (lvl, top, focus) = match popup {
            Popup::Security => (2, None, "security"),
            Popup::Ipv4 => (5, Some("password"), "ipv4"),
            Popup::Dns => (5, Some("ipAddress"), "dnsSettings"),
        };
        Screen::Form {
            lvl,
            top,
            focus: Some(focus),
            popup: Some(popup),
            dialog_saved: false,
        }
    }

    /// The filled-in form under the "settings saved" dialog.
    fn form_saved() -> Screen {
        Screen::Form {
            lvl: 13,
            top: Some("dns"),
            focus: None,
            popup: None,
            dialog_saved: true,
        }
    }

    #[test]
    fn the_form_shows_the_rows_of_its_level() {
        let auto = painted_form(5, Some("ipAddress"), Mode::Auto);
        assert!(auto.contains(&"Paramétrage du DNS".to_owned()));
        assert!(!auto.contains(&"Masque de sous-réseau".to_owned()));
        let fixed = painted_form(9, Some("ipAddress"), Mode::Static);
        assert!(
            fixed.contains(&"192.168.001.050".to_owned())
                && fixed.contains(&"192.168.001.001".to_owned())
        );
        assert!(
            painted_form(9, Some("ipAddress"), Mode::Offline)
                .contains(&"192.168.001.250".to_owned())
        );
        assert!(painted_form(13, Some("dns"), Mode::Auto).contains(&"192.168.001.027".to_owned()));
    }

    #[test]
    fn popups_and_the_saved_dialog_are_painted() {
        assert!(painted(&form_with_popup(Popup::Security)).contains(&"WPA3-Personal".to_owned()));
        assert!(painted(&form_with_popup(Popup::Dns)).contains(&"Manuel".to_owned()));
        assert!(painted(&form_saved()).contains(&"Paramètres sauvegardés.".to_owned()));
    }

    #[test]
    fn the_security_choices_are_written_as_the_console_writes_them() {
        let popup = form_with_popup(Popup::Security);
        let chinese = painted_in_language(&popup, Language::Zh, Mode::Auto, Link::Wifi);
        for label in ["WPA Personal", "WPA2 Personal", "WPA3 Personal"] {
            assert!(chinese.contains(&label.to_owned()), "{label}");
        }
        assert!(!chinese.iter().any(|text| text.contains("-Personal")));
        let german = painted_in_language(&popup, Language::De, Mode::Auto, Link::Wifi);
        assert!(german.contains(&"WPA2-Personal".to_owned()));
        // The filled-in row too.
        let form = Screen::Form {
            lvl: 5,
            top: None,
            focus: None,
            popup: None,
            dialog_saved: false,
        };
        let row = painted_in_language(&form, Language::Zh, Mode::Auto, Link::Wifi);
        assert!(row.contains(&"WPA2 Personal".to_owned()));
    }

    #[test]
    fn the_keyboard_shows_the_locale_rows_and_the_field() {
        let name = painted(&Screen::Keyboard {
            field: Field::ConnectionName,
        });
        assert!(name.contains(&"Switch-DNS".to_owned()) && name.contains(&"a".to_owned()));
        assert!(
            !painted(&Screen::Keyboard {
                field: Field::Password
            })
            .contains(&"Switch-DNS".to_owned())
        );
    }

    #[test]
    fn every_step_of_every_mode_paints_without_panicking() {
        for step in STEPS {
            for mode in Mode::ALL {
                for link in Link::ALL {
                    for language in [Language::Fr, Language::En] {
                        for width in [240.0, 620.0] {
                            run_in(&step.screen, width, language, mode, link);
                        }
                    }
                }
            }
            // The other files, in the mode that shows the most labels.
            for language in [
                Language::Es,
                Language::De,
                Language::It,
                Language::Pt,
                Language::Zh,
            ] {
                for link in Link::ALL {
                    run_in(&step.screen, 620.0, language, Mode::Offline, link);
                }
            }
        }
    }

    fn step(id: &str) -> &'static Screen {
        &STEPS.iter().find(|s| s.id == id).unwrap().screen
    }

    #[test]
    fn the_wired_menu_paints_its_three_choices() {
        for id in ["wired", "doneWired"] {
            let shown = painted_on(step(id), Mode::Auto, Link::Wired);
            for label in [
                "Se connecter par câble",
                "Modifier les paramètres",
                "Réinitialiser les paramètres",
                "Connexion par câble",
            ] {
                assert!(shown.contains(&label.to_owned()), "{id}: {label}");
            }
        }
        assert!(
            !painted(&Screen::Networks {
                with_new: false,
                menu: None
            })
            .contains(&"Modifier les paramètres".to_owned())
        );
    }

    #[test]
    fn the_wired_form_has_no_wifi_rows() {
        for id in ["ipv6", "ipv4Mode", "dnsMode", "save"] {
            let wired = painted_on(step(id), Mode::Static, Link::Wired);
            assert!(wired.contains(&"Connexion par câble".to_owned()), "{id}");
            for absent in [
                "Paramétrage manuel",
                "Nom de la connexion",
                "SSID",
                "Point d'accès",
            ] {
                assert!(!wired.contains(&absent.to_owned()), "{id}: {absent}");
            }
        }
        let ipv6 = painted_on(step("ipv6"), Mode::Auto, Link::Wired);
        for row in ["Adresse IP", "Connexion IPv6", "Paramétrage du DNS"] {
            assert!(ipv6.contains(&row.to_owned()), "{row}");
        }
        let wifi = painted_in(step("ssid"), Mode::Auto);
        assert!(
            wifi.contains(&"Paramétrage manuel".to_owned()) && wifi.contains(&"SSID".to_owned())
        );
    }

    #[test]
    fn each_screen_paints_its_console_labels() {
        assert!(painted(&Screen::Settings).contains(&"Paramètres Internet".to_owned()));
        assert!(
            painted(&Screen::Networks {
                with_new: false,
                menu: None
            })
            .contains(&"Paramétrage manuel".to_owned())
        );
        assert!(
            painted(&Screen::Networks {
                with_new: true,
                menu: None
            })
            .contains(&"Switch-DNS".to_owned())
        );
        let keypad = painted(&Screen::Keypad {
            field: Field::DnsPrimary,
        });
        assert!(
            keypad.contains(&"192.168.1.27".to_owned()) && keypad.contains(&"12/15".to_owned())
        );
        assert!(
            painted(&Screen::Keypad {
                field: Field::StaticIp
            })
            .contains(&"192.168.1.50".to_owned())
        );
        assert!(painted(&Screen::Home).contains(&"Paramètres de la console".to_owned()));
    }

    #[test]
    fn a_screen_stays_inside_its_16_9_rectangle() {
        for width in [240.0, 620.0, 1280.0] {
            for step in STEPS {
                let (rect, output) = run(&step.screen, width);
                assert_eq!(rect.width(), width, "{}", step.id);
                assert!(
                    (rect.height() - width * 9.0 / 16.0).abs() < 0.01,
                    "{} at {width}: {rect:?}",
                    step.id
                );
                let allowed = rect.expand(1.0);
                let mut shapes = 0;
                for clipped in &output.shapes {
                    let seen = clipped
                        .shape
                        .visual_bounding_rect()
                        .intersect(clipped.clip_rect);
                    if seen.is_positive() {
                        shapes += 1;
                        assert!(
                            allowed.contains_rect(seen),
                            "{} at {width}: {seen:?} leaves {rect:?}",
                            step.id
                        );
                    }
                }
                assert!(shapes > 0, "{} at {width} paints nothing", step.id);
            }
        }
    }
}
