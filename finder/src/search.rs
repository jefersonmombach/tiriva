//! Finding programs by what was typed.

use crate::entries::Entry;
use std::collections::HashMap;

/// Lower case and without accents, so "calculo" finds "Cálculo".
pub fn fold(s: &str) -> String {
    let plain = |c| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        c => c,
    };
    s.to_lowercase().chars().map(plain).collect()
}

/// How well a program answers a word: the lower, the better.
fn score(e: &Entry, word: &str) -> Option<u32> {
    let (name, words, note) = (fold(&e.name), fold(&e.words), fold(&e.note));
    let starts = |text: &str| {
        let mut parts = text.split(|c: char| !c.is_alphanumeric());
        parts.any(|p| p.starts_with(word))
    };
    if name.starts_with(word) {
        Some(0)
    } else if starts(&name) {
        Some(1)
    } else if starts(&words) {
        Some(3)
    } else if name.contains(word) {
        Some(4)
    } else if starts(&note) {
        Some(6)
    } else {
        None
    }
}

/// Positions of the programs that match every word, best first. Among equals,
/// the most used come first.
pub fn find(entries: &[Entry], typed: &str, used: &HashMap<String, u32>) -> Vec<usize> {
    let typed = fold(typed);
    let words: Vec<&str> = typed.split_whitespace().collect();
    let mut out: Vec<(u32, u32, usize)> = vec![];
    for (i, e) in entries.iter().enumerate() {
        let scores: Option<Vec<u32>> = words.iter().map(|w| score(e, w)).collect();
        if let Some(s) = scores {
            let times = used.get(&e.id).copied().unwrap_or(0);
            out.push((s.iter().sum(), u32::MAX - times, i));
        }
    }
    out.sort();
    out.into_iter().map(|(.., i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entries::Run;
    use tiriva_kit::Color;

    fn entry(name: &str, note: &str, words: &str) -> Entry {
        Entry {
            id: name.into(),
            name: name.into(),
            note: note.into(),
            words: words.into(),
            icon: String::new(),
            color: Color::Index(0),
            groups: vec![],
            browser: false,
            run: Run::App(vec![]),
        }
    }

    #[test]
    fn best_first() {
        let all = [
            entry("Cálculo", "Planilhas", "spreadsheet"),
            entry("Calendário", "Agenda", ""),
            entry("Firefox", "Navegue na web", "internet browser"),
            entry("Open Calc", "", ""),
        ];
        let none = HashMap::new();
        let names = |typed: &str, used: &HashMap<String, u32>| -> Vec<&str> {
            find(&all, typed, used)
                .into_iter()
                .map(|i| all[i].name.as_str())
                .collect()
        };
        assert_eq!(names("calc", &none), ["Cálculo", "Open Calc"]);
        assert_eq!(names("CÁL", &none), ["Cálculo", "Calendário", "Open Calc"]);
        assert_eq!(
            names("cal", &HashMap::from([("Calendário".into(), 3)]))[0],
            "Calendário"
        );
        assert_eq!(names("browser", &none), ["Firefox"]);
        assert_eq!(names("fire web", &none), ["Firefox"]);
        assert_eq!(names("fire calc", &none), [""; 0]);
        assert_eq!(names(" ", &none).len(), 4);
    }
}
