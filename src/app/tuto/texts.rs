//! The assistant's texts: one JSON file per language, English behind
//! each of them and behind every interface language that has no file.

use super::steps::{Link, Mode, Values};
use crate::i18n::Language;
use eframe::egui;
use serde_json::Value;
use std::sync::OnceLock;

const EN: &str = include_str!("../../../lang/tuto/en.json");

/// Every file of `lang/tuto/`, by name, English first. The French one is
/// the reference: every file has its keys and no other.
const FILES: [(&str, &str); 13] = [
    ("en", EN),
    ("fr", include_str!("../../../lang/tuto/fr.json")),
    ("en-GB", include_str!("../../../lang/tuto/en-GB.json")),
    ("de", include_str!("../../../lang/tuto/de.json")),
    ("es", include_str!("../../../lang/tuto/es.json")),
    ("it", include_str!("../../../lang/tuto/it.json")),
    ("nl", include_str!("../../../lang/tuto/nl.json")),
    ("pt", include_str!("../../../lang/tuto/pt.json")),
    ("ru", include_str!("../../../lang/tuto/ru.json")),
    ("ja", include_str!("../../../lang/tuto/ja.json")),
    ("ko", include_str!("../../../lang/tuto/ko.json")),
    ("zh-Hans", include_str!("../../../lang/tuto/zh-Hans.json")),
    ("zh-Hant", include_str!("../../../lang/tuto/zh-Hant.json")),
];

/// A language's table and the English one it falls back on.
pub struct Texts {
    language: Value,
    english: Value,
}

impl Texts {
    /// The file of an interface language; the languages without one read
    /// English. Six files have no interface language yet (en-GB, nl, ru,
    /// ja, ko, zh-Hant): they ship and the tests check them, but nothing
    /// shows them.
    pub fn of(language: Language) -> &'static Texts {
        Self::file(match language {
            Language::En => "en",
            Language::Fr => "fr",
            Language::Es => "es",
            Language::De => "de",
            Language::It => "it",
            Language::Pt => "pt",
            Language::Zh => "zh-Hans",
            Language::Id | Language::Hi | Language::Bn | Language::Ar | Language::Ur => "en",
        })
    }

    /// The file `name` of `lang/tuto/`, English behind it; English for a
    /// name no file has.
    fn file(name: &str) -> &'static Texts {
        static LOADED: OnceLock<Vec<Texts>> = OnceLock::new();
        let loaded = LOADED.get_or_init(|| {
            FILES
                .iter()
                .map(|(_, json)| Texts::from_json(json, EN))
                .collect()
        });
        let index = FILES.iter().position(|(file, _)| *file == name);
        &loaded[index.unwrap_or(0)]
    }

    /// A file that does not parse reads as empty; the tests make sure
    /// none ships that way.
    fn from_json(language: &str, english: &str) -> Texts {
        let parse = |json: &str| serde_json::from_str(json).unwrap_or(Value::Null);
        Texts {
            language: parse(language),
            english: parse(english),
        }
    }

    /// A text by dotted path ("steps.dnsPrimary.title"): the language's
    /// own, else the English one, else nothing.
    pub fn get(&self, path: &str) -> Option<&str> {
        fn find<'a>(root: &'a Value, path: &str) -> Option<&'a str> {
            path.split('.')
                .try_fold(root, |node, key| node.get(key))
                .and_then(Value::as_str)
        }
        find(&self.language, path).or_else(|| find(&self.english, path))
    }

    /// A console label, or the key itself when the file has none.
    pub fn console<'a>(&'a self, key: &'a str) -> &'a str {
        self.get(&format!("console.{key}")).unwrap_or(key)
    }

    /// The four rows of the on-screen keyboard.
    pub fn keyboard_rows(&self) -> [&str; 4] {
        fn rows(root: &Value) -> Option<[&str; 4]> {
            let list = root.get("console")?.get("keyboardRows")?.as_array()?;
            let row = |i: usize| list.get(i)?.as_str();
            Some([row(0)?, row(1)?, row(2)?, row(3)?])
        }
        rows(&self.language)
            .or_else(|| rows(&self.english))
            .unwrap_or([""; 4])
    }

    /// A step's text or note of one kind ("text", "tip", "warning"): the
    /// one for the mode ("tip_offline") wins, then on the cable the one
    /// for it ("text_wired"), then the general one.
    /// Precedence: mode variant, then wired variant, then plain; there is
    /// no combined mode and wired key ("tip_offline_wired").
    pub fn note(&self, step: &str, kind: &str, mode: Mode, link: Link) -> Option<&str> {
        let variant = |suffix: &str| self.get(&format!("steps.{step}.{kind}_{suffix}"));
        variant(mode.key())
            .or_else(|| match link {
                Link::Wired => variant(link.key()),
                Link::Wifi => None,
            })
            .or_else(|| self.get(&format!("steps.{step}.{kind}")))
    }
}

/// One styled piece of a tutorial text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Plain(String),
    Bold(String),
    /// A console label, written the way the console shows it.
    Label(String),
    /// An example value to type, shown in monospace.
    Value(String),
    /// A controller button ("A", "+"…).
    Button(String),
}

/// Reads the markup of a text: `{c:key}` is a console label, `{v:key}` an
/// example value, `{btn:A}` a button, `**x**` bold. Anything that is not
/// well-formed (unknown value key, unclosed or unknown tag) stays as written,
/// so a typo in a text file shows up on screen instead of vanishing.
pub fn spans(text: &str, texts: &Texts, values: &Values, mode: Mode) -> Vec<Span> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    // Pushes the pending plain text, so adjacent plain pieces merge.
    fn flush(plain: &mut String, out: &mut Vec<Span>) {
        if !plain.is_empty() {
            out.push(Span::Plain(std::mem::take(plain)));
        }
    }
    while let Some(first) = rest.chars().next() {
        let tagged = if first == '{' {
            rest.find('}').and_then(|end| {
                let inner = &rest[1..end];
                let span = match inner.split_once(':')? {
                    ("c", key) => Span::Label(texts.console(key).to_string()),
                    ("v", key) => Span::Value(values.get(key, mode)?),
                    ("btn", label) if !label.is_empty() => Span::Button(label.to_string()),
                    _ => return None,
                };
                Some((span, end + 1))
            })
        } else if let Some(body) = rest.strip_prefix("**") {
            body.find("**")
                .filter(|&end| end > 0)
                .map(|end| (Span::Bold(body[..end].to_string()), end + 4))
        } else {
            None
        };
        match tagged {
            Some((span, used)) => {
                flush(&mut plain, &mut out);
                out.push(span);
                rest = &rest[used..];
            }
            None => {
                plain.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    flush(&mut plain, &mut out);
    out
}

/// The spans as one wrapped paragraph: labels, bold and buttons in SemiBold,
/// values in monospace green, the rest in body text.
pub fn layout(ui: &egui::Ui, spans: &[Span]) -> egui::text::LayoutJob {
    use egui::{FontFamily, FontId, TextFormat};
    let colors = crate::ui::palette(ui);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let strong = |color| TextFormat {
        font_id: FontId::new(14.0, FontFamily::Name("semibold".into())),
        color,
        line_height: Some(21.0),
        ..Default::default()
    };
    for span in spans {
        let (text, format) = match span {
            Span::Plain(text) => (
                text,
                TextFormat {
                    font_id: FontId::proportional(14.0),
                    color: ui.visuals().text_color(),
                    line_height: Some(21.0),
                    ..Default::default()
                },
            ),
            Span::Bold(text) | Span::Label(text) | Span::Button(text) => {
                (text, strong(ui.visuals().strong_text_color()))
            }
            Span::Value(text) => (
                text,
                TextFormat {
                    font_id: FontId::monospace(14.0),
                    color: colors.success,
                    line_height: Some(21.0),
                    ..Default::default()
                },
            ),
        };
        job.append(text, 0.0, format);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tuto::steps::STEPS;
    use std::collections::BTreeSet;

    fn values() -> Values {
        Values::for_pc([192, 168, 1, 27].into())
    }

    #[test]
    fn markup_becomes_spans() {
        let t = Texts::of(Language::Fr);
        assert_eq!(
            spans(
                "Sur {c:save}, tapez {v:dnsPrimary} puis {btn:A}, **vite**.",
                t,
                &values(),
                Mode::Auto
            ),
            vec![
                Span::Plain("Sur ".into()),
                Span::Label("Sauvegarder".into()),
                Span::Plain(", tapez ".into()),
                Span::Value("192.168.1.27".into()),
                Span::Plain(" puis ".into()),
                Span::Button("A".into()),
                Span::Plain(", ".into()),
                Span::Bold("vite".into()),
                Span::Plain(".".into())
            ]
        );
    }

    #[test]
    fn malformed_markup_is_shown_as_written() {
        let t = Texts::of(Language::Fr);
        let v = values();
        for text in [
            "{c:nope}",
            "{v:nope}",
            "a {c:save",
            "**a",
            "{x:y}",
            "{}",
            "",
        ] {
            let _ = spans(text, t, &v, Mode::Auto);
        }
        let plain = |s: &str| vec![Span::Plain(s.into())];
        assert_eq!(spans("{v:nope}", t, &v, Mode::Auto), plain("{v:nope}"));
        assert_eq!(spans("a {c:save", t, &v, Mode::Auto), plain("a {c:save"));
        assert_eq!(spans("**a", t, &v, Mode::Auto), plain("**a"));
        assert_eq!(spans("{x:y}", t, &v, Mode::Auto), plain("{x:y}"));
        assert_eq!(spans("{}", t, &v, Mode::Auto), plain("{}"));
        assert_eq!(spans("{btn:}", t, &v, Mode::Auto), plain("{btn:}"));
        assert_eq!(
            spans("{c:nope}", t, &v, Mode::Auto),
            vec![Span::Label("nope".into())]
        );
        assert_eq!(spans("", t, &v, Mode::Auto), vec![]);
        assert_eq!(
            spans("{btn:+} é**é**", t, &v, Mode::Auto),
            vec![
                Span::Button("+".into()),
                Span::Plain(" é".into()),
                Span::Bold("é".into())
            ]
        );
    }

    /// The `{c:key}` labels a text names.
    fn labels(text: &str) -> Vec<&str> {
        text.split("{c:")
            .skip(1)
            .filter_map(|rest| rest.split_once('}').map(|(key, _)| key))
            .collect()
    }

    #[test]
    fn every_shipped_text_resolves_all_its_placeholders() {
        fn collect(value: &Value, prefix: &str, out: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        collect(child, &format!("{prefix}.{key}"), out);
                    }
                }
                Value::String(_) => out.push(prefix.to_string()),
                _ => {}
            }
        }
        let v = values();
        for (name, _) in FILES {
            let t = Texts::file(name);
            let mut paths = Vec::new();
            for root in ["summary", "page", "wizard"] {
                if let Some(node) = t.language.get(root) {
                    collect(node, root, &mut paths);
                }
            }
            for step in STEPS {
                paths.push(format!("steps.{}.title", step.id));
            }
            assert!(paths.len() > 40, "{name}: {} texts", paths.len());
            for mode in Mode::ALL {
                for link in Link::ALL {
                    let mut texts: Vec<&str> = paths.iter().filter_map(|p| t.get(p)).collect();
                    for step in STEPS {
                        for kind in ["text", "tip", "warning"] {
                            texts.extend(t.note(step.id, kind, mode, link));
                        }
                    }
                    for text in texts {
                        for span in spans(text, t, &v, mode) {
                            if let Span::Plain(s) = span {
                                for tag in ["{c:", "{v:", "{btn:"] {
                                    assert!(!s.contains(tag), "{name} {mode:?} {link:?}: {text}");
                                }
                            }
                        }
                        // A label is the file's own, never the English one.
                        for key in labels(text) {
                            assert!(
                                t.language["console"][key].is_string(),
                                "{name}: {{c:{key}}} in {text}"
                            );
                        }
                    }
                }
            }
        }
    }

    fn paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    paths(child, &path, out);
                }
            }
            _ => {
                out.insert(prefix.to_string());
            }
        }
    }

    #[test]
    fn each_interface_language_reads_its_own_file_or_english() {
        assert_eq!(
            Texts::of(Language::Fr).get("steps.dnsPrimary.title"),
            Some("Saisir le DNS primaire")
        );
        assert_eq!(
            Texts::of(Language::Es).get("wizard.next"),
            Some("Siguiente")
        );
        assert_eq!(Texts::of(Language::Id).get("wizard.next"), Some("Next"));
        // Chinese reads the simplified file, whose Proxy section differs.
        assert_eq!(Texts::of(Language::Zh).console("proxy"), "代理服务器");
        for language in Language::ALL {
            let file = match language {
                Language::Fr => "fr",
                Language::Es => "es",
                Language::De => "de",
                Language::It => "it",
                Language::Pt => "pt",
                Language::Zh => "zh-Hans",
                _ => "en",
            };
            assert!(
                std::ptr::eq(Texts::of(language), Texts::file(file)),
                "{language:?} reads {file}"
            );
        }
        assert_eq!(Texts::of(Language::Fr).get("steps.nope.title"), None);
        assert_eq!(Texts::of(Language::Fr).console("nope"), "nope");
        assert_eq!(Texts::file("nope").get("wizard.next"), Some("Next"));
    }

    #[test]
    fn every_file_of_the_folder_is_embedded() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lang/tuto");
        let mut found: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .filter_map(|entry| {
                let name = entry.unwrap().file_name().into_string().unwrap();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .collect();
        found.sort();
        let mut embedded: Vec<String> = FILES.iter().map(|(name, _)| name.to_string()).collect();
        embedded.sort();
        assert_eq!(found, embedded);
    }

    #[test]
    fn every_file_has_the_french_keys_and_no_other() {
        let flatten = |json: &str| {
            let mut out = BTreeSet::new();
            paths(&serde_json::from_str(json).unwrap(), "", &mut out);
            out
        };
        let french = flatten(FILES[1].1);
        assert!(french.contains("console.keyboardRows"));
        for (name, json) in FILES {
            let keys = flatten(json);
            let missing: Vec<_> = french.difference(&keys).collect();
            let extra: Vec<_> = keys.difference(&french).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "{name}: missing {missing:?}, extra {extra:?}"
            );
        }
    }

    #[test]
    fn every_step_has_a_title_and_a_text_in_every_file() {
        for step in STEPS {
            for (name, _) in FILES {
                for part in ["title", "text"] {
                    assert!(
                        Texts::file(name)
                            .get(&format!("steps.{}.{part}", step.id))
                            .is_some(),
                        "{name} {} {part}",
                        step.id
                    );
                }
            }
        }
    }

    #[test]
    fn the_cable_ends_with_the_same_offline_tip_as_wifi() {
        for (name, _) in FILES {
            let t = Texts::file(name);
            assert_eq!(
                t.note("doneWired", "tip", Mode::Offline, Link::Wired),
                t.note("done", "tip", Mode::Offline, Link::Wifi),
                "{name}"
            );
        }
    }

    #[test]
    fn the_security_labels_are_written_as_the_console_writes_them() {
        for (name, _) in FILES {
            let t = Texts::file(name);
            // The Japanese, Korean and Chinese consoles write no hyphen.
            let gap = if ["ja", "ko", "zh-Hans", "zh-Hant"].contains(&name) {
                " "
            } else {
                "-"
            };
            for (key, wpa) in [
                ("securityWpa", "WPA"),
                ("securityWpa2", "WPA2"),
                ("securityWpa3", "WPA3"),
            ] {
                assert_eq!(t.console(key), format!("{wpa}{gap}Personal"), "{name}");
            }
        }
    }

    #[test]
    fn a_mode_note_wins_over_the_general_one() {
        let fr = Texts::of(Language::Fr);
        assert!(fr.note("done", "tip", Mode::Offline, Link::Wifi).is_some());
        assert_eq!(fr.note("done", "tip", Mode::Auto, Link::Wifi), None);
        assert_eq!(
            fr.note("doneWired", "tip", Mode::Offline, Link::Wired),
            fr.note("done", "tip", Mode::Offline, Link::Wifi)
        );
        // Without a mode note the general one answers.
        assert!(fr.note("manual", "tip", Mode::Static, Link::Wifi).is_some());
    }

    #[test]
    fn a_wired_text_wins_over_the_plain_one_on_cable_only() {
        let t = Texts::from_json(
            r#"{"steps":{"s":{"text":"wifi","text_wired":"cable","tip":"t","tip_offline":"o","warning_wired":"w"}}}"#,
            "{}",
        );
        assert_eq!(t.note("s", "text", Mode::Auto, Link::Wifi), Some("wifi"));
        assert_eq!(t.note("s", "text", Mode::Auto, Link::Wired), Some("cable"));
        assert_eq!(t.note("s", "tip", Mode::Auto, Link::Wired), Some("t"));
        assert_eq!(t.note("s", "tip", Mode::Offline, Link::Wired), Some("o"));
        assert_eq!(t.note("s", "warning", Mode::Static, Link::Wifi), None);
        assert_eq!(t.note("s", "warning", Mode::Static, Link::Wired), Some("w"));
        // The shipped files tell the cable user where the form starts.
        for (name, _) in FILES {
            let shipped = Texts::file(name);
            let wired = shipped.note("ipv6", "text", Mode::Auto, Link::Wired);
            let wifi = shipped.note("ipv6", "text", Mode::Auto, Link::Wifi);
            assert!(wired.is_some() && wifi.is_some() && wired != wifi, "{name}");
            assert_eq!(wifi, shipped.get("steps.ipv6.text"));
        }
    }

    #[test]
    fn a_missing_french_key_reads_english() {
        let texts = Texts::from_json(r#"{"a":{"x":"un"}}"#, r#"{"a":{"x":"one","y":"two"}}"#);
        assert_eq!(texts.get("a.x"), Some("un"));
        assert_eq!(texts.get("a.y"), Some("two"));
        assert_eq!(texts.get("a.z"), None);
    }

    #[test]
    fn the_keyboard_has_four_rows() {
        assert_eq!(Texts::of(Language::Fr).keyboard_rows()[1], "azertyuiop+");
    }

    #[test]
    fn every_keyboard_has_four_rows_as_long_as_the_french_ones() {
        let french = Texts::file("fr").keyboard_rows();
        for (name, _) in FILES {
            let rows = Texts::file(name).language["console"]["keyboardRows"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}"));
            assert_eq!(rows.len(), 4, "{name}");
            for (row, french) in rows.iter().zip(french) {
                let row = row.as_str().unwrap();
                assert_eq!(row.chars().count(), french.chars().count(), "{name}: {row}");
            }
        }
    }
}
