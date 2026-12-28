//! The arithmetic: reads an expression, solves it and writes the number.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Error {
    /// Something is missing or out of place.
    Incomplete,
    DivisionByZero,
    /// Such as the square root of a negative number.
    Undefined,
    TooBig,
}

type Result<T> = std::result::Result<T, Error>;

/// A number, and whether it was written as a percentage.
type Value = (f64, bool);

struct Parser<'a> {
    rest: &'a str,
}

/// Solves an expression. `start` is a number that comes before it: the last
/// result with all its digits, more than those that are shown.
pub fn solve(start: Option<f64>, text: &str) -> Result<f64> {
    let mut p = Parser { rest: text };
    let n = p.sum(start)?;
    if !p.rest.is_empty() {
        return Err(Error::Incomplete);
    }
    finite(n)
}

fn finite(n: f64) -> Result<f64> {
    if n.is_nan() {
        Err(Error::Undefined)
    } else if n.is_infinite() {
        Err(Error::TooBig)
    } else {
        Ok(n)
    }
}

/// Adds, hiding the noise of binary fractions: 0.1 + 0.2 - 0.3 is zero.
fn add(a: f64, b: f64) -> f64 {
    let n = a + b;
    if n.abs() < a.abs().max(b.abs()) * 4.0 * f64::EPSILON {
        0.0
    } else {
        n
    }
}

impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn sum(&mut self, start: Option<f64>) -> Result<f64> {
        let (mut n, _) = self.product(start)?;
        loop {
            let sign = match self.rest.chars().next() {
                Some('+') => 1.0,
                Some('-') => -1.0,
                _ => return Ok(n),
            };
            self.rest = &self.rest[1..];
            let (b, percent) = self.product(None)?;
            // As in a shop: 200 + 10% is 220.
            n = add(n, sign * if percent { n * b } else { b });
        }
    }

    fn product(&mut self, start: Option<f64>) -> Result<Value> {
        let (mut n, mut percent) = self.signed(start)?;
        loop {
            if self.take('÷') {
                let (b, _) = self.signed(None)?;
                if b == 0.0 {
                    return Err(Error::DivisionByZero);
                }
                n /= b;
            } else if self.take('×') || self.rest.starts_with(|c: char| c.is_ascii_digit() || "(√.".contains(c)) {
                // Also with no sign between them: 2(3+4).
                n *= self.signed(None)?.0;
            } else {
                return Ok((n, percent));
            }
            percent = false;
        }
    }

    fn signed(&mut self, start: Option<f64>) -> Result<Value> {
        if start.is_none() && self.take('-') {
            let (n, percent) = self.signed(None)?;
            return Ok((-n, percent));
        }
        self.power(start)
    }

    fn power(&mut self, start: Option<f64>) -> Result<Value> {
        let mut n = match start {
            Some(n) => n,
            None => self.number()?,
        };
        let mut percent = false;
        while self.take('%') {
            n /= 100.0;
            percent = true;
        }
        if self.take('^') {
            let (b, _) = self.signed(None)?;
            if n == 0.0 && b < 0.0 {
                return Err(Error::DivisionByZero);
            }
            return Ok((finite(n.powf(b))?, false));
        }
        Ok((n, percent))
    }

    fn number(&mut self) -> Result<f64> {
        if self.take('√') {
            let (n, _) = self.power(None)?;
            return finite(n.sqrt());
        }
        if self.take('(') {
            let n = self.sum(None)?;
            // Those left open at the end are closed.
            return if self.take(')') || self.rest.is_empty() {
                Ok(n)
            } else {
                Err(Error::Incomplete)
            };
        }
        let end = self.rest.find(|c: char| !c.is_ascii_digit() && c != '.');
        let (digits, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        digits.parse().map_err(|_| Error::Incomplete)
    }
}

/// Writes a number with up to 14 digits, so that the noise of binary fractions
/// does not show. What is too big or too small becomes 1.5×10^20.
pub fn show(n: f64) -> String {
    let trim = |s: &str| s.trim_end_matches('0').trim_end_matches('.').to_string();
    let size = n.abs();
    if n == 0.0 {
        "0".into()
    } else if size < 1e15 && n.fract() == 0.0 {
        format!("{n}")
    } else if (1e-9..1e15).contains(&size) {
        let whole = size.log10().floor() as i32 + 1;
        let s = format!("{n:.*}", (14 - whole).max(0) as usize);
        if s.contains('.') {
            trim(&s)
        } else {
            s
        }
    } else {
        let s = format!("{n:.13e}");
        let (digits, power) = s.split_once('e').unwrap_or((&s, "0"));
        format!("{}×10^{power}", trim(digits))
    }
}

/// Reads a number written by people or by other programs, with either mark for
/// decimals and perhaps another one between thousands: 1.234,56 or 1,234.56.
pub fn clean(text: &str) -> String {
    let marks: Vec<char> = text.chars().filter(|c| matches!(c, '.' | ',')).collect();
    let last = marks.last().copied();
    let repeated = marks.iter().filter(|c| Some(**c) == last).count() > 1;
    let decimal = last.filter(|_| !repeated);
    let keep = |c: char| match c {
        '.' | ',' => (Some(c) == decimal).then_some('.'),
        c => Some(c),
    };
    text.chars().filter_map(keep).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calc(s: &str) -> String {
        match solve(None, s) {
            Ok(n) => show(n),
            Err(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn expressions() {
        for (text, want) in [
            ("2+3×4", "14"),
            ("(2+3)×4", "20"),
            ("10-4-3", "3"),
            ("100÷10÷2", "5"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("2^-1", "0.5"),
            ("2×-3", "-6"),
            ("√9+1", "4"),
            ("√(9+16)", "5"),
            ("2√9", "6"),
            ("√4^2", "4"),
            ("2(3+4)", "14"),
            ("(1+2)(3+4)", "21"),
            ("2×(3+4", "14"),
            (".5+.5", "1"),
        ] {
            assert_eq!(calc(text), want, "{text}");
        }
    }

    #[test]
    fn percentages() {
        for (text, want) in [
            ("200+10%", "220"),
            ("200-10%", "180"),
            ("200×10%", "20"),
            ("50%", "0.5"),
            ("100+50%×2", "101"),
            ("200+10%+10%", "242"),
        ] {
            assert_eq!(calc(text), want, "{text}");
        }
    }

    #[test]
    fn the_noise_of_fractions_does_not_show() {
        for (text, want) in [
            ("0.1+0.2", "0.3"),
            ("0.1+0.2-0.3", "0"),
            ("1.1×3", "3.3"),
            ("4.35×100", "435"),
            ("1÷3", "0.33333333333333"),
            ("19.99×3", "59.97"),
        ] {
            assert_eq!(calc(text), want, "{text}");
        }
        assert_eq!(solve(Some(1.0 / 3.0), "×3"), Ok(1.0));
        assert_eq!(solve(Some(-3.0), "^2"), Ok(9.0));
    }

    #[test]
    fn mistakes() {
        for (text, want) in [
            ("1÷0", "DivisionByZero"),
            ("0^-1", "DivisionByZero"),
            ("√(1-2)", "Undefined"),
            ("10^999", "TooBig"),
            ("", "Incomplete"),
            ("2+", "Incomplete"),
            ("()", "Incomplete"),
            ("1.2.3", "Incomplete"),
            ("2)", "Incomplete"),
            ("abc", "Incomplete"),
        ] {
            assert_eq!(calc(text), want, "{text}");
        }
    }

    #[test]
    fn sizes() {
        for (n, want) in [
            (999_999_999_999_999.0, "999999999999999"),
            (1.5e20, "1.5×10^20"),
            (-2.5e-12, "-2.5×10^-12"),
            (0.000_123, "0.000123"),
            (123_456_789.125, "123456789.125"),
            (99_999_999_999_999.9, "100000000000000"),
        ] {
            assert_eq!(show(n), want);
        }
    }

    #[test]
    fn numbers_from_elsewhere() {
        for (text, want) in [
            ("1.234,56", "1234.56"),
            ("1,234.56", "1234.56"),
            ("1.234.567", "1234567"),
            ("3,5", "3.5"),
            ("3.5", "3.5"),
            ("12", "12"),
        ] {
            assert_eq!(clean(text), want);
        }
    }
}
