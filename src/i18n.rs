//! Translations: `t("key")`, `t_args("key", &[("name", value)])`.
//!
//! Every `locales/*.json` is embedded at build time (see build.rs). English is the source
//! and the fallback: a key missing from a translation shows the English text.

use std::collections::HashMap;
use std::sync::RwLock;

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

struct Strings {
    code: String,
    current: HashMap<String, String>,
    english: HashMap<String, String>,
}

static STRINGS: RwLock<Option<Strings>> = RwLock::new(None);

/// Turns nested JSON into dotted keys: {"a": {"b": "x"}} -> "a.b" = "x".
fn flatten(value: &serde_json::Value, prefix: &str, out: &mut HashMap<String, String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(v, &key, out);
            }
        }
        serde_json::Value::String(s) => {
            out.insert(prefix.to_owned(), s.clone());
        }
        other => {
            out.insert(prefix.to_owned(), other.to_string());
        }
    }
}

fn load(code: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some((_, text)) = LOCALES.iter().find(|(c, _)| *c == code) {
        match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) => flatten(&value, "", &mut map),
            Err(e) => log::error!("locale {code} is not valid JSON: {e}"),
        }
    }
    map
}

/// Language codes that have a file, with their own names ("Magyar"), sorted by code.
pub fn available() -> &'static [(&'static str, String)] {
    static LANGUAGES: std::sync::LazyLock<Vec<(&'static str, String)>> =
        std::sync::LazyLock::new(|| {
            LOCALES
                .iter()
                .map(|(code, _)| {
                    (
                        *code,
                        load(code)
                            .remove("language.name")
                            .unwrap_or_else(|| code.to_string()),
                    )
                })
                .collect()
        });
    &LANGUAGES
}

/// Picks the language: the setting if it is not "system", else the OS language, else English.
pub fn set_language(setting: &str) {
    let wanted = if setting == "system" {
        crate::platform::system_language()
    } else {
        setting.to_owned()
    };
    let base = wanted
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_lowercase();
    let code = if LOCALES.iter().any(|(c, _)| *c == base) {
        base
    } else {
        "en".to_owned()
    };
    let mut guard = STRINGS.write().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_some_and(|s| s.code == code) {
        return;
    }
    log::info!("language: {code} (setting {setting}, system {wanted})");
    let english = load("en");
    let current = if code == "en" {
        english.clone()
    } else {
        load(&code)
    };
    *guard = Some(Strings {
        code,
        current,
        english,
    });
}

/// The translated text for `key` (English if missing, the key itself if missing there too).
pub fn t(key: &str) -> String {
    #[cfg(test)]
    if let Some(text) = test_language::lookup(key) {
        return text;
    }
    let guard = STRINGS.read().unwrap_or_else(|e| e.into_inner());
    let Some(s) = guard.as_ref() else {
        return key.to_owned();
    };
    s.current
        .get(key)
        .or_else(|| s.english.get(key))
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

/// Tests that need the texts of one language: the language is set for the calling thread
/// only, so tests running in parallel do not disturb each other.
#[cfg(test)]
pub(crate) mod test_language {
    use std::cell::RefCell;
    use std::collections::HashMap;

    thread_local! {
        static TEXTS: RefCell<Option<HashMap<String, String>>> = const { RefCell::new(None) };
    }

    pub(crate) fn set(code: &str) {
        TEXTS.with_borrow_mut(|t| *t = Some(super::load(code)));
    }

    pub(super) fn lookup(key: &str) -> Option<String> {
        TEXTS.with_borrow(|t| t.as_ref()?.get(key).cloned())
    }
}

/// Like `t`, with `{name}` placeholders replaced.
pub fn t_args(key: &str, args: &[(&str, &str)]) -> String {
    let mut text = t(key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// A number with one decimal, using the language's decimal separator ("5.7" / "5,7").
pub fn decimal(value: f64) -> String {
    format!("{value:.1}").replace('.', &t("format.decimal_separator"))
}

/// File size for display: "850 KB", "5.7 MB".
pub fn file_size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        t_args("unit.kb", &[("value", &(bytes.div_ceil(1000)).to_string())])
    } else {
        t_args("unit.mb", &[("value", &decimal(bytes as f64 / 1e6))])
    }
}

/// Like `t_args`, with `{count}` filled in and the plural form chosen by the language file:
/// `key_one` for exactly 1, else `key_other`.
pub fn t_count(key: &str, count: usize, args: &[(&str, &str)]) -> String {
    let form = if count == 1 { "one" } else { "other" };
    let mut all = vec![("count", count.to_string())];
    all.extend(args.iter().map(|(k, v)| (*k, (*v).to_owned())));
    let refs: Vec<(&str, &str)> = all.iter().map(|(k, v)| (*k, v.as_str())).collect();
    t_args(&format!("{key}_{form}"), &refs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_fallback_and_placeholders() {
        set_language("hu");
        assert_eq!(t("settings.title"), load("hu")["settings.title"]);
        assert_ne!(t("settings.title"), "Settings");
        assert_eq!(t("no.such.key"), "no.such.key");
        assert_eq!(
            t_args("viewer.position", &[("index", "3"), ("count", "10")]),
            "3 / 10"
        );
        assert_eq!(decimal(5.66), "5,7");
        assert_eq!(file_size(5_700_000), "5,7 MB");
        set_language("xx");
        assert_eq!(t("settings.title"), "Settings");
        assert!(
            available()
                .iter()
                .any(|(c, n)| *c == "de" && n == "Deutsch")
        );
    }
}
