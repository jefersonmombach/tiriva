//! What part of the text is in the window. Long lines are wrapped, so a line of
//! the text may take several rows.

use crate::text::{Pos, Text};
use unicode_width::UnicodeWidthChar;

const TAB: usize = 4;

#[derive(Debug, Default)]
pub struct Page {
    /// The first row in the window: a line, and one of its rows.
    top: (usize, usize),
    /// Columns for the text, without the scrollbar.
    pub width: usize,
    pub height: usize,
}

/// A piece of a line that takes one row of the window, in bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub line: usize,
    pub from: usize,
    pub to: usize,
    /// The line goes on in the next row.
    pub wrapped: bool,
}

/// Columns a character takes, depending on where it is.
pub fn cell(c: char, column: usize) -> usize {
    match c {
        '\t' => TAB - column % TAB,
        c => c.width().unwrap_or(1),
    }
}

fn width_of(s: &str) -> usize {
    s.chars().fold(0, |column, c| column + cell(c, column))
}

/// Where each row of a line starts. Breaks between words if it can. The blanks
/// that do not fit stay at the end of the row, out of sight.
fn wrap(line: &str, width: usize) -> Vec<usize> {
    let (mut starts, mut column, mut word) = (vec![0], 0, 0);
    if line.len() <= width && !line.contains('\t') {
        return starts;
    }
    for (i, c) in line.char_indices() {
        let start = starts[starts.len() - 1];
        let blank = matches!(c, ' ' | '\t');
        if column + cell(c, column) > width && i > start && !blank {
            let next = if word > start { word } else { i };
            starts.push(next);
            column = width_of(&line[next..i]);
        }
        column += cell(c, column);
        if blank {
            word = i + c.len_utf8();
        }
    }
    starts
}

impl Page {
    fn rows_of(&self, t: &Text, line: usize) -> Vec<Row> {
        let s = &t.lines[line];
        let starts = wrap(s, self.width.max(1));
        let ends = starts.iter().skip(1).copied().chain([s.len()]);
        let last = starts.len() - 1;
        let row = |(i, (from, to))| Row {
            line,
            from,
            to,
            wrapped: i < last,
        };
        starts.iter().copied().zip(ends).enumerate().map(row).collect()
    }

    /// The row of a place in the text, as a line and one of its rows.
    fn row_of(&self, t: &Text, p: Pos) -> (usize, usize) {
        let starts = wrap(&t.lines[p.line], self.width.max(1));
        (p.line, starts.partition_point(|s| *s <= p.at) - 1)
    }

    /// Goes up or down some rows, stopping at the ends of the text.
    fn walk(&self, t: &Text, (mut line, mut row): (usize, usize), down: bool, mut n: usize) -> (usize, usize) {
        let count = |line: usize| wrap(&t.lines[line], self.width.max(1)).len();
        if down {
            loop {
                let left = count(line).saturating_sub(row + 1);
                if n <= left {
                    return (line, row + n);
                }
                if line + 1 == t.lines.len() {
                    return (line, row + left);
                }
                n -= left + 1;
                (line, row) = (line + 1, 0);
            }
        }
        while n > row {
            if line == 0 {
                return (0, 0);
            }
            n -= row + 1;
            line -= 1;
            row = count(line) - 1;
        }
        (line, row - n)
    }

    /// The rows in the window, from top to bottom.
    pub fn rows(&self, t: &Text) -> Vec<Row> {
        let lines = self.top.0.min(t.lines.len())..t.lines.len();
        let rows = lines.flat_map(|line| self.rows_of(t, line));
        rows.skip(self.top.1).take(self.height).collect()
    }

    pub fn scroll(&mut self, t: &Text, down: bool, n: usize) {
        self.top = self.walk(t, self.top, down, n);
    }

    /// Position of the scrollbar, in parts of `1000`, if it is needed.
    pub fn progress(&self, t: &Text) -> Option<usize> {
        let whole = self.top == (0, 0) && self.walk(t, (0, 0), true, self.height).0 + 1 == t.lines.len();
        let all = whole
            && self
                .rows(t)
                .last()
                .is_none_or(|r| r.line + 1 == t.lines.len() && !r.wrapped);
        let last = (t.lines.len() - 1).max(1);
        (!all).then(|| (self.top.0 * 1000 / last).min(1000))
    }

    pub fn go_to(&mut self, t: &Text, parts: usize) {
        self.top = ((t.lines.len() - 1) * parts.min(1000) / 1000, 0);
    }

    /// Scrolls the least needed for the cursor to be in the window.
    pub fn follow(&mut self, t: &Text) {
        self.top.0 = self.top.0.min(t.lines.len() - 1);
        self.top.1 = self.top.1.min(self.rows_of(t, self.top.0).len() - 1);
        let at = self.row_of(t, t.cursor);
        let highest = self.walk(t, at, false, self.height.saturating_sub(1));
        self.top = self.top.clamp(highest, at);
    }

    /// Column and row in the window of a place in the text, if it is there.
    pub fn find(&self, t: &Text, p: Pos) -> Option<(u16, u16)> {
        let rows = self.rows(t);
        let here = |r: &Row| r.line == p.line && r.from <= p.at && (p.at < r.to || (p.at == r.to && !r.wrapped));
        let y = rows.iter().position(here)?;
        let x = width_of(&t.lines[p.line][rows[y].from..p.at]);
        Some((x.min(self.width) as u16, y as u16))
    }

    fn at_column(t: &Text, r: Row, column: usize) -> Pos {
        let s = &t.lines[r.line][r.from..r.to];
        let (mut x, mut last) = (0, 0);
        for (i, c) in s.char_indices() {
            last = i;
            x += cell(c, x);
            if x > column {
                return Pos {
                    line: r.line,
                    at: r.from + i,
                };
            }
        }
        // The end of a wrapped row already belongs to the next one.
        Pos {
            line: r.line,
            at: if r.wrapped { r.from + last } else { r.to },
        }
    }

    /// The place in the text under a point of the window.
    pub fn place(&self, t: &Text, x: u16, y: u16) -> Pos {
        let rows = self.rows(t);
        match rows.get(y as usize).or(rows.last()) {
            Some(r) if rows.len() > y as usize => Self::at_column(t, *r, x as usize),
            _ => t.end(),
        }
    }

    /// Moves the cursor some rows, keeping its column.
    pub fn move_rows(&self, t: &mut Text, down: bool, n: usize, extend: bool) {
        let (line, row) = self.row_of(t, t.cursor);
        let from = self.rows_of(t, line)[row].from;
        let column = t.column.unwrap_or_else(|| width_of(&t.lines[line][from..t.cursor.at]));
        let to = self.walk(t, (line, row), down, n);
        let p = if to == (line, row) {
            // Nowhere to go: the start or the end of the text.
            if down {
                t.end()
            } else {
                Pos::default()
            }
        } else {
            Self::at_column(t, self.rows_of(t, to.0)[to.1], column)
        };
        t.go(p, extend);
        t.column = Some(column);
    }

    /// The start or the end of the row of the cursor and, if it is already
    /// there, of the line.
    pub fn edge(&self, t: &Text, end: bool) -> Pos {
        let (line, row) = self.row_of(t, t.cursor);
        let r = self.rows_of(t, line)[row];
        let (near, far) = if end {
            (Self::at_column(t, r, usize::MAX), t.lines[line].len())
        } else {
            (Pos { line, at: r.from }, 0)
        };
        if near == t.cursor {
            Pos { line, at: far }
        } else {
            near
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(width: usize, height: usize) -> Page {
        Page {
            width,
            height,
            ..Page::default()
        }
    }

    fn shown(p: &Page, t: &Text) -> Vec<String> {
        let rows = p.rows(t).into_iter();
        rows.map(|r| t.lines[r.line][r.from..r.to].to_string()).collect()
    }

    #[test]
    fn wrapping() {
        for (s, want) in [
            ("hello big world", vec!["hello ", "big ", "world"]),
            ("abcdefghij", vec!["abcdefg", "hij"]),
            ("a abcdefghij", vec!["a ", "abcdefg", "hij"]),
            ("日本語日本", vec!["日本語", "日本"]),
            ("\tabc\tde", vec!["\tabc\t", "de"]),
            ("1234567   x", vec!["1234567   ", "x"]),
            ("", vec![""]),
        ] {
            assert_eq!(shown(&page(7, 9), &Text::new(s)), want, "{s:?}");
        }
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut t = Text::new("abcdef\nab\nabcdef\n");
        let p = page(20, 5);
        t.go(Pos { line: 0, at: 5 }, false);
        p.move_rows(&mut t, true, 1, false);
        assert_eq!(t.cursor, Pos { line: 1, at: 2 });
        p.move_rows(&mut t, true, 1, false);
        assert_eq!(t.cursor, Pos { line: 2, at: 5 });
        p.move_rows(&mut t, true, 9, true);
        assert_eq!(t.cursor, Pos { line: 3, at: 0 });
        assert_eq!(t.selected().as_deref(), Some("f\n"));
        p.move_rows(&mut t, false, 9, false);
        assert_eq!(t.cursor, Pos { line: 0, at: 5 });
        p.move_rows(&mut t, false, 1, false);
        assert_eq!(t.cursor, Pos::default());
    }

    #[test]
    fn the_cursor_stays_in_sight() {
        let text: String = (0..50).map(|n| format!("line {n} with some words\n")).collect();
        for (width, height) in [(1, 1), (3, 4), (10, 3), (80, 10)] {
            let (mut t, mut p) = (Text::new(&text), page(width, height));
            assert!(p.progress(&t).is_some());
            for down in [true, false] {
                for _ in 0..60 {
                    p.move_rows(&mut t, down, 7, false);
                    p.follow(&t);
                    assert!(p.find(&t, t.cursor).is_some(), "{width}x{height} {:?}", t.cursor);
                }
            }
            t.go(t.end(), false);
            p.follow(&t);
            let (_, y) = p.find(&t, t.cursor).unwrap();
            assert_eq!(y as usize, height - 1);
            // Shorter all of a sudden.
            t.select_all();
            t.insert("x");
            p.follow(&t);
            assert_eq!(shown(&p, &t), ["x"]);
            assert_eq!(p.progress(&t), None);
        }
    }

    #[test]
    fn points_and_places_agree() {
        let t = Text::new("one two three four\n\tx\n日本");
        let p = page(8, 9);
        for r in p.rows(&t) {
            for (i, _) in t.lines[r.line][r.from..r.to].char_indices() {
                let at = Pos {
                    line: r.line,
                    at: r.from + i,
                };
                let (x, y) = p.find(&t, at).unwrap();
                assert_eq!(p.place(&t, x, y), at);
            }
        }
        assert_eq!(p.place(&t, 50, 0), Pos { line: 0, at: 7 });
        assert_eq!(p.place(&t, 0, 50), t.end());
    }

    #[test]
    fn home_and_end() {
        let mut t = Text::new("one two three");
        let p = page(8, 9);
        t.go(Pos { line: 0, at: 1 }, false);
        let mut press = |end| {
            let to = p.edge(&t, end);
            t.go(to, false);
            t.cursor.at
        };
        assert_eq!([press(true), press(true)], [7, 13]);
        assert_eq!([press(false), press(false)], [8, 0]);
    }
}
