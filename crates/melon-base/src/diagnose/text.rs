//! The diagnoses' texts, English and German, embedded.

use super::{Diagnosis, Step};
use crate::i18n::languages::Language;
use std::collections::HashMap;
use std::sync::OnceLock;

/// A diagnosis in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub title: String,
    /// What happened, in a sentence or two.
    pub what: String,
    pub steps: Vec<String>,
    /// Where the details are.
    pub logs: Vec<String>,
    /// The heading over the steps ("What to try:").
    pub steps_heading: String,
    /// The heading over the logs ("Where to look:").
    pub logs_heading: String,
}

impl Text {
    /// Title, explanation, then "- " steps and logs under their headings, one entry a line.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.title.clone(), self.what.clone()];
        if !self.steps.is_empty() {
            lines.push(self.steps_heading.clone());
            lines.extend(self.steps.iter().map(|s| format!("- {s}")));
        }
        if !self.logs.is_empty() {
            lines.push(self.logs_heading.clone());
            lines.extend(self.logs.iter().map(|s| format!("- {s}")));
        }
        lines
    }
}

type Texts = HashMap<String, String>;

fn texts(language: Language) -> &'static Texts {
    static EN: OnceLock<Texts> = OnceLock::new();
    static DE: OnceLock<Texts> = OnceLock::new();
    let parse = |json: &str| serde_json::from_str(json).unwrap_or_default();
    match language {
        Language::DeDe => DE.get_or_init(|| parse(include_str!("de_de.json"))),
        _ => EN.get_or_init(|| parse(include_str!("en_us.json"))),
    }
}

/// `key` in `language`, else English, else the key; each `%s` filled from `args`.
fn get(language: Language, key: &str, args: &[String]) -> String {
    let template = texts(language)
        .get(key)
        .or_else(|| texts(Language::EnUs).get(key))
        .map_or(key, String::as_str);
    let mut out = String::new();
    let mut args = args.iter();
    let mut rest = template;
    while let Some(at) = rest.find("%s") {
        out.push_str(&rest[..at]);
        out.push_str(args.next().map_or("?", String::as_str));
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

pub(super) fn render(diagnosis: &Diagnosis, language: Language) -> Text {
    let id = diagnosis.problem.id();
    let step = |step: &Step| get(language, step.key, &step.args);
    Text {
        title: get(language, &format!("{id}.title"), &[]),
        what: get(language, &format!("{id}.what"), &diagnosis.args),
        steps: diagnosis.steps.iter().map(step).collect(),
        logs: diagnosis.logs.iter().map(step).collect(),
        steps_heading: get(language, "ui.steps", &[]),
        logs_heading: get(language, "ui.logs", &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_have_the_same_keys() {
        let (en, de) = (texts(Language::EnUs), texts(Language::DeDe));
        assert!(en.len() > 50, "en_us.json parses");
        let mut missing: Vec<_> = en.keys().filter(|k| !de.contains_key(*k)).collect();
        missing.extend(de.keys().filter(|k| !en.contains_key(*k)));
        assert!(missing.is_empty(), "keys in one language only: {missing:?}");
        for (key, text) in en {
            assert_eq!(
                text.matches("%s").count(),
                de[key].matches("%s").count(),
                "{key}: the same arguments"
            );
        }
    }
}
