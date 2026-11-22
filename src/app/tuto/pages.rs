//! The bodies of the assistant's pages: the connection, the address
//! mode, a console step and the end. The state, the navigation and the
//! frame around them live in the parent module.

use super::steps::{Mode, Step, Values, steps_for};
use super::texts::{self, Span, Texts};
use super::{Choice, Wizard, screens, text, valid};
use crate::i18n::Language;
use eframe::egui;
use std::net::Ipv4Addr;

/// Below this width the step text goes above the console screen.
const NARROW: f32 = 720.0;
/// The text column beside the console screen.
const TEXT_WIDTH: f32 = 290.0;
/// The narrowest console screen worth reading.
const MIN_SCREEN: f32 = 360.0;

impl Wizard {
    /// The current page, in a scrolling area of `size`: its width picks
    /// the narrow layout, its height bounds the console screen.
    /// `serving`: the address the services run with, if they run.
    pub(super) fn body(
        &mut self,
        ui: &mut egui::Ui,
        texts: &Texts,
        language: Language,
        size: egui::Vec2,
        serving: Option<Ipv4Addr>,
    ) {
        let values = Values::for_pc(self.answer().unwrap_or(Ipv4Addr::UNSPECIFIED));
        let narrow = size.x < NARROW;
        match self.page {
            0 => self.connection(ui, texts, language, serving),
            1 => self.mode_page(ui, texts, &values, narrow),
            page if page == self.pages() - 1 => {
                title(ui, &text(texts, "wizard.endTitle"));
                ui.add_space(10.0);
                // Running services are not to be started again.
                let key = match serving {
                    Some(_) => "wizard.endTextRunning",
                    None => "wizard.endText",
                };
                paragraph(ui, texts, &values, self.mode, &text(texts, key));
            }
            page => {
                let step = steps_for(self.mode)[page - 2];
                self.step(ui, texts, &values, step, narrow, size.y);
            }
        }
    }

    /// Which address of this PC the console will use as its DNS; while
    /// the services run with `serving`, a notice says a change restarts
    /// them.
    fn connection(
        &mut self,
        ui: &mut egui::Ui,
        texts: &Texts,
        language: Language,
        serving: Option<Ipv4Addr>,
    ) {
        let colors = crate::ui::palette(ui);
        let values = Values::for_pc(Ipv4Addr::UNSPECIFIED);
        ui.set_max_width(560.0);
        title(ui, &text(texts, "wizard.connectionTitle"));
        ui.add_space(10.0);
        paragraph(
            ui,
            texts,
            &values,
            self.mode,
            &text(texts, "wizard.connectionText"),
        );
        if let Some(ip) = serving
            && !self.notice_closed
        {
            ui.add_space(12.0);
            let notice = text(texts, "wizard.restartNotice").replace("{ip}", &ip.to_string());
            self.notice_closed = crate::ui::banner(
                ui,
                crate::ui::Severity::Info,
                notice,
                language.text("Dismiss"),
            );
        }
        ui.add_space(16.0);
        if self.locals.is_empty() {
            paragraph(
                ui,
                texts,
                &values,
                self.mode,
                &text(texts, "wizard.noInterface"),
            );
            ui.add_space(10.0);
        }
        // The choices sit in a box, like the main window's fields in
        // their cards: the address field stands out from it.
        boxed(ui, |ui| {
            for (index, (name, ip)) in self.locals.iter().enumerate() {
                ui.horizontal(|ui| {
                    let chosen = self.choice == Choice::Local(index);
                    if ui.radio(chosen, format!("{ip}  ·  {name}")).clicked() {
                        self.choice = Choice::Local(index);
                    }
                    if Some(*ip) == self.best {
                        ui.label(
                            egui::RichText::new(text(texts, "wizard.recommended"))
                                .small()
                                .color(colors.success),
                        );
                    }
                });
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                let label = text(texts, "wizard.otherAddress");
                if self.locals.is_empty() {
                    ui.label(label);
                } else if ui.radio(self.choice == Choice::Other, label).clicked() {
                    self.choice = Choice::Other;
                }
                ui.add_space(8.0);
                let field =
                    ui.add(egui::TextEdit::singleline(&mut self.other).desired_width(180.0));
                // Typing an address chooses it.
                if field.changed() || field.gained_focus() {
                    self.choice = Choice::Other;
                }
            });
            if !self.other.trim().is_empty() && valid(&self.other).is_none() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(text(texts, "wizard.invalidAddress"))
                        .small()
                        .color(colors.error),
                );
            }
        });
    }

    /// The three address modes, with what each one sets on the console.
    fn mode_page(&mut self, ui: &mut egui::Ui, texts: &Texts, values: &Values, narrow: bool) {
        title(ui, &text(texts, "wizard.modeTitle"));
        ui.add_space(16.0);
        if narrow {
            self.modes(ui, texts);
            ui.add_space(16.0);
            self.summary(ui, texts, values);
        } else {
            ui.horizontal_top(|ui| {
                ui.allocate_ui(egui::vec2(380.0, 0.0), |ui| {
                    ui.set_width(380.0);
                    crate::ui::column(ui, |ui| self.modes(ui, texts));
                });
                ui.add_space(24.0);
                crate::ui::column(ui, |ui| self.summary(ui, texts, values));
            });
        }
    }

    fn modes(&mut self, ui: &mut egui::Ui, texts: &Texts) {
        let colors = crate::ui::palette(ui);
        for mode in Mode::ALL {
            let key = |part: &str| format!("page.modes.{}.{part}", mode.key());
            let label = egui::RichText::new(text(texts, &key("label"))).font(semibold(15.0));
            if ui.radio(self.mode == mode, label).clicked() {
                self.set_mode(mode);
            }
            ui.horizontal(|ui| {
                // Under the label, past the radio button.
                ui.add_space(24.0);
                ui.label(egui::RichText::new(text(texts, &key("description"))).color(colors.muted));
            });
            ui.add_space(12.0);
        }
    }

    /// "Réglages à appliquer": the settings of the mode, in the order
    /// the console shows them.
    fn summary(&self, ui: &mut egui::Ui, texts: &Texts, values: &Values) {
        const ALL: &[Mode] = &Mode::ALL;
        const SUMMARY: [(&str, &[Mode]); 7] = [
            ("ipv6", ALL),
            ("ipAuto", &[Mode::Auto]),
            ("ipStatic", &[Mode::Static, Mode::Offline]),
            ("gateway", &[Mode::Static]),
            ("gatewayOffline", &[Mode::Offline]),
            ("dns", ALL),
            ("autoConnect", ALL),
        ];
        let colors = crate::ui::palette(ui);
        boxed(ui, |ui| {
            ui.label(
                egui::RichText::new(text(texts, "page.summaryTitle"))
                    .font(semibold(15.0))
                    .color(ui.visuals().strong_text_color()),
            );
            ui.add_space(8.0);
            for (key, modes) in SUMMARY {
                if modes.contains(&self.mode) {
                    let line = text(texts, &format!("summary.{key}"));
                    let mut spans = vec![Span::Plain("•  ".into())];
                    spans.extend(texts::spans(&line, texts, values, self.mode));
                    ui.label(texts::layout(ui, &spans));
                    ui.add_space(2.0);
                }
            }
            if self.mode != Mode::Auto {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(text(texts, "wizard.examplesNote"))
                        .small()
                        .color(colors.muted),
                );
            }
        });
    }

    /// One console step: its text and notes beside, or above, the
    /// console screen it describes.
    fn step(
        &self,
        ui: &mut egui::Ui,
        texts: &Texts,
        values: &Values,
        step: &Step,
        narrow: bool,
        height: f32,
    ) {
        let words = |ui: &mut egui::Ui| {
            let colors = crate::ui::palette(ui);
            title(ui, &text(texts, &format!("steps.{}.title", step.id)));
            ui.add_space(10.0);
            let body = text(texts, &format!("steps.{}.text", step.id));
            paragraph(ui, texts, values, self.mode, &body);
            for (kind, label, color) in [
                ("tip", "page.tipLabel", ui.visuals().strong_text_color()),
                ("warning", "page.warningLabel", colors.warning),
            ] {
                if let Some(note) = texts.note(step.id, kind, self.mode) {
                    ui.add_space(14.0);
                    boxed(ui, |ui| {
                        let mut spans =
                            vec![Span::Bold(text(texts, label)), Span::Plain(" ".into())];
                        spans.extend(texts::spans(note, texts, values, self.mode));
                        let mut job = texts::layout(ui, &spans);
                        job.sections[0].format.color = color;
                        ui.label(job);
                    });
                }
            }
        };
        let screen = |ui: &mut egui::Ui, width: f32| {
            let colors = crate::ui::palette(ui);
            screens::show(ui, width, &step.screen, texts, values, self.mode);
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(text(texts, "wizard.screenCaption"))
                    .small()
                    .color(colors.muted),
            );
        };
        if narrow {
            words(ui);
            ui.add_space(20.0);
            // The screen fills what the text leaves of the page, caption
            // included, down to a readable size; below that the page
            // scrolls.
            let left = height - (ui.cursor().top() - ui.max_rect().top()) - 30.0;
            let width = ui
                .available_width()
                .min((left * 16.0 / 9.0).max(MIN_SCREEN));
            screen(ui, width);
        } else {
            ui.horizontal_top(|ui| {
                ui.allocate_ui(egui::vec2(TEXT_WIDTH, 0.0), |ui| {
                    ui.set_width(TEXT_WIDTH);
                    crate::ui::column(ui, words);
                });
                ui.add_space(20.0);
                // As wide as the room allows, but never taller than the
                // page, caption included.
                let width = ui.available_width().min((height - 30.0) * 16.0 / 9.0);
                crate::ui::column(ui, |ui| screen(ui, width));
            });
        }
    }
}

fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

/// A page's own title, under the assistant's.
fn title(ui: &mut egui::Ui, title: &str) {
    ui.label(
        egui::RichText::new(title)
            .font(semibold(18.0))
            .color(ui.visuals().strong_text_color()),
    );
}

/// A text with its markup: console labels in bold, values in colour.
fn paragraph(ui: &mut egui::Ui, texts: &Texts, values: &Values, mode: Mode, text: &str) {
    let spans = texts::spans(text, texts, values, mode);
    ui.label(texts::layout(ui, &spans));
}

/// The quiet framed box of the tips and of the summary.
fn boxed(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(8.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        });
}
