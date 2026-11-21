//! The interface's visual system: theme, semantic colours, typography
//! and spacing, all defined once here and used by role everywhere.

pub mod theme;

use eframe::egui::{self, Color32};

pub use theme::palette;

/// Lay a block out in the language's direction. Right to left, its
/// lines start from the right edge, and every row and column inside
/// follows by itself (`ui.horizontal` and `column` look at their
/// parent). Left to right, nothing is wrapped and nothing changes.
pub fn directed<R>(ui: &mut egui::Ui, rtl: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if rtl {
        ui.with_layout(egui::Layout::top_down(egui::Align::Max), body)
            .inner
    } else {
        body(ui)
    }
}
/// A column that keeps the direction of what holds it: plain
/// `ui.vertical` always starts its lines on the left.
pub fn column<R>(
    ui: &mut egui::Ui,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    if ui.layout().prefer_right_to_left() {
        ui.with_layout(egui::Layout::top_down(egui::Align::Max), body)
    } else {
        ui.vertical(body)
    }
}
/// The layout that pushes what follows to the far end of a row: the
/// right edge left to right, the left edge right to left.
pub fn trailing(ui: &egui::Ui) -> egui::Layout {
    if ui.layout().prefer_right_to_left() {
        egui::Layout::left_to_right(egui::Align::Center)
    } else {
        egui::Layout::right_to_left(egui::Align::Center)
    }
}

/// One outlined, rounded panel holding a titled group of controls: the
/// building block of the main window.
pub fn card<R>(
    ui: &mut egui::Ui,
    title: &str,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    card_with_actions(ui, title, |_| {}, body)
}
/// A card whose title line also carries right-aligned actions, like
/// the devices card's Add and DNS rules buttons.
pub fn card_with_actions<R, S>(
    ui: &mut egui::Ui,
    title: &str,
    actions: impl FnOnce(&mut egui::Ui) -> S,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let mut frame = egui::Frame::NONE;
    frame.stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    frame.fill = ui.visuals().faint_bg_color;
    frame.inner_margin = egui::Margin::same(16);
    frame.corner_radius = egui::CornerRadius::same(6);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.heading(egui::RichText::new(title).size(16.0).strong());
            ui.with_layout(trailing(ui), |ui| actions(ui));
        });
        ui.add_space(8.0);
        body(ui)
    })
}

/// A small filled circle telling the service state at a glance; always
/// shown next to its text, never alone.
pub fn state_dot(ui: &mut egui::Ui, color: Color32) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
    rect
}

/// Every pictogram of the interface, painted with plain lines and
/// rectangles: the bundled fonts carry no gear, play or stop glyph,
/// and a painted icon looks the same in both themes and on every
/// platform.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// The settings gear.
    Gear,
    /// The start triangle.
    Play,
    /// The confirmation check.
    Check,
    /// The closed-section chevron.
    ChevronRight,
    /// The closed-section chevron of a right-to-left row.
    ChevronLeft,
    /// The open-section chevron.
    ChevronDown,
    /// The row-menu dots.
    Dots,
    /// The refused mark: an outlined circle with a slash.
    Slash,
    /// The banned mark: a filled circle with a slash.
    Ban,
    /// The error mark: a warning triangle.
    Warn,
    /// The quiet-information mark: an i.
    Info,
    /// The closing cross.
    Cross,
    /// An open eye: shown, or show again.
    Eye,
    /// A struck eye: hide.
    EyeOff,
}
impl Icon {
    fn paint(self, painter: &egui::Painter, center: egui::Pos2, color: Color32) {
        let stroke = egui::Stroke::new(1.5, color);
        match self {
            Self::Gear => {
                // One circle with eight teeth and a hole.
                let radius = 5.5;
                painter.circle_stroke(center, radius, stroke);
                painter.circle_stroke(center, 1.5, stroke);
                for i in 0..8 {
                    let angle = i as f32 * std::f32::consts::TAU / 8.0;
                    let dir = egui::vec2(angle.cos(), angle.sin());
                    let from = center + dir * (radius - 0.5);
                    let to = center + dir * (radius + 2.5);
                    painter.line_segment([from, to], stroke);
                }
            }
            Self::ChevronRight | Self::ChevronLeft | Self::ChevronDown => {
                // Two strokes forming a corner, pointing right, left
                // or down.
                let (a, b, c) = match self {
                    Self::ChevronLeft => (
                        center + egui::vec2(2.5, -4.5),
                        center + egui::vec2(-2.5, 0.0),
                        center + egui::vec2(2.5, 4.5),
                    ),
                    Self::ChevronRight => (
                        center + egui::vec2(-2.5, -4.5),
                        center + egui::vec2(2.5, 0.0),
                        center + egui::vec2(-2.5, 4.5),
                    ),
                    _ => (
                        center + egui::vec2(-4.5, -2.0),
                        center + egui::vec2(0.0, 2.5),
                        center + egui::vec2(4.5, -2.0),
                    ),
                };
                painter.line_segment([a, b], stroke);
                painter.line_segment([b, c], stroke);
            }
            Self::Slash | Self::Ban => {
                // A circle, filled for a ban, with a diagonal bar.
                let radius = 5.5;
                if matches!(self, Self::Ban) {
                    painter.circle_filled(center, radius, color);
                    painter.line_segment(
                        [
                            center + egui::vec2(-radius * 0.62, -radius * 0.62),
                            center + egui::vec2(radius * 0.62, radius * 0.62),
                        ],
                        egui::Stroke::new(1.8, color.gamma_multiply(2.2)),
                    );
                } else {
                    painter.circle_stroke(center, radius, stroke);
                    painter.line_segment(
                        [
                            center + egui::vec2(-radius * 0.62, -radius * 0.62),
                            center + egui::vec2(radius * 0.62, radius * 0.62),
                        ],
                        stroke,
                    );
                }
            }
            Self::Warn => {
                // A warning triangle with an exclamation stroke.
                let half = 6.0;
                let points = [
                    egui::pos2(center.x, center.y - half),
                    egui::pos2(center.x + half * 0.9, center.y + half * 0.7),
                    egui::pos2(center.x - half * 0.9, center.y + half * 0.7),
                ];
                painter.add(egui::Shape::convex_polygon(
                    points.to_vec(),
                    color,
                    egui::Stroke::NONE,
                ));
                let bar = egui::Stroke::new(1.6, color.gamma_multiply(0.15));
                painter.line_segment(
                    [
                        center + egui::vec2(0.0, -2.0),
                        center + egui::vec2(0.0, 2.5),
                    ],
                    bar,
                );
                painter.circle_filled(
                    center + egui::vec2(0.0, 4.5),
                    0.9,
                    color.gamma_multiply(0.15),
                );
            }
            Self::Eye | Self::EyeOff => {
                // An almond outline around a pupil; the struck variant
                // adds a diagonal.
                let (half_w, half_h) = (6.0, 3.6);
                let lid = |sign: f32| -> Vec<egui::Pos2> {
                    (0..=8)
                        .map(|i| {
                            let t = i as f32 / 8.0;
                            let x = -half_w + 2.0 * half_w * t;
                            let y = sign * half_h * (1.0 - (2.0 * t - 1.0).powi(2));
                            center + egui::vec2(x, y)
                        })
                        .collect()
                };
                let thin = egui::Stroke::new(1.3, color);
                painter.add(egui::Shape::line(lid(-1.0), thin));
                painter.add(egui::Shape::line(lid(1.0), thin));
                painter.circle_filled(center, 1.7, color);
                if self == Self::EyeOff {
                    painter.line_segment(
                        [
                            center + egui::vec2(-5.0, 5.0),
                            center + egui::vec2(5.0, -5.0),
                        ],
                        stroke,
                    );
                }
            }
            Self::Info => {
                // A quiet i: a dot above a short bar.
                painter.circle_filled(center + egui::vec2(0.0, -3.5), 1.3, color);
                painter.line_segment(
                    [
                        center + egui::vec2(0.0, -1.0),
                        center + egui::vec2(0.0, 4.5),
                    ],
                    stroke,
                );
            }
            Self::Cross => {
                let half = 4.5;
                painter.line_segment(
                    [
                        center + egui::vec2(-half, -half),
                        center + egui::vec2(half, half),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        center + egui::vec2(-half, half),
                        center + egui::vec2(half, -half),
                    ],
                    stroke,
                );
            }
            Self::Dots => {
                let radius = 1.5;
                let spread = 5.0;
                for dx in [-spread, 0.0, spread] {
                    painter.circle_filled(center + egui::vec2(dx, 0.0), radius, color);
                }
            }
            Self::Check => {
                // A short down-right stroke then a longer up-right one.
                let from = center + egui::vec2(-4.5, 0.5);
                let mid = center + egui::vec2(-1.5, 3.5);
                let to = center + egui::vec2(5.0, -3.0);
                painter.line_segment([from, mid], egui::Stroke::new(1.8, color));
                painter.line_segment([mid, to], egui::Stroke::new(1.8, color));
            }
            Self::Play => {
                let half = 5.0;
                let points = [
                    center + egui::vec2(-half * 0.6, half),
                    center + egui::vec2(half, 0.0),
                    center + egui::vec2(-half * 0.6, -half),
                ];
                painter.add(egui::Shape::convex_polygon(
                    points.to_vec(),
                    color,
                    egui::Stroke::NONE,
                ));
            }
        }
    }
}

/// A square icon button of the header, hover-highlighted like any
/// button but drawn by hand, so no font has to carry the glyph.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon) -> egui::Response {
    sized_icon_button(ui, icon, 28.0)
}
/// The same button at another size, for the tighter table rows.
pub fn sized_icon_button(ui: &mut egui::Ui, icon: Icon, side: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect.expand(visuals.expansion),
        visuals.corner_radius,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    icon.paint(ui.painter(), rect.center(), ui.visuals().text_color());
    response
}

/// The one main action of the screen: Start or Stop, filled with the
/// full accent colour and carrying a contrasted label, so it reads as
/// the most prominent element in both themes. Its triangle or square
/// is painted beside the label so the fonts need no glyph. Returns
/// whether the button was pressed - by pointer, Enter or Space - since
/// a hand-painted widget has no egui click of its own to read back.
pub fn primary_button(ui: &mut egui::Ui, text: String, icon: Icon, accent: Color32) -> bool {
    // The label carries the heading weight: semibold where the font is
    // installed, egui's default otherwise.
    let mut font = egui::TextStyle::Button.resolve(ui.style());
    font.family = egui::TextStyle::Heading.resolve(ui.style()).family;
    let colors = palette(ui);
    let galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_job(egui::text::LayoutJob::simple(
            text,
            font,
            colors.on_accent,
            f32::INFINITY,
        ))
    });
    let icon_room = 18.0;
    let padding = egui::vec2(14.0, 7.0);
    let size = egui::vec2(
        galley.size().x + icon_room + padding.x * 2.0,
        galley.size().y + padding.y * 2.0,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    // Hover darkens the fill a little and the press goes one notch
    // further, like egui buttons do.
    let dim = if response.is_pointer_button_down_on() {
        0.88
    } else if response.hovered() {
        0.94
    } else {
        1.0
    };
    let background = if ui.visuals().dark_mode {
        accent.gamma_multiply(2.0 - dim)
    } else {
        accent.gamma_multiply(dim)
    };
    ui.painter().rect(
        rect,
        egui::CornerRadius::same(4),
        background,
        egui::Stroke::new(1.0, accent.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    // A keyboard focus ring: a hand-painted widget gets no egui
    // visuals of its own, so the ring is ours to draw.
    if response.has_focus() {
        let ring = rect.expand(2.0);
        ui.painter().rect_stroke(
            ring,
            egui::CornerRadius::same(6),
            egui::Stroke::new(2.0, ui.visuals().text_color()),
            egui::StrokeKind::Inside,
        );
    }
    icon.paint(
        ui.painter(),
        rect.left_center() + egui::vec2(padding.x + 4.0, 0.0),
        colors.on_accent,
    );
    let text_pos = rect.left_center() + egui::vec2(padding.x + icon_room, -galley.size().y / 2.0);
    ui.painter().galley(text_pos, galley, colors.on_accent);
    response.has_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space))
        || response.clicked()
}

/// A monospace counter, right-aligned: comparable at a glance across
/// rows, zero attenuated, a non-zero refusal in the warning colour.
pub fn counter(ui: &mut egui::Ui, count: u64, emphasize: bool) -> egui::Response {
    let colors = palette(ui);
    let color = if count == 0 {
        colors.muted
    } else if emphasize {
        colors.warning
    } else {
        ui.visuals().text_color()
    };
    let text = egui::RichText::new(count.to_string())
        .monospace()
        .color(color);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(text)
    })
    .inner
}

/// The width a piece of text takes in the body font, so label
/// columns can be sized to what they actually hold.
pub fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.ctx()
        .fonts_mut(|fonts| {
            fonts.layout_job(egui::text::LayoutJob::simple(
                text.to_owned(),
                font,
                ui.visuals().text_color(),
                f32::INFINITY,
            ))
        })
        .size()
        .x
}

/// A painted icon followed by a small label: the interface hint, the
/// result marks. Returns the response of the whole inline group.
pub fn icon_label(
    ui: &mut egui::Ui,
    icon: Icon,
    text: String,
    color: Color32,
) -> egui::InnerResponse<()> {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        icon.paint(ui.painter(), rect.center(), color);
        ui.label(egui::RichText::new(text).small().color(color));
    })
}

/// A fold-open section header: a painted chevron followed by the
/// label, the whole row clickable, hover-cursored and keyboard-
/// activatable. No animation, so the fields inside are reachable the
/// very frame the section opens. Returns the row's response and
/// whether it was toggled.
pub fn disclosure(ui: &mut egui::Ui, open: bool, label: &str) -> (egui::Response, bool) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = ui.visuals().text_color();
    let rtl = ui.layout().prefer_right_to_left();
    // Closed, the chevron points the way the text runs.
    let icon = match (open, rtl) {
        (true, _) => Icon::ChevronDown,
        (false, true) => Icon::ChevronLeft,
        (false, false) => Icon::ChevronRight,
    };
    let chevron_x = if rtl {
        rect.right() - 7.0
    } else {
        rect.left() + 7.0
    };
    let chevron_rect = egui::Rect::from_center_size(
        egui::pos2(chevron_x, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    icon.paint(ui.painter(), chevron_rect.center(), color);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_job(egui::text::LayoutJob::simple(
            label.to_owned(),
            font,
            color,
            f32::INFINITY,
        ))
    });
    let label_x = if rtl {
        rect.right() - 18.0 - galley.size().x
    } else {
        rect.left() + 18.0
    };
    ui.painter().galley(
        egui::pos2(label_x, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    let toggled = response.clicked()
        || response.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
    (response, toggled)
}

/// How loud a banner is: its colour and its pictogram follow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Info,
}

/// A full-width alert banner: a tinted rounded frame, a painted
/// pictogram, text that wraps, and a closing cross with a translated
/// tooltip. Returns whether the user closed it.
pub fn banner(ui: &mut egui::Ui, severity: Severity, text: String, dismiss: &str) -> bool {
    let colors = palette(ui);
    let (color, icon) = match severity {
        Severity::Error => (colors.error, Icon::Cross),
        Severity::Info => (colors.muted, Icon::Info),
    };
    let mut frame = egui::Frame::NONE;
    frame.fill = color.gamma_multiply(0.12);
    frame.inner_margin = egui::Margin::symmetric(10, 6);
    frame.corner_radius = egui::CornerRadius::same(6);
    let mut closed = false;
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
            icon.paint(ui.painter(), rect.center(), color);
            ui.label(
                egui::RichText::new(text)
                    .small()
                    .color(ui.visuals().text_color()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                if response.clicked() {
                    closed = true;
                }
                let hover = response.hovered();
                let cross_color = if hover {
                    ui.visuals().text_color()
                } else {
                    colors.muted
                };
                Icon::Cross.paint(ui.painter(), rect.center(), cross_color);
                response.on_hover_text(dismiss);
            });
        });
    });
    closed
}

/// A dialog's validation button: the normal height, but filled with
/// the accent, like the main Start button.
pub fn accent_button(ui: &mut egui::Ui, text: &str, accent: Color32) -> egui::Response {
    let colors = palette(ui);
    ui.add(
        egui::Button::new(egui::RichText::new(text.to_owned()).color(colors.on_accent))
            .fill(accent),
    )
}

/// A short-lived confirmation shown at the bottom of the window,
/// without stealing the focus: "Paramètres enregistrés", "Règle
/// ajoutée"… The caller drops it when its time is up.
pub struct Toast {
    pub text: String,
    pub until: std::time::Instant,
    /// An offered undo: the toast turns clickable and shows this
    /// label until its time is up.
    pub action: Option<String>,
}
impl Toast {
    pub fn new(text: impl Into<String>) -> Self {
        Self::with_action(text, None)
    }
    /// A toast carrying one action, e.g. 'Règle retirée' with an
    /// 'Annuler' that puts it back.
    pub fn with_action(text: impl Into<String>, action: Option<&str>) -> Self {
        Self {
            text: text.into(),
            until: std::time::Instant::now() + std::time::Duration::from_secs(4),
            action: action.map(str::to_owned),
        }
    }
    pub fn shown(&self) -> bool {
        std::time::Instant::now() < self.until
    }
}

/// The three window buttons of the custom title bar, drawn by hand so
/// they look the same on every platform and in both themes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}
impl WindowButton {
    /// One clickable square of the title bar, its glyph painted with
    /// plain lines and rectangles, never a font.
    pub fn show(self, ui: &mut egui::Ui, maximized: bool) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 28.0), egui::Sense::click());
        let response = if self == Self::Close {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        let color = if response.hovered() {
            match self {
                Self::Close => palette(ui).error,
                _ => ui.visuals().text_color(),
            }
        } else {
            ui.visuals().text_color()
        };
        let painter = ui.painter_at(rect);
        let thickness = 1.5;
        let c = rect.center();
        match self {
            Self::Minimize => {
                let half = rect.width() * 0.2;
                painter.line_segment(
                    [egui::pos2(c.x - half, c.y), egui::pos2(c.x + half, c.y)],
                    egui::Stroke::new(thickness, color),
                );
            }
            Self::Maximize => {
                let half = 5.0;
                let small = egui::Rect::from_center_size(c, egui::vec2(half * 2.0, half * 2.0));
                painter.rect_stroke(
                    small,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(thickness, color),
                    egui::StrokeKind::Inside,
                );
                if maximized {
                    // The restore variant: a second outline peeking
                    // from behind the top edge.
                    let offset = egui::vec2(3.0, -3.0);
                    painter.rect_stroke(
                        small.translate(offset),
                        egui::CornerRadius::ZERO,
                        egui::Stroke::new(thickness, color),
                        egui::StrokeKind::Inside,
                    );
                    painter.line_segment(
                        [
                            egui::pos2(small.left() + offset.x, small.top() + half + 1.0),
                            egui::pos2(small.right(), small.top() + half + 1.0),
                        ],
                        egui::Stroke::new(thickness + 1.0, color),
                    );
                }
            }
            Self::Close => {
                let half = rect.width() * 0.15;
                painter.line_segment(
                    [
                        egui::pos2(c.x - half, c.y - half),
                        egui::pos2(c.x + half, c.y + half),
                    ],
                    egui::Stroke::new(thickness, color),
                );
                painter.line_segment(
                    [
                        egui::pos2(c.x - half, c.y + half),
                        egui::pos2(c.x + half, c.y - half),
                    ],
                    egui::Stroke::new(thickness, color),
                );
            }
        }
        response
    }
    pub fn clicked(self, response: &egui::Response, ctx: &egui::Context, maximized: bool) -> bool {
        if !response.clicked() {
            return false;
        }
        match self {
            Self::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Self::Maximize => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            Self::Close => return true,
        }
        false
    }
}

/// The resizable edges of a window without system decorations: thin
/// drag zones along the border, with the matching resize cursor.
/// Returns nothing but sends `BeginResize` when a drag starts.
pub fn resize_handles(ui: &egui::Ui, window: egui::Rect) {
    let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
    if maximized {
        return;
    }
    for (direction, rect) in [
        (
            egui::ResizeDirection::North,
            egui::Rect::from_min_max(
                egui::pos2(window.left(), window.top()),
                egui::pos2(window.right(), window.top() + 4.0),
            ),
        ),
        (
            egui::ResizeDirection::South,
            egui::Rect::from_min_max(
                egui::pos2(window.left(), window.bottom() - 4.0),
                egui::pos2(window.right(), window.bottom()),
            ),
        ),
        (
            egui::ResizeDirection::West,
            egui::Rect::from_min_max(
                egui::pos2(window.left(), window.top()),
                egui::pos2(window.left() + 4.0, window.bottom()),
            ),
        ),
        (
            egui::ResizeDirection::East,
            egui::Rect::from_min_max(
                egui::pos2(window.right() - 4.0, window.top()),
                egui::pos2(window.right(), window.bottom()),
            ),
        ),
        (
            egui::ResizeDirection::NorthWest,
            egui::Rect::from_min_max(
                window.left_top(),
                egui::pos2(window.left() + 8.0, window.top() + 8.0),
            ),
        ),
        (
            egui::ResizeDirection::NorthEast,
            egui::Rect::from_min_max(
                egui::pos2(window.right() - 8.0, window.top()),
                egui::pos2(window.right(), window.top() + 8.0),
            ),
        ),
        (
            egui::ResizeDirection::SouthWest,
            egui::Rect::from_min_max(
                egui::pos2(window.left(), window.bottom() - 8.0),
                egui::pos2(window.left() + 8.0, window.bottom()),
            ),
        ),
        (
            egui::ResizeDirection::SouthEast,
            egui::Rect::from_min_max(
                egui::pos2(window.right() - 8.0, window.bottom() - 8.0),
                window.right_bottom(),
            ),
        ),
    ] {
        let response = ui
            .interact(
                rect,
                ui.scope_id().with(("resize", direction as u8)),
                egui::Sense::drag(),
            )
            .on_hover_cursor(match direction {
                egui::ResizeDirection::North | egui::ResizeDirection::South => {
                    egui::CursorIcon::ResizeVertical
                }
                egui::ResizeDirection::East | egui::ResizeDirection::West => {
                    egui::CursorIcon::ResizeHorizontal
                }
                egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
                    egui::CursorIcon::ResizeNwSe
                }
                egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
                    egui::CursorIcon::ResizeNeSw
                }
            });
        if response.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
    }
}
