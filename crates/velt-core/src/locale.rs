use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, sync::LazyLock};

type Catalog = BTreeMap<String, String>;

static ENGLISH: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../locales/en.json"
    )))
    .expect("valid English catalog")
});
static SPANISH: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../locales/es.json"
    )))
    .expect("valid Spanish catalog")
});

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Language {
    #[serde(rename = "es")]
    Spanish,
    #[default]
    #[serde(rename = "en", other)]
    English,
}

impl Language {
    pub fn text(self, key: &'static str) -> &'static str {
        let catalog = match self {
            Self::English => &*ENGLISH,
            Self::Spanish => &*SPANISH,
        };
        catalog
            .get(key)
            .or_else(|| ENGLISH.get(key))
            .map_or(key, String::as_str)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub key: &'static str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    args: BTreeMap<&'static str, String>,
}

impl Message {
    pub const fn new(key: &'static str) -> Self {
        Self {
            key,
            args: BTreeMap::new(),
        }
    }

    pub fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.args.insert(name, value.to_string());
        self
    }

    pub fn render(&self, language: Language) -> String {
        let template = language.text(self.key);
        let mut output = String::with_capacity(template.len());
        let mut remaining = template;
        while let Some((prefix, token)) = remaining.split_once('{') {
            let Some((name, tail)) = token.split_once('}') else {
                break;
            };
            output.push_str(prefix);
            if let Some(value) = self.args.get(name) {
                output.push_str(value);
            } else {
                output.push('{');
                output.push_str(name);
                output.push('}');
            }
            remaining = tail;
        }
        output.push_str(remaining);
        output
    }
}

impl fmt::Display for Message {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.args.is_empty() {
            formatter.write_str(Language::English.text(self.key))
        } else {
            formatter.write_str(&self.render(Language::English))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        let mut set = BTreeSet::new();
        let mut remaining = text;
        while let Some((_, tail)) = remaining.split_once('{') {
            let Some((name, rest)) = tail.split_once('}') else {
                break;
            };
            set.insert(name);
            remaining = rest;
        }
        set
    }

    #[test]
    fn catalogs_have_exact_key_and_placeholder_parity() {
        let en_keys: BTreeSet<_> = ENGLISH.keys().collect();
        let es_keys: BTreeSet<_> = SPANISH.keys().collect();
        assert_eq!(en_keys, es_keys, "EN and ES locale keys must match exactly");
        for key in en_keys {
            let en = &ENGLISH[key];
            let es = &SPANISH[key];
            assert!(!en.trim().is_empty(), "empty EN value for {key}");
            assert!(!es.trim().is_empty(), "empty ES value for {key}");
            assert_eq!(
                placeholders(en),
                placeholders(es),
                "placeholder mismatch for key {key}"
            );
        }
    }
}
