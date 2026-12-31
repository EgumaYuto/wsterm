//! Text in the user's language, from `locales/*.toml`.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ja,
}

type Texts = HashMap<String, String>;

impl Language {
    pub const ALL: [Self; 2] = [Self::En, Self::Ja];

    /// Value in the configuration file.
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
        }
    }

    /// Name in the language itself.
    pub fn name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ja => "日本語",
        }
    }

    fn texts(self) -> &'static Texts {
        static EN: LazyLock<Texts> = LazyLock::new(|| load(include_str!("../locales/en.toml")));
        static JA: LazyLock<Texts> = LazyLock::new(|| load(include_str!("../locales/ja.toml")));
        match self {
            Self::En => &EN,
            Self::Ja => &JA,
        }
    }
}

/// Flattens `[section] key` to "section.key".
fn load(file: &str) -> Texts {
    let sections: HashMap<String, Texts> = toml::from_str(file).expect("valid locale file");
    let flatten = |(section, texts): (String, Texts)| {
        texts.into_iter().map(move |(key, text)| (format!("{section}.{key}"), text))
    };
    sections.into_iter().flat_map(flatten).collect()
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::En as u8);

pub fn set(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

/// Use through `t!`. A test checks that every key in the source exists.
pub fn text(key: &'static str) -> &'static str {
    let current = CURRENT.load(Ordering::Relaxed);
    let language = Language::ALL.into_iter().find(|&l| l as u8 == current).unwrap_or_default();
    language.texts().get(key).map_or(key, String::as_str)
}

/// `t!("section.key")` is a `&'static str`. `t!("section.key", name = value)` fills in `{name}` and is a `String`.
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::text($key)
    };
    ($key:literal, $($name:ident = $value:expr),+) => {
        $crate::i18n::text($key)$(.replace(concat!("{", stringify!($name), "}"), &$value.to_string()))+
    };
}
pub(crate) use t;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split('{').skip(1).filter_map(|s| s.split_once('}')).map(|(name, _)| name).collect()
    }

    #[test]
    fn languages_have_the_same_texts() {
        let en = Language::En.texts();
        for language in Language::ALL {
            let texts = language.texts();
            assert_eq!(texts.keys().collect::<BTreeSet<_>>(), en.keys().collect::<BTreeSet<_>>(), "{language:?}");
            for (key, text) in texts {
                assert_eq!(placeholders(text), placeholders(&en[key]), "{language:?} {key}");
            }
        }
    }

    /// Finds missing and unused keys, and arguments that do not match the placeholders.
    #[test]
    fn source_matches_the_texts() {
        let en = Language::En.texts();
        let mut used = BTreeSet::new();
        let mut paths = vec![PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(path) = paths.pop() {
            if path.is_dir() {
                paths.extend(std::fs::read_dir(path).unwrap().map(|entry| entry.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("i18n.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for (at, start) in source.match_indices("t!(") {
                // Skip format! and other macros whose name ends in "t".
                if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let call = source[at + start.len()..].trim_start();
                let (key, rest) = call.strip_prefix('"').and_then(|c| c.split_once('"')).unwrap();
                let text = en.get(key).unwrap_or_else(|| panic!("{}: no text for {key}", path.display()));
                for name in placeholders(text) {
                    assert!(rest.split(';').next().unwrap().contains(&format!("{name} = ")), "{key} needs {name}");
                }
                used.insert(key.to_owned());
            }
        }
        assert_eq!(used, en.keys().cloned().collect());
    }
}
