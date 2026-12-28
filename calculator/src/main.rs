//! Calculator. The keys on the screen and those of the keyboard do the same.

mod engine;

use engine::Error;
use tiriva_kit::i18n::tr;
use tiriva_kit::{canvas, App, Color, Event, Handle, Look, MouseAction, MouseButton, Span, Widget};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const LONGEST: usize = 200;
const HISTORY: usize = 100;
const OPERATORS: &str = "+-×÷^";

/// The keys on the screen: what each one shows, what it does as a key of the
/// keyboard, and how many columns of the grid it takes.
const KEYS: [&[(&str, &str, u16)]; 6] = [
    &[("C", "Esc", 1), ("(", "(", 1), (")", ")", 1), ("←", "Backspace", 1)],
    &[("√", "√", 1), ("^", "^", 1), ("%", "%", 1), ("÷", "÷", 1)],
    &[("7", "7", 1), ("8", "8", 1), ("9", "9", 1), ("×", "×", 1)],
    &[("4", "4", 1), ("5", "5", 1), ("6", "6", 1), ("-", "-", 1)],
    &[("1", "1", 1), ("2", "2", 1), ("3", "3", 1), ("+", "+", 1)],
    &[("0", "0", 2), (".", ".", 1), ("=", "Enter", 1)],
];
const GRID: u16 = 4;

struct Calculator {
    handle: Option<Handle>,
    /// The last result, while it is the beginning of the expression.
    start: Option<f64>,
    /// What was typed, after `start`. Decimals always with a point.
    typed: String,
    /// The expression is just the result of the previous one.
    solved: bool,
    error: Option<Error>,
    /// The previous expressions, with their results.
    past: Vec<(String, String)>,
    size: (u16, u16),
}

/// Numbers are kept with a point, and shown in the way of the language.
fn local(s: &str) -> String {
    s.replace('.', tr("."))
}

/// The end of a text, if it does not fit.
fn tail(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n <= width {
        return s.into();
    }
    let end: String = s.chars().skip(n + 1 - width.max(1)).collect();
    format!("…{end}")
}

impl Calculator {
    fn new() -> Self {
        Calculator {
            handle: None,
            start: None,
            typed: String::new(),
            solved: false,
            error: None,
            past: vec![],
            size: (0, 0),
        }
    }

    fn expression(&self) -> String {
        self.start.map(engine::show).unwrap_or_default() + &self.typed
    }

    fn result(&self) -> Result<f64, Error> {
        engine::solve(self.start, &self.typed)
    }

    fn clear(&mut self) {
        (self.start, self.error, self.solved) = (None, None, false);
        self.typed.clear();
    }

    /// Adds to the expression, leaving out what would make no sense.
    fn push(&mut self, c: char) {
        self.error = None;
        let operator = OPERATORS.contains(c);
        // After a result, a number starts over and an operator goes on.
        if std::mem::take(&mut self.solved) && !operator && !matches!(c, '%') {
            self.start = None;
        }
        if self.typed.chars().count() >= LONGEST {
            return;
        }
        let last = self.typed.chars().last();
        let empty = last.is_none() && self.start.is_none();
        if operator {
            // The new operator takes the place of the one before, but a minus
            // may also be the sign of what comes next.
            let sign = c == '-' && last.is_none_or(|l| "×÷^(√".contains(l));
            if !sign {
                while self.typed.ends_with(|l| OPERATORS.contains(l)) {
                    self.typed.pop();
                }
                let nothing = self.typed.is_empty() && self.start.is_none();
                if nothing || self.typed.ends_with(['(', '√']) {
                    return;
                }
            }
        }
        match c {
            '.' => {
                let number = self.typed.rsplit(|c: char| !c.is_ascii_digit() && c != '.').next();
                if number.is_some_and(|n| n.contains('.')) {
                    return;
                }
                if !last.is_some_and(|l| l.is_ascii_digit()) {
                    self.typed.push('0');
                }
            }
            '%' if empty || last.is_some_and(|l| !l.is_ascii_digit() && !")%".contains(l)) => return,
            ')' => {
                let count = |c| self.typed.matches(c).count();
                let done = last.is_some_and(|l| l.is_ascii_digit() || ")%".contains(l));
                if !done || count('(') <= count(')') {
                    return;
                }
            }
            _ => {}
        }
        self.typed.push(c);
    }

    fn equals(&mut self) {
        if self.solved || (self.typed.is_empty() && self.start.is_none()) {
            return;
        }
        match self.result() {
            Ok(n) => {
                self.past.push((self.expression(), engine::show(n)));
                if self.past.len() > HISTORY {
                    self.past.remove(0);
                }
                self.clear();
                (self.start, self.solved) = (Some(n), true);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn back(&mut self) {
        self.error = None;
        if self.typed.pop().is_none() {
            // A result goes away whole: its digits are not what was typed.
            self.clear();
        }
        self.solved = self.start.is_some() && self.typed.is_empty();
    }

    fn copy(&self) {
        let result = self.result().map(engine::show);
        if let (Ok(n), Some(h)) = (result, &self.handle) {
            h.copy(local(&n));
            h.notify(tr("Result copied"));
        }
    }

    fn key(&mut self, key: &str) {
        match key {
            "Enter" | "=" => self.equals(),
            "Backspace" => self.back(),
            "Esc" | "Delete" | "c" | "C" => self.clear(),
            "Ctrl+c" => self.copy(),
            "*" | "x" | "X" => self.push('×'),
            "/" | ":" => self.push('÷'),
            "," => self.push('.'),
            "r" => self.push('√'),
            _ => {
                let mut chars = key.chars();
                if let (Some(c), None) = (chars.next(), chars.next()) {
                    if c.is_ascii_digit() || "+-×÷^√%.()".contains(c) {
                        self.push(c);
                    }
                }
            }
        }
    }

    fn paste(&mut self, text: &str) {
        let is_part = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
        let mut number = String::new();
        // The character at the end only marks where the last number stops.
        for c in text.chars().take(LONGEST).chain([' ']) {
            if is_part(c) {
                number.push(c);
                continue;
            }
            for c in engine::clean(&std::mem::take(&mut number)).chars() {
                self.push(c);
            }
            self.key(&c.to_string());
        }
    }

    /// Height of each key, blank line included, and the row where they start.
    fn grid(&self) -> (u16, u16) {
        let rows = KEYS.len() as u16;
        let tall = if self.size.1 >= rows * 2 + 4 { 2 } else { 1 };
        (tall, self.size.1.saturating_sub(rows * tall))
    }

    /// Place of a key: the first column and the width.
    fn place(&self, column: u16, columns: u16) -> (u16, u16) {
        let edge = |c: u16| c * (self.size.0 + 1) / GRID;
        let x = edge(column);
        (x, (edge(column + columns) - x).saturating_sub(1))
    }

    fn click(&mut self, x: u16, y: u16) {
        let (tall, top) = self.grid();
        let Some(row) = y.checked_sub(top).and_then(|y| KEYS.get((y / tall) as usize)) else {
            return;
        };
        if !(y - top).is_multiple_of(tall) {
            return;
        }
        let mut column = 0;
        for (_, key, columns) in *row {
            let (from, width) = self.place(column, *columns);
            if (from..from + width).contains(&x) {
                return self.key(key);
            }
            column += columns;
        }
    }

    fn keypad(&self) -> Vec<Vec<Span>> {
        let mut rows = vec![];
        for keys in KEYS {
            let (mut line, mut column, mut x) = (vec![], 0, 0);
            for (label, key, columns) in keys {
                let (from, width) = self.place(column, *columns);
                column += columns;
                let bg = match *key {
                    "Enter" => 2,
                    "Esc" | "Backspace" => 1,
                    k if k.starts_with(|c: char| c.is_ascii_digit() || c == '.') => 8,
                    _ => 4,
                };
                line.push(" ".repeat((from - x) as usize).into());
                line.push(Span {
                    text: format!("{:^1$}", local(label), width as usize),
                    look: Look {
                        fg: Some(Color::Index(if bg == 8 { 15 } else { 0 })),
                        bg: Some(Color::Index(bg)),
                        bold: true,
                        ..Look::default()
                    },
                });
                x = from + width;
            }
            rows.push(line);
            if self.grid().0 > 1 {
                rows.push(vec![]);
            }
        }
        rows
    }
}

fn message(e: Error) -> &'static str {
    match e {
        Error::Incomplete => tr("Something is missing"),
        Error::DivisionByZero => tr("Cannot divide by zero"),
        Error::Undefined => tr("There is no such number"),
        Error::TooBig => tr("The number is too big"),
    }
}

impl App for Calculator {
    fn title(&self) -> String {
        tr("Calculator").into()
    }

    fn size(&self) -> (u16, u16) {
        (35, 20)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    fn update(&mut self, ev: Event) {
        match ev {
            Event::CanvasSize { width, height, .. } => self.size = (width, height),
            Event::Key { key } => self.key(&key),
            Event::Paste { text, .. } => self.paste(&text),
            Event::Mouse {
                action: MouseAction::Down,
                button: MouseButton::Left,
                x,
                y,
                ..
            } => self.click(x, y),
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        let width = self.size.0 as usize;
        let right = |s: &str, look: Look| {
            let s = tail(&local(s), width.saturating_sub(1));
            let text = format!("{s:>0$} ", width.saturating_sub(1));
            vec![Span { text, look }]
        };
        let dim = Look {
            fg: Some(Color::Index(8)),
            ..Look::default()
        };
        let strong = Look {
            bold: true,
            fg: Some(Color::Index(15)),
            ..Look::default()
        };
        let mut screen: Vec<Vec<Span>> = self
            .past
            .iter()
            .map(|(what, result)| right(&format!("{what} = {result}"), dim))
            .collect();
        let expression = self.expression();
        screen.push(right(if expression.is_empty() { "0" } else { &expression }, strong));
        // Below, what it is worth so far, or what is wrong with it.
        screen.push(match (self.error, self.result()) {
            (Some(e), _) => right(
                message(e),
                Look {
                    fg: Some(Color::Index(9)),
                    ..Look::default()
                },
            ),
            (None, Ok(n)) if !self.solved && engine::show(n) != expression => {
                right(&format!("= {}", engine::show(n)), dim)
            }
            _ => vec![],
        });
        // The newest lines are the ones next to the keys.
        let room = self.grid().1 as usize;
        let mut rows = vec![vec![]; room.saturating_sub(screen.len())];
        rows.extend(screen.split_off(screen.len().saturating_sub(room)));
        rows.extend(self.keypad());
        vec![canvas("keys", rows)]
    }
}

fn main() {
    tiriva_kit::i18n::init("calculator", LOCALES);
    tiriva_kit::run(Calculator::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(keys: &str) -> Calculator {
        let mut c = Calculator::new();
        for k in keys.split(' ') {
            c.key(k);
        }
        c
    }

    #[test]
    fn typing() {
        for (keys, want) in [
            ("2 + 3 =", "5"),
            ("2 + * 3", "2×3"),
            ("2 * - 3", "2×-3"),
            ("2 * - + 3", "2+3"),
            ("+ 5", "5"),
            ("- 5", "-5"),
            (", 5 . 1", "0.51"),
            ("1 , 5 + , 2", "1.5+0.2"),
            ("( 2 + 3 ) )", "(2+3)"),
            ("% 5 % %", "5%%"),
            ("( * 5", "(5"),
            ("2 + 3 = 7", "7"),
            ("2 + 3 = * 2", "5×2"),
            ("2 + 3 = - 2 =", "3"),
            ("1 2 Backspace", "1"),
            ("2 + 3 = Backspace", ""),
            ("2 + 3 = * Backspace 7", "7"),
            ("2 + Esc 4", "4"),
            ("2 + = 3", "2+3"),
        ] {
            assert_eq!(type_in(keys).expression(), want, "{keys}");
        }
    }

    #[test]
    fn a_result_keeps_the_digits_that_do_not_show() {
        assert_eq!(type_in("1 / 3 = * 3 =").expression(), "1");
    }

    #[test]
    fn pasting() {
        let paste = |s: &str| {
            let mut c = Calculator::new();
            c.paste(s);
            c.expression()
        };
        assert_eq!(paste("R$ 1.234,56\n"), "1234.56");
        assert_eq!(paste("2 * (3 + 4)"), "2×(3+4)");
    }

    #[test]
    fn a_click_hits_the_key_under_it() {
        let mut c = Calculator::new();
        for size in [(31, 18), (20, 9), (60, 30)] {
            c.size = size;
            let rows: Vec<Vec<Span>> = c.view().into_iter().fold(vec![], |_, w| match w {
                Widget::Canvas { rows, .. } => rows,
                _ => vec![],
            });
            assert_eq!(rows.len(), size.1 as usize);
            for (digit, want) in [("7", "7"), ("0", "0"), ("5", "5")] {
                c.clear();
                let y = rows.iter().rposition(|r| r.iter().any(|s| s.text.trim() == digit));
                let y = y.unwrap();
                let line: String = rows[y].iter().map(|s| s.text.as_str()).collect();
                let x = line.chars().position(|c| c.to_string() == digit).unwrap();
                c.click(x as u16, y as u16);
                assert_eq!(c.expression(), want, "{size:?}");
            }
        }
    }

    #[test]
    fn translations_are_complete() {
        let sources = [include_str!("main.rs")];
        assert_eq!(tiriva_kit::i18n::audit(&sources, LOCALES), Vec::<String>::new());
    }
}
