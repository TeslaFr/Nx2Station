//! The assistant's texts: one JSON file per language, English behind
//! the French one and behind every language that has no file here.

use super::steps::Mode;
use crate::i18n::Language;
use serde_json::Value;
use std::sync::OnceLock;

const FR: &str = include_str!("../../../lang/tuto/fr.json");
const EN: &str = include_str!("../../../lang/tuto/en.json");

/// A language's table and the English one it falls back on.
pub struct Texts {
    language: Value,
    english: Value,
}

impl Texts {
    /// French has its own file; every other language reads English.
    pub fn of(language: Language) -> &'static Texts {
        static FRENCH: OnceLock<Texts> = OnceLock::new();
        static ENGLISH: OnceLock<Texts> = OnceLock::new();
        match language {
            Language::Fr => FRENCH.get_or_init(|| Texts::from_json(FR, EN)),
            _ => ENGLISH.get_or_init(|| Texts::from_json(EN, EN)),
        }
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

    /// A step's note of one kind ("tip", "warning"): the one for the
    /// mode ("tip_offline") wins over the general one.
    pub fn note(&self, step: &str, kind: &str, mode: Mode) -> Option<&str> {
        self.get(&format!("steps.{step}.{kind}_{}", mode.key()))
            .or_else(|| self.get(&format!("steps.{step}.{kind}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tuto::steps::STEPS;
    use std::collections::BTreeSet;

    fn paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    // "_note" documents a file; it is not a text.
                    if !key.starts_with('_') {
                        let path = if prefix.is_empty() {
                            key.clone()
                        } else {
                            format!("{prefix}.{key}")
                        };
                        paths(child, &path, out);
                    }
                }
            }
            _ => {
                out.insert(prefix.to_string());
            }
        }
    }

    #[test]
    fn french_and_english_load_and_other_languages_read_english() {
        assert_eq!(
            Texts::of(Language::Fr).get("steps.dnsPrimary.title"),
            Some("Saisir le DNS primaire")
        );
        assert_eq!(
            Texts::of(Language::De).get("wizard.next"),
            Texts::of(Language::En).get("wizard.next")
        );
        assert_eq!(Texts::of(Language::Fr).get("steps.nope.title"), None);
        assert_eq!(Texts::of(Language::Fr).console("nope"), "nope");
    }

    #[test]
    fn french_has_every_english_key() {
        let flatten = |json: &str| {
            let mut out = BTreeSet::new();
            paths(&serde_json::from_str(json).unwrap(), "", &mut out);
            out
        };
        let missing: Vec<_> = flatten(EN).difference(&flatten(FR)).cloned().collect();
        assert!(missing.is_empty(), "missing in fr: {missing:?}");
    }

    #[test]
    fn every_step_has_a_title_and_a_text_in_both_files() {
        for step in STEPS {
            for lang in [Language::Fr, Language::En] {
                for part in ["title", "text"] {
                    assert!(
                        Texts::of(lang)
                            .get(&format!("steps.{}.{part}", step.id))
                            .is_some(),
                        "{lang:?} {} {part}",
                        step.id
                    );
                }
            }
        }
    }

    #[test]
    fn a_mode_note_wins_over_the_general_one() {
        assert!(
            Texts::of(Language::Fr)
                .note("done", "tip", Mode::Offline)
                .is_some()
        );
        assert_eq!(
            Texts::of(Language::Fr).note("done", "tip", Mode::Auto),
            None
        );
        // Without a mode note the general one answers.
        assert!(
            Texts::of(Language::Fr)
                .note("manual", "tip", Mode::Static)
                .is_some()
        );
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
}
