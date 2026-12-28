//! The text being edited: cursor, selection, undo and searching.

use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    /// In bytes, always between two characters.
    pub at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Typing,
    Erasing,
    Other,
}

#[derive(Debug)]
struct Edit {
    at: Pos,
    removed: String,
    added: String,
    kind: Kind,
}

#[derive(Debug, Default)]
pub struct Text {
    /// Never empty after [`Text::new`]. Without the line ends.
    pub lines: Vec<String>,
    pub cursor: Pos,
    /// Where the selection starts, if there is one. It ends at the cursor.
    pub anchor: Option<Pos>,
    /// The column that going up and down tries to keep.
    pub column: Option<usize>,
    done: Vec<Edit>,
    undone: Vec<Edit>,
    /// How many edits were done when the file was saved. `None` if undoing
    /// cannot get back there.
    saved: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

/// A mark that goes over the character before it, such as a loose accent.
fn is_mark(c: char) -> bool {
    !c.is_control() && c.width() == Some(0)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_mark(c)
}

/// Where a piece of text put at `at` ends.
fn end_of(at: Pos, s: &str) -> Pos {
    match s.rfind('\n') {
        None => Pos {
            at: at.at + s.len(),
            ..at
        },
        Some(i) => Pos {
            line: at.line + s.matches('\n').count(),
            at: s.len() - i - 1,
        },
    }
}

/// Whether `text` starts with `wanted`, which is in lower case. Gives the
/// length of what matched, which may differ from that of `wanted`.
fn matches(text: &str, wanted: &[char]) -> Option<usize> {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        for l in c.to_lowercase() {
            if wanted.get(n) != Some(&l) {
                return None;
            }
            n += 1;
        }
        if n == wanted.len() {
            return Some(i + c.len_utf8());
        }
    }
    None
}

impl Text {
    pub fn new(s: &str) -> Self {
        Text {
            lines: s.split('\n').map(String::from).collect(),
            saved: Some(0),
            ..Text::default()
        }
    }

    pub fn contents(&self) -> String {
        self.lines.join("\n")
    }

    pub fn changed(&self) -> bool {
        self.saved != Some(self.done.len())
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.done.len());
    }

    pub fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos {
            line,
            at: self.lines[line].len(),
        }
    }

    /// The selection, from the first to the last character.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor.filter(|a| *a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn slice(&self, from: Pos, to: Pos) -> String {
        if from.line == to.line {
            return self.lines[from.line][from.at..to.at].into();
        }
        let mut out = self.lines[from.line][from.at..].to_string();
        for line in &self.lines[from.line + 1..to.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[to.line][..to.at]);
        out
    }

    pub fn selected(&self) -> Option<String> {
        self.selection().map(|(from, to)| self.slice(from, to))
    }

    fn splice(&mut self, from: Pos, to: Pos, added: &str) {
        let (head, tail) = (&self.lines[from.line][..from.at], &self.lines[to.line][to.at..]);
        let new: Vec<String> = format!("{head}{added}{tail}").split('\n').map(String::from).collect();
        self.lines.splice(from.line..=to.line, new);
    }

    fn replace(&mut self, from: Pos, to: Pos, added: &str, kind: Kind) {
        let removed = self.slice(from, to);
        if removed.is_empty() && added.is_empty() {
            return;
        }
        self.splice(from, to, added);
        (self.cursor, self.anchor, self.column) = (end_of(from, added), None, None);
        self.undone.clear();
        if self.saved.is_some_and(|n| n > self.done.len()) {
            self.saved = None;
        }
        // What is typed or erased in a row is undone together, word by word.
        let fresh = self.saved == Some(self.done.len());
        if let Some(last) = self.done.last_mut().filter(|l| l.kind == kind && !fresh) {
            match kind {
                Kind::Typing if removed.is_empty() && end_of(last.at, &last.added) == from => {
                    let blank = |c: Option<char>| c.is_some_and(char::is_whitespace);
                    let new_word = blank(last.added.chars().last()) && !blank(added.chars().next());
                    if !new_word && added != "\n" {
                        last.added.push_str(added);
                        return;
                    }
                }
                Kind::Erasing if to == last.at => {
                    last.removed.insert_str(0, &removed);
                    last.at = from;
                    return;
                }
                Kind::Erasing if from == last.at => {
                    last.removed.push_str(&removed);
                    return;
                }
                _ => {}
            }
        }
        self.done.push(Edit {
            at: from,
            removed,
            added: added.into(),
            kind,
        });
    }

    /// Puts text at the cursor, in place of the selection.
    pub fn insert(&mut self, added: &str) {
        let (from, to) = self.selection().unwrap_or((self.cursor, self.cursor));
        let kind = if added.chars().nth(1).is_none() {
            Kind::Typing
        } else {
            Kind::Other
        };
        self.replace(from, to, added, kind);
    }

    /// Erases the selection or, without one, up to where the move would go.
    pub fn erase(&mut self, to: Move) {
        match self.selection() {
            Some((from, to)) => self.replace(from, to, "", Kind::Other),
            None => {
                let to = self.target(self.cursor, to);
                self.replace(self.cursor.min(to), self.cursor.max(to), "", Kind::Erasing);
            }
        }
    }

    pub fn undo(&mut self) {
        if let Some(e) = self.done.pop() {
            self.splice(e.at, end_of(e.at, &e.added), &e.removed);
            (self.cursor, self.anchor, self.column) = (end_of(e.at, &e.removed), None, None);
            self.undone.push(e);
        }
    }

    pub fn redo(&mut self) {
        if let Some(e) = self.undone.pop() {
            self.splice(e.at, end_of(e.at, &e.removed), &e.added);
            (self.cursor, self.anchor, self.column) = (end_of(e.at, &e.added), None, None);
            self.done.push(e);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Takes the cursor somewhere, extending the selection or leaving it.
    pub fn go(&mut self, to: Pos, extend: bool) {
        self.anchor = if extend {
            self.anchor.or(Some(self.cursor))
        } else {
            None
        };
        (self.cursor, self.column) = (to, None);
    }

    pub fn go_by(&mut self, by: Move, extend: bool) {
        // Without extending, the arrows leave the selection by its ends.
        let to = match (self.selection().filter(|_| !extend), by) {
            (Some((from, _)), Move::Left) => from,
            (Some((_, to)), Move::Right) => to,
            _ => self.target(self.cursor, by),
        };
        self.go(to, extend);
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.cursor) = (Some(Pos::default()), self.end());
    }

    /// Selects the word, or the blanks or signs, at this place.
    pub fn select_word(&mut self, p: Pos) {
        let line = &self.lines[p.line];
        let (before, after) = line.split_at(p.at);
        let Some(c) = after.chars().next().or(before.chars().last()) else {
            return self.go(p, false);
        };
        let same = |o: char| (is_word(o), o.is_whitespace()) == (is_word(c), c.is_whitespace());
        let from = before.trim_end_matches(same).len();
        let to = line.len() - after.trim_start_matches(same).len();
        (self.anchor, self.cursor) = (Some(Pos { at: from, ..p }), Pos { at: to, ..p });
        self.column = None;
    }

    fn target(&self, p: Pos, by: Move) -> Pos {
        let (before, after) = self.lines[p.line].split_at(p.at);
        match by {
            Move::Start => Pos::default(),
            Move::End => self.end(),
            Move::Left | Move::WordLeft if p.at == 0 => match p.line.checked_sub(1) {
                Some(line) => Pos {
                    line,
                    at: self.lines[line].len(),
                },
                None => p,
            },
            Move::Right | Move::WordRight if after.is_empty() => {
                if p.line + 1 < self.lines.len() {
                    Pos {
                        line: p.line + 1,
                        at: 0,
                    }
                } else {
                    p
                }
            }
            Move::Left => {
                let i = before.char_indices().rev().find(|(_, c)| !is_mark(*c));
                Pos {
                    at: i.map_or(0, |(i, _)| i),
                    ..p
                }
            }
            Move::Right => {
                let i = after.char_indices().skip(1).find(|(_, c)| !is_mark(*c));
                Pos {
                    at: p.at + i.map_or(after.len(), |(i, _)| i),
                    ..p
                }
            }
            Move::WordLeft => Pos {
                at: before.trim_end_matches(|c| !is_word(c)).trim_end_matches(is_word).len(),
                ..p
            },
            Move::WordRight => Pos {
                at: p.at + after.len()
                    - after
                        .trim_start_matches(is_word)
                        .trim_start_matches(|c| !is_word(c))
                        .len(),
                ..p
            },
        }
    }

    /// Selects the next place where the text shows up, whatever the case, going
    /// around the end. `from` is where to start. `false` if there is none.
    pub fn find(&mut self, wanted: &str, from: Pos, back: bool) -> bool {
        let wanted: Vec<char> = wanted.chars().flat_map(char::to_lowercase).collect();
        if wanted.is_empty() {
            return false;
        }
        let n = self.lines.len();
        // The first line comes again at the end, for its other half.
        for k in 0..=n {
            let line = (if back { from.line + n - k % n } else { from.line + k }) % n;
            let s = &self.lines[line];
            let half = |i: &usize| match k {
                0 => (*i >= from.at) != back,
                k if k == n => (*i >= from.at) == back,
                _ => true,
            };
            let mut places = s.char_indices().map(|(i, _)| i).filter(half);
            let hit = |i: usize| matches(&s[i..], &wanted).map(|len| (i, len));
            let found = if back {
                places.rev().find_map(hit)
            } else {
                places.find_map(hit)
            };
            if let Some((i, len)) = found {
                self.anchor = Some(Pos { line, at: i });
                self.cursor = Pos { line, at: i + len };
                self.column = None;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: usize, at: usize) -> Pos {
        Pos { line, at }
    }

    fn type_in(t: &mut Text, s: &str) {
        s.chars().for_each(|c| t.insert(&c.to_string()));
    }

    #[test]
    fn typing_erasing_and_undoing() {
        let mut t = Text::new("");
        type_in(&mut t, "olá mundo\nfim");
        assert_eq!(t.lines, ["olá mundo", "fim"]);
        for want in ["olá mundo\n", "olá mundo", "olá ", ""] {
            t.undo();
            assert_eq!(t.contents(), want);
        }
        assert!(!t.can_undo() && !t.changed());
        (0..9).for_each(|_| t.redo());
        assert_eq!((t.contents().as_str(), t.cursor), ("olá mundo\nfim", at(1, 3)));
        (0..4).for_each(|_| t.erase(Move::Left));
        assert_eq!(t.contents(), "olá mundo");
        t.undo();
        assert_eq!(t.contents(), "olá mundo\nfim");
        t.go(at(0, 0), false);
        (0..2).for_each(|_| t.erase(Move::Right));
        assert_eq!(t.contents(), "á mundo\nfim");
        t.undo();
        assert_eq!(t.contents(), "olá mundo\nfim");
    }

    #[test]
    fn a_selection_is_replaced() {
        let mut t = Text::new("um\ndois\ntrês");
        t.go(at(0, 1), false);
        t.go(at(2, 2), true);
        assert_eq!(t.selected().as_deref(), Some("m\ndois\ntr"));
        t.insert("X\nY");
        assert_eq!((t.contents().as_str(), t.cursor), ("uX\nYês", at(1, 1)));
        t.undo();
        assert_eq!(t.contents(), "um\ndois\ntrês");
        t.select_all();
        t.erase(Move::Left);
        assert_eq!(t.contents(), "");
    }

    #[test]
    fn knows_when_it_is_the_same_as_the_file() {
        let mut t = Text::new("a");
        t.insert("b");
        t.mark_saved();
        t.insert("c");
        assert!(t.changed());
        t.undo();
        assert!(!t.changed());
        t.undo();
        assert!(t.changed());
        // The saved text can no longer be reached.
        t.insert("d");
        assert!(t.changed());
        t.undo();
        assert!(t.changed());
    }

    #[test]
    fn moving() {
        let mut t = Text::new("ação e\u{301}, fim\nx");
        let mut by = |m| {
            t.go_by(m, false);
            (t.cursor.line, t.cursor.at)
        };
        assert_eq!(by(Move::WordRight), (0, 7));
        assert_eq!(by(Move::Right), (0, 10)); // the accent goes along
        assert_eq!(by(Move::Left), (0, 7));
        assert_eq!(by(Move::WordRight), (0, 12));
        assert_eq!(by(Move::WordRight), (0, 15));
        assert_eq!(by(Move::WordRight), (1, 0));
        assert_eq!(by(Move::Left), (0, 15));
        assert_eq!(by(Move::WordLeft), (0, 12));
        assert_eq!(by(Move::End), (1, 1));
        assert_eq!(by(Move::Right), (1, 1));
        assert_eq!(by(Move::Start), (0, 0));
        assert_eq!(by(Move::WordLeft), (0, 0));
        t.select_word(at(0, 3));
        assert_eq!(t.selected().as_deref(), Some("ação"));
        t.go_by(Move::Right, false);
        assert_eq!((t.cursor, t.selection()), (at(0, 6), None));
    }

    #[test]
    fn finding_goes_around() {
        let mut t = Text::new("Ação ação\nnada\nAÇÃO");
        let mut places = vec![];
        for _ in 0..4 {
            assert!(t.find("ação", t.cursor, false));
            places.push(t.selection().unwrap().0);
        }
        assert_eq!(places, [at(0, 0), at(0, 7), at(2, 0), at(0, 0)]);
        let start = t.selection().unwrap().0;
        assert!(t.find("ação", start, true));
        assert_eq!(t.selection().unwrap().0, at(2, 0));
        assert!(!t.find("sumiu", t.cursor, false));
        assert!(!t.find("", t.cursor, false));
    }
}
