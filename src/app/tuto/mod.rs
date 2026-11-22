mod pages;
pub mod screens;
pub mod steps;
pub mod texts;

use crate::i18n::Language;
use crate::locals::Local;
use eframe::egui;
use std::net::Ipv4Addr;
use steps::{Link, Mode, steps_for};
use texts::Texts;

/// The bottom bar: its separator, its gap and its buttons.
const BAR_HEIGHT: f32 = 50.0;

/// Where the console's DNS address comes from on the first page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// One of the PC's interfaces, by index.
    Local(usize),
    /// The address typed in the "Autre adresse" field.
    Other,
}

/// How the assistant ended; the app applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Left without saving any address.
    Skip,
    /// Finished on the last page: save `answer`, and start the
    /// services if `start`.
    Finish { answer: Ipv4Addr, start: bool },
}

/// The setup assistant: the connection, the link and the address mode,
/// the console steps of that link and mode, and the end, one page at a
/// time.
pub struct Wizard {
    /// 0 is the connection, 1 the mode, then the console steps; the
    /// last page is the end.
    pub page: usize,
    pub mode: Mode,
    /// Wi-Fi or cable, chosen on the mode page.
    pub link: Link,
    pub choice: Choice,
    /// The "Autre adresse" field.
    pub other: String,
    locals: Vec<Local>,
    /// The address marked "recommandé".
    best: Option<Ipv4Addr>,
    /// The restart notice was closed.
    notice_closed: bool,
    /// The last frame's page was taller than its view: it scrolled, with
    /// the scroll bar showing.
    overflows: bool,
}

/// What a valid DNS address is for the console, the rule of the main
/// window's address field.
pub fn valid(text: &str) -> Option<Ipv4Addr> {
    text.trim()
        .parse::<Ipv4Addr>()
        .ok()
        .filter(|ip| !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()))
}

impl Wizard {
    /// `current`: the address of the main window's field, preselected
    /// when it is one of `locals`. An address typed there that is no
    /// interface fills "Autre adresse", so reopening the assistant keeps
    /// it; without one, `best` is preselected, or "Autre adresse" empty.
    pub fn new(locals: Vec<Local>, best: Option<Ipv4Addr>, current: Option<Ipv4Addr>) -> Self {
        let index = |wanted: Option<Ipv4Addr>| {
            locals
                .iter()
                .position(|(_, ip)| Some(*ip) == wanted)
                .map(Choice::Local)
        };
        let choice = match current {
            Some(_) => index(current).unwrap_or(Choice::Other),
            None => index(best).unwrap_or(Choice::Other),
        };
        let other = match choice {
            Choice::Other => current.map(|ip| ip.to_string()).unwrap_or_default(),
            Choice::Local(_) => String::new(),
        };
        Self {
            page: 0,
            mode: Mode::Auto,
            link: Link::Wifi,
            choice,
            other,
            locals,
            best,
            notice_closed: false,
            overflows: false,
        }
    }

    /// Connection, mode, the console steps of the link and mode, end.
    pub fn pages(&self) -> usize {
        2 + steps_for(self.mode, self.link).len() + 1
    }

    /// The chosen address, when it is a valid one.
    pub fn answer(&self) -> Option<Ipv4Addr> {
        match self.choice {
            Choice::Local(index) => self.locals.get(index).map(|(_, ip)| *ip),
            Choice::Other => valid(&self.other),
        }
    }

    /// Whether the page shown last scrolled: taller than its view, so
    /// with the scroll bar and, above its end, the fade.
    #[cfg(test)]
    pub fn overflows(&self) -> bool {
        self.overflows
    }

    /// Another mode has another number of steps: the page stays in it.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.page = self.page.min(self.pages() - 1);
    }

    /// The cable has fewer steps than Wi-Fi: the page stays in them.
    pub fn set_link(&mut self, link: Link) {
        self.link = link;
        self.page = self.page.min(self.pages() - 1);
    }

    /// The whole assistant in `ui`: header, current page, bottom bar.
    /// `serving` is the address the services run with right now, `None`
    /// while they are stopped: read on every frame, it follows a start
    /// or a stop from elsewhere (the tray) while the assistant is open.
    /// Returns how it ended, the frame it ends.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        language: Language,
        serving: Option<Ipv4Addr>,
    ) -> Option<Outcome> {
        // A page past the end (a public field, a shorter mode or link) shows
        // the last one rather than indexing out of the steps.
        self.page = self.page.min(self.pages() - 1);
        let texts = Texts::of(language);
        let rtl = language.rtl();
        egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(24.0)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                crate::ui::directed(ui, rtl, |ui| {
                    let full = ui.available_rect_before_wrap();
                    self.header(ui, texts, rtl);
                    ui.add_space(20.0);
                    let body = egui::Rect::from_min_max(
                        egui::pos2(full.left(), ui.cursor().top()),
                        egui::pos2(full.right(), full.bottom() - BAR_HEIGHT),
                    );
                    let layout = *ui.layout();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(body).layout(layout), |ui| {
                        // A page taller than the window (a small one, a
                        // narrow one with its full-width screen, a large
                        // zoom) says so to someone who never used the
                        // app: a solid scroll bar in the text colour, and
                        // the page fading out above the bottom bar while
                        // there is more below.
                        ui.spacing_mut().scroll = egui::style::ScrollStyle {
                            bar_width: 8.0,
                            foreground_color: true,
                            ..egui::style::ScrollStyle::solid()
                        };
                        // One scroll offset per page: a page read to
                        // its end does not open the next one scrolled.
                        let page = egui::ScrollArea::vertical()
                            .id_salt(self.page)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                crate::ui::directed(ui, rtl, |ui| {
                                    self.body(ui, texts, language, body.size(), serving);
                                });
                            });
                        let view = page.inner_rect;
                        self.overflows = page.content_size.y > view.height();
                        let below =
                            page.content_size.y - page.state.clamped_offset().y - view.height();
                        if self.overflows && below > 1.0 {
                            fade(ui, view);
                        }
                    });
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(full.left(), full.bottom() - BAR_HEIGHT),
                        full.max,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(layout), |ui| {
                        self.bottom_bar(ui, texts, rtl, serving)
                    })
                    .inner
                })
            })
            .inner
    }

    /// The title, the step counter and the progress bar.
    fn header(&self, ui: &mut egui::Ui, texts: &Texts, rtl: bool) {
        let colors = crate::ui::palette(ui);
        let counter = text(texts, "wizard.counter")
            .replace("{n}", &(self.page + 1).to_string())
            .replace("{total}", &self.pages().to_string());
        ui.horizontal(|ui| {
            ui.heading(text(texts, "wizard.title"));
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                ui.label(egui::RichText::new(counter).color(colors.muted));
            });
        });
        ui.add_space(8.0);
        // A thin bar, filled up to the current page from where the
        // text starts.
        let (bar, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(bar, 2.0, ui.visuals().faint_bg_color);
        let done = bar.width() * (self.page + 1) as f32 / self.pages() as f32;
        let mut filled = bar;
        if rtl {
            filled.set_left(bar.right() - done);
        } else {
            filled.set_width(done);
        }
        ui.painter().rect_filled(filled, 2.0, colors.success);
    }

    /// Previous at the start, then skip and the main action at the far
    /// end: running services cannot be started, only kept.
    fn bottom_bar(
        &mut self,
        ui: &mut egui::Ui,
        texts: &Texts,
        rtl: bool,
        serving: Option<Ipv4Addr>,
    ) -> Option<Outcome> {
        let colors = crate::ui::palette(ui);
        let mut outcome = None;
        ui.separator();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if self.page > 0 && ui.button(text(texts, "wizard.previous")).clicked() {
                self.page -= 1;
            }
            ui.with_layout(crate::ui::trailing(ui), |ui| {
                let answer = self.answer();
                if self.page == self.pages() - 1 {
                    ui.add_enabled_ui(answer.is_some(), |ui| {
                        let finish = |start| answer.map(|answer| Outcome::Finish { answer, start });
                        let label = |key| text(texts, key);
                        if serving.is_some() {
                            if crate::ui::primary_button(
                                ui,
                                label("wizard.finish"),
                                crate::ui::Icon::Check,
                                colors.success,
                            ) {
                                outcome = finish(false);
                            }
                        } else {
                            if crate::ui::primary_button(
                                ui,
                                label("wizard.start"),
                                crate::ui::Icon::Play,
                                colors.success,
                            ) {
                                outcome = finish(true);
                            }
                            ui.add_space(8.0);
                            if ui.button(label("wizard.finish")).clicked() {
                                outcome = finish(false);
                            }
                        }
                    });
                } else {
                    let icon = if rtl {
                        crate::ui::Icon::ChevronLeft
                    } else {
                        crate::ui::Icon::ChevronRight
                    };
                    let ready = self.page > 0 || answer.is_some();
                    let next = ui
                        .add_enabled_ui(ready, |ui| {
                            crate::ui::primary_button(
                                ui,
                                text(texts, "wizard.next"),
                                icon,
                                colors.success,
                            )
                        })
                        .inner;
                    if next && ready {
                        self.page += 1;
                    }
                }
                ui.add_space(12.0);
                if ui.link(text(texts, "wizard.skip")).clicked() {
                    outcome = Some(Outcome::Skip);
                }
            });
        });
        outcome
    }
}

/// How tall the fade over the bottom of a page that scrolls on is.
const FADE_HEIGHT: f32 = 36.0;

/// The bottom of `view` fading into the page's background: there is more
/// to scroll to.
fn fade(ui: &egui::Ui, view: egui::Rect) {
    let solid = ui.visuals().panel_fill;
    let clear = solid.gamma_multiply(0.0);
    let band = egui::Rect::from_min_max(
        egui::pos2(view.left(), view.bottom() - FADE_HEIGHT),
        view.max,
    );
    let mut mesh = egui::epaint::Mesh::default();
    for (pos, colour) in [
        (band.left_top(), clear),
        (band.right_top(), clear),
        (band.right_bottom(), solid),
        (band.left_bottom(), solid),
    ] {
        mesh.colored_vertex(pos, colour);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// A text of the assistant; a missing one shows its key, so the gap is
/// seen rather than hidden.
fn text(texts: &Texts, path: &str) -> String {
    texts.get(path).unwrap_or(path).to_owned()
}

/// The label of the main window's entries that reopen the assistant.
pub fn open_label(language: Language) -> String {
    text(Texts::of(language), "wizard.open")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8) -> Ipv4Addr {
        Ipv4Addr::new(192, 168, 1, last)
    }

    /// Two interfaces, the wired one recommended.
    fn wizard() -> Wizard {
        Wizard::new(
            vec![("wlan0".into(), ip(84)), ("eno1".into(), ip(27))],
            Some(ip(27)),
            None,
        )
    }

    /// A headless window of 1000 × 650 showing the assistant.
    struct Window {
        ctx: egui::Context,
        /// The address the services run with, as the app passes it on
        /// every frame; `None` while they are stopped.
        serving: std::cell::Cell<Option<Ipv4Addr>>,
    }

    impl Window {
        fn new() -> Self {
            let ctx = egui::Context::default();
            // The app's own spacing, so the page is as tall as on screen.
            crate::ui::theme::apply_appearance(&ctx, crate::ui::theme::ThemeChoice::Dark, 1.0);
            crate::ui::theme::install_fonts(&ctx);
            Self {
                ctx,
                serving: Default::default(),
            }
        }

        fn frame(
            &self,
            wizard: &mut Wizard,
            language: Language,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, Option<Outcome>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 650.0),
                )),
                events,
                ..Default::default()
            };
            let mut outcome = None;
            let mut output = self.ctx.run_ui(input, |root| {
                outcome = wizard.ui(root, language, self.serving.get());
            });
            output.textures_delta.clear();
            (output, outcome)
        }

        /// A settled frame: the first one only measures some widgets.
        fn show(&self, wizard: &mut Wizard, language: Language) -> egui::FullOutput {
            self.frame(wizard, language, vec![]);
            self.frame(wizard, language, vec![]).0
        }

        /// Presses and releases the pointer on the painted `text`, in
        /// French, and returns what the assistant answered.
        fn click(&self, wizard: &mut Wizard, text: &str) -> Option<Outcome> {
            let out = self.show(wizard, Language::Fr);
            let at = find(&out, text)
                .unwrap_or_else(|| panic!("« {text} » is not painted"))
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            let pressed = self.frame(
                wizard,
                Language::Fr,
                vec![egui::Event::PointerMoved(at), button(true)],
            );
            let released = self.frame(wizard, Language::Fr, vec![button(false)]);
            pressed.1.or(released.1)
        }
    }

    /// Every painted text, with where it was painted.
    fn painted(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
        fn visit(shape: &egui::epaint::Shape, found: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    let size = t.galley.size();
                    let min_x = match t.galley.job.halign {
                        egui::Align::Max => t.pos.x - size.x,
                        egui::Align::Center => t.pos.x - size.x / 2.0,
                        _ => t.pos.x,
                    };
                    let rect = egui::Rect::from_min_size(egui::pos2(min_x, t.pos.y), size);
                    found.push((t.galley.job.text.clone(), rect));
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

    /// Where the text that is exactly `text` was painted.
    fn find(out: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
        painted(out)
            .into_iter()
            .find(|(painted, _)| painted == text)
            .map(|(_, rect)| rect)
    }

    fn shows_containing(out: &egui::FullOutput, needle: &str) -> bool {
        painted(out).iter().any(|(text, _)| text.contains(needle))
    }

    #[test]
    fn the_recommended_address_is_preselected() {
        let w = Wizard::new(
            vec![("wlan0".into(), ip(84)), ("eno1".into(), ip(27))],
            Some(ip(27)),
            None,
        );
        assert_eq!(w.answer(), Some(ip(27)));
    }

    #[test]
    fn the_current_address_wins_over_the_recommended_one() {
        let w = Wizard::new(
            vec![("wlan0".into(), ip(84)), ("eno1".into(), ip(27))],
            Some(ip(27)),
            Some(ip(84)),
        );
        assert_eq!(w.choice, Choice::Local(0));
        assert_eq!(w.answer(), Some(ip(84)));
    }

    #[test]
    fn a_typed_address_is_kept_when_the_assistant_reopens() {
        // The main window's field holds an address of no interface.
        let typed = Ipv4Addr::new(10, 0, 0, 5);
        let w = Wizard::new(
            vec![("wlan0".into(), ip(84)), ("eno1".into(), ip(27))],
            Some(ip(27)),
            Some(typed),
        );
        assert_eq!(w.choice, Choice::Other);
        assert_eq!(w.other, "10.0.0.5");
        assert_eq!(w.answer(), Some(typed));
    }

    #[test]
    fn without_interface_only_a_typed_valid_address_counts() {
        let mut w = Wizard::new(vec![], None, None);
        assert_eq!(w.choice, Choice::Other);
        assert_eq!(w.answer(), None);
        for bad in [
            "",
            "abc",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "300.1.1.1",
        ] {
            w.other = bad.into();
            assert_eq!(w.answer(), None, "{bad}");
        }
        w.other = " 192.168.1.27 ".into();
        assert_eq!(w.answer(), Some(ip(27)));
    }

    #[test]
    fn the_page_count_follows_the_mode_and_the_page_stays_in_range() {
        let mut w = wizard();
        assert_eq!(w.pages(), 16);
        w.set_mode(Mode::Static);
        assert_eq!(w.pages(), 19);
        w.page = 18;
        w.set_mode(Mode::Auto);
        assert_eq!(w.page, 15);
    }

    #[test]
    fn the_page_count_follows_the_link_and_the_page_stays_in_range() {
        let mut w = wizard();
        assert_eq!(w.link, Link::Wifi);
        w.set_link(Link::Wired);
        assert_eq!(w.pages(), 12);
        w.set_mode(Mode::Static);
        assert_eq!(w.pages(), 15);
        w.set_link(Link::Wifi);
        w.page = 18;
        w.set_link(Link::Wired);
        assert_eq!(w.page, 14);
        w.set_link(Link::Wifi);
        assert_eq!((w.page, w.pages()), (14, 19));
    }

    #[test]
    fn choosing_the_cable_on_the_mode_page_shortens_the_assistant() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 1;
        let fr = Texts::of(Language::Fr);
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, fr.get("wizard.linkTitle").unwrap()).is_some());
        for key in ["linkWifiText", "linkWiredText"] {
            let description = fr.get(&format!("wizard.{key}")).unwrap();
            assert!(find(&out, description).is_some(), "{description}");
        }
        // The link comes before the modes.
        let wifi = find(&out, "Wi-Fi").unwrap();
        let auto = find(&out, fr.get("page.modes.auto.label").unwrap()).unwrap();
        assert!(wifi.top() < auto.top());
        assert!(find(&out, "Étape 2 sur 16").is_some());
        let warning = fr.get("wizard.linkWiredWarning").unwrap();
        assert!(!shows_containing(&out, warning));
        window.click(&mut w, "Câble (Ethernet)");
        assert_eq!(w.link, Link::Wired);
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Étape 2 sur 12").is_some());
        // Under its label, in the warnings' colour.
        assert!(shows_containing(&out, &format!("Important : {warning}")));
        window.click(&mut w, "Wi-Fi");
        let out = window.show(&mut w, Language::Fr);
        assert!(!shows_containing(&out, warning));
        w.set_link(Link::Wired);
        // The next page is the cable's own first step after the menus.
        w.page = 4;
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, fr.get("steps.wired.title").unwrap()).is_some());
        assert!(shows_containing(&out, &format!("Important : {warning}")));
    }

    #[test]
    fn the_mode_page_fits_the_window_without_scrolling() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 1;
        w.set_mode(Mode::Offline);
        let fr = Texts::of(Language::Fr);
        let warning = fr.get("wizard.linkWiredWarning").unwrap();
        // On Wi-Fi, and on the cable with its warning, the tallest the
        // page gets.
        for link in Link::ALL {
            w.set_link(link);
            let out = window.show(&mut w, Language::Fr);
            assert_eq!(shows_containing(&out, warning), link == Link::Wired);
            assert!(!w.overflows(), "{link:?}");
            // The page scrolls above the bottom bar: 24 points of
            // margin and the bar at the bottom of the 650 high window.
            let page_bottom = 650.0 - 24.0 - BAR_HEIGHT;
            for last in [
                fr.get("page.modes.offline.description").unwrap(),
                fr.get("wizard.examplesNote").unwrap(),
            ] {
                let rect = find(&out, last).unwrap_or_else(|| panic!("{last}"));
                assert!(rect.bottom() <= page_bottom, "{link:?} {last}: {rect:?}");
            }
        }
    }

    #[test]
    fn next_is_disabled_until_an_address_is_chosen() {
        let window = Window::new();
        let mut w = Wizard::new(vec![], None, None);
        assert_eq!(window.click(&mut w, "Suivant"), None);
        assert_eq!(w.page, 0);
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(&out, "Aucune connexion réseau détectée"));
        // A wrong address says so; a right one opens the way.
        w.other = "abc".into();
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(
            &out,
            "Saisissez une adresse IPv4 de ce PC"
        ));
        w.other = "192.168.1.27".into();
        let out = window.show(&mut w, Language::Fr);
        assert!(!shows_containing(
            &out,
            "Saisissez une adresse IPv4 de ce PC"
        ));
        window.click(&mut w, "Suivant");
        assert_eq!(w.page, 1);
    }

    #[test]
    fn next_and_previous_walk_the_pages_and_the_counter_follows() {
        let window = Window::new();
        let mut w = wizard();
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Étape 1 sur 16").is_some());
        assert!(find(&out, "Précédent").is_none());
        assert_eq!(window.click(&mut w, "Suivant"), None);
        assert_eq!(w.page, 1);
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Étape 2 sur 16").is_some());
        window.click(&mut w, "Suivant");
        assert_eq!(w.page, 2);
        window.click(&mut w, "Précédent");
        assert_eq!(w.page, 1);
    }

    #[test]
    fn the_mode_page_offers_three_modes_and_their_summary() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 1;
        let fr = Texts::of(Language::Fr);
        let out = window.show(&mut w, Language::Fr);
        for mode in Mode::ALL {
            let label = fr.get(&format!("page.modes.{}.label", mode.key())).unwrap();
            assert!(find(&out, label).is_some(), "{label}");
        }
        assert!(shows_containing(&out, "Automatique"));
        assert!(!shows_containing(&out, "adresse bidon"));
        assert!(!shows_containing(
            &out,
            "Les adresses fixes sont des exemples"
        ));
        window.click(&mut w, fr.get("page.modes.offline.label").unwrap());
        assert_eq!(w.mode, Mode::Offline);
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(&out, "adresse bidon"));
        assert!(shows_containing(
            &out,
            "Les adresses fixes sont des exemples"
        ));
        assert!(find(&out, "Étape 2 sur 19").is_some());
    }

    #[test]
    fn skip_is_offered_on_every_page_and_returns_skip() {
        let window = Window::new();
        let mut w = wizard();
        for page in 0..w.pages() {
            w.page = page;
            assert_eq!(
                window.click(&mut w, "Passer le tutoriel"),
                Some(Outcome::Skip),
                "page {page}"
            );
        }
    }

    #[test]
    fn the_last_page_finishes_with_or_without_starting() {
        let window = Window::new();
        let mut w = wizard();
        w.page = w.pages() - 1;
        assert_eq!(
            window.click(&mut w, "Démarrer DNS + HTTP"),
            Some(Outcome::Finish {
                answer: ip(27),
                start: true
            })
        );
        assert_eq!(
            window.click(&mut w, "Terminer"),
            Some(Outcome::Finish {
                answer: ip(27),
                start: false
            })
        );
    }

    #[test]
    fn with_running_services_the_last_page_only_finishes() {
        let window = Window::new();
        window.serving.set(Some(ip(27)));
        let mut w = Wizard::new(vec![("eno1".into(), ip(27))], Some(ip(27)), Some(ip(27)));
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(
            &out,
            "Les services tournent avec 192.168.1.27."
        ));
        w.page = w.pages() - 1;
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Démarrer DNS + HTTP").is_none());
        assert_eq!(
            window.click(&mut w, "Terminer"),
            Some(Outcome::Finish {
                answer: ip(27),
                start: false
            })
        );
    }

    #[test]
    fn the_assistant_follows_services_started_or_stopped_meanwhile() {
        let window = Window::new();
        let mut w = wizard();
        // Started from the tray while the assistant is open.
        window.serving.set(Some(ip(27)));
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(
            &out,
            "Les services tournent avec 192.168.1.27."
        ));
        w.page = w.pages() - 1;
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Démarrer DNS + HTTP").is_none());
        // Stopped again: the end page offers to start them.
        window.serving.set(None);
        assert_eq!(
            window.click(&mut w, "Démarrer DNS + HTTP"),
            Some(Outcome::Finish {
                answer: ip(27),
                start: true
            })
        );
        w.page = 0;
        let out = window.show(&mut w, Language::Fr);
        assert!(!shows_containing(&out, "Les services tournent avec"));
    }

    #[test]
    fn the_end_text_asks_to_start_only_stopped_services() {
        let window = Window::new();
        let mut w = wizard();
        w.page = w.pages() - 1;
        let out = window.show(&mut w, Language::Fr);
        assert!(shows_containing(&out, "Démarrez les services"));
        window.serving.set(Some(ip(27)));
        let out = window.show(&mut w, Language::Fr);
        assert!(!shows_containing(&out, "Démarrez les services"));
        assert!(shows_containing(
            &out,
            "Lancez le test de connexion sur la console : elle apparaîtra dans la liste."
        ));
    }

    #[test]
    fn a_page_out_of_range_shows_the_last_one() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 999;
        let out = window.show(&mut w, Language::Fr);
        assert_eq!(w.page, w.pages() - 1);
        assert!(find(&out, "Étape 16 sur 16").is_some());
    }

    #[test]
    fn a_language_change_keeps_the_page() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 5;
        window.show(&mut w, Language::Fr);
        let out = window.show(&mut w, Language::En);
        assert_eq!(w.page, 5);
        let step = steps_for(Mode::Auto, Link::Wifi)[3];
        let title = Texts::of(Language::En)
            .get(&format!("steps.{}.title", step.id))
            .unwrap();
        assert!(find(&out, title).is_some(), "{title}");
        assert!(find(&out, "Step 6 of 16").is_some());
    }

    #[test]
    fn the_step_text_shows_the_chosen_address() {
        let window = Window::new();
        let mut w = wizard();
        w.page = 2 + steps_for(Mode::Auto, Link::Wifi)
            .iter()
            .position(|s| s.id == "dnsPrimary")
            .unwrap();
        let out = window.show(&mut w, Language::Fr);
        assert!(find(&out, "Saisir le DNS primaire").is_some());
        assert!(shows_containing(&out, "saisissez 192.168.1.27"));
        // Its tip, under its label.
        assert!(shows_containing(&out, "Astuce : Une fois validée"));
    }
}
