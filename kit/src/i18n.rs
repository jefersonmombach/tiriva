//! Translations for Tiriva apps.
//!
//! Texts are written in English in the code and looked up by that same English
//! text, so a missing translation still shows something readable:
//!
//! ```no_run
//! use tiriva_kit::i18n::{self, tr, trf};
//!
//! // Usually `include_str!("../locales/pt.json")`.
//! i18n::init("my-app", &[("pt", r#"{"Hello": "Olá", "Items: {n}": "Itens: {n}"}"#)]);
//! let title = tr("Hello");
//! let status = trf("Items: {n}", &[("n", &3)]);
//! ```
//!
//! Anyone can add or fix a language without recompiling, with a file in
//! `~/.local/share/tiriva/locales/<app>/<language>.json`.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Values for the `{name}` placeholders of a text.
pub type Args<'a> = &'a [(&'a str, &'a dyn Display)];

type Catalog = HashMap<String, String>;

pub(crate) const KIT_LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];

static CURRENT: OnceLock<(String, Catalog)> = OnceLock::new();

/// The user's language: `TIRIVA_LANG` (set by the desktop), then the system's.
pub fn detect() -> String {
    ["TIRIVA_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .map_or("en".into(), |v| normalize(&v))
}

/// `pt_BR.UTF-8` becomes `pt-BR`. `C` and `POSIX` mean English.
fn normalize(raw: &str) -> String {
    let tag = raw.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    // The tag is used in a file name, so it must not hold anything else.
    let valid = !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !valid || tag == "C" || tag == "POSIX" {
        return "en".into();
    }
    match tag.split_once('-') {
        Some((lang, region)) => format!("{}-{region}", lang.to_lowercase()),
        None => tag.to_lowercase(),
    }
}

/// From the most general to the most specific: `pt`, `pt-BR`.
fn fallbacks(language: &str) -> Vec<&str> {
    let ends = language.match_indices('-').map(|(i, _)| i).chain([language.len()]);
    ends.map(|i| &language[..i]).collect()
}

/// The best entry for a language in a table such as `{"pt": ..., "es": ...}`.
pub fn pick<'a, T>(language: &str, table: &'a HashMap<String, T>) -> Option<&'a T> {
    fallbacks(language).into_iter().rev().find_map(|l| table.get(l))
}

fn user_file(app: &str, language: &str) -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".local/share"),
    };
    Some(base.join("tiriva/locales").join(app).join(format!("{language}.json")))
}

/// Loads the translations in the user's language. Call it first in `main`.
/// `builtin` pairs a language with the contents of its JSON file.
pub fn init(app: &str, builtin: &[(&str, &str)]) {
    init_as(&detect(), app, builtin);
}

/// Like [`init`], with a chosen language.
pub fn init_as(language: &str, app: &str, builtin: &[(&str, &str)]) {
    let language = normalize(language);
    let mut catalog = Catalog::new();
    let mut add = |raw: &str, origin: &str| match serde_json::from_str::<Catalog>(raw) {
        Ok(c) => catalog.extend(c.into_iter().filter(|(_, v)| !v.is_empty())),
        Err(e) => eprintln!("{origin}: {e}"),
    };
    for l in fallbacks(&language) {
        for (_, raw) in KIT_LOCALES.iter().chain(builtin).filter(|(tag, _)| *tag == l) {
            add(raw, l);
        }
        if let Some(path) = user_file(app, l) {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                add(&raw, &path.display().to_string());
            }
        }
    }
    let _ = CURRENT.set((language, catalog));
}

/// The language in use, such as `pt-BR`. English before [`init`].
pub fn language() -> &'static str {
    CURRENT.get().map_or("en", |(l, _)| l)
}

/// Translates a text, or returns it unchanged.
pub fn tr(text: &str) -> &str {
    CURRENT
        .get()
        .and_then(|(_, c)| c.get(text))
        .map_or(text, String::as_str)
}

/// Translates a text and fills in its `{name}` placeholders.
pub fn trf(text: &str, args: Args) -> String {
    fill(tr(text), args)
}

/// Goes through the text only once, so a value holding "{x}" is left alone.
fn fill(template: &str, args: Args) -> String {
    let (mut out, mut rest) = (String::new(), template);
    while let Some(start) = rest.find('{') {
        let end = rest[start..].find('}').map(|n| start + n);
        let value = end.and_then(|end| args.iter().find(|(name, _)| *name == &rest[start + 1..end]));
        out.push_str(&rest[..start]);
        match (value, end) {
            (Some((_, v)), Some(end)) => {
                out.push_str(&v.to_string());
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('{');
                rest = &rest[start + 1..];
            }
        }
    }
    out + rest
}

/// Checks catalogs against the `tr("...")` and `trf("...")` calls in the source
/// code. Returns missing texts, leftover texts and mismatched placeholders.
/// Meant for a test: see the ones in the Tiriva apps.
pub fn audit(sources: &[&str], catalogs: &[(&str, &str)]) -> Vec<String> {
    let used: BTreeSet<String> = sources.iter().flat_map(|s| texts_in(s)).collect();
    let holes = |s: &str| -> BTreeSet<String> {
        s.split('{')
            .skip(1)
            .filter_map(|p| p.split_once('}'))
            .map(|(n, _)| n.to_string())
            .collect()
    };
    let mut problems = vec![];
    for (language, raw) in catalogs {
        let catalog: Catalog = match serde_json::from_str(raw) {
            Ok(c) => c,
            Err(e) => {
                problems.push(format!("{language}: {e}"));
                continue;
            }
        };
        for text in &used {
            match catalog.get(text) {
                None => problems.push(format!("{language}: missing {text:?}")),
                Some(t) if holes(t) != holes(text) => problems.push(format!("{language}: placeholders in {text:?}")),
                _ => {}
            }
        }
        for text in catalog.keys().filter(|t| !used.contains(*t)) {
            problems.push(format!("{language}: unused {text:?}"));
        }
    }
    problems.sort();
    problems
}

fn texts_in(source: &str) -> Vec<String> {
    let mut out = vec![];
    for call in ["tr(", "trf("] {
        for (i, _) in source.match_indices(call) {
            let part_of_a_name = source[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            let Some(literal) = source[i + call.len()..].trim_start().strip_prefix('"') else {
                continue;
            };
            if part_of_a_name {
                continue;
            }
            let (mut text, mut chars) = (String::new(), literal.chars());
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(c) => text.push(c),
                        None => break,
                    },
                    c => text.push(c),
                }
            }
            out.push(text);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags() {
        for (raw, want) in [
            ("pt_BR.UTF-8", "pt-BR"),
            ("es", "es"),
            ("C.UTF-8", "en"),
            ("POSIX", "en"),
            ("sr_RS@latin", "sr-RS"),
            ("../../etc", "en"),
        ] {
            assert_eq!(normalize(raw), want, "{raw}");
        }
        assert_eq!(fallbacks("zh-Hant-TW"), ["zh", "zh-Hant", "zh-Hant-TW"]);
        let table = HashMap::from([("pt".to_string(), 1), ("pt-PT".to_string(), 2)]);
        assert_eq!(
            (pick("pt-BR", &table), pick("pt-PT", &table), pick("fr", &table)),
            (Some(&1), Some(&2), None)
        );
    }

    #[test]
    fn placeholders_are_filled_once() {
        let args: Args = &[("a", &"{b}"), ("b", &2)];
        assert_eq!(fill("{a} {b} {c} {", args), "{b} 2 {c} {");
    }

    #[test]
    fn audit_finds_every_kind_of_problem() {
        let code = r#"tr("One"); trf( "Two {n}", x); attr("No"); tr("A \"b\"")"#;
        let good = r#"{"One":"Um","Two {n}":"{n} dois","A \"b\"":"x"}"#;
        assert!(audit(&[code], &[("pt", good)]).is_empty());
        let bad = r#"{"Two {n}":"dois","Old":"x","A \"b\"":"x"}"#;
        assert_eq!(audit(&[code], &[("pt", bad)]).len(), 3);
    }

    #[test]
    fn kit_translations_are_complete() {
        assert_eq!(
            audit(&[include_str!("errors.rs"), include_str!("manifest.rs")], KIT_LOCALES),
            Vec::<String>::new()
        );
    }
}
