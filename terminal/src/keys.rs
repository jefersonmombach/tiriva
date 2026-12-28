//! Translates Tiriva keys and mouse into what a terminal program expects.

use tiriva_kit::{MouseAction, MouseButton};
use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Mode};

/// A key in the kit's format ("a", "Ctrl+c", "Alt+Up") as xterm bytes.
pub fn key(name: &str, app_cursor: bool) -> Vec<u8> {
    let mut rest = name;
    let mut has = |m: &str| match rest.strip_prefix(m) {
        Some(r) if !r.is_empty() => {
            rest = r;
            true
        }
        _ => false,
    };
    let (ctrl, alt, shift) = (has("Ctrl+"), has("Alt+"), has("Shift+"));
    let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    // Arrows and the like: ESC [ A, or ESC [ 1 ; 5 A with a modifier.
    let letter = |c: char, ss3: bool| match (modifier, ss3) {
        (1, true) => format!("\x1bO{c}"),
        (1, false) => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{modifier}{c}"),
    };
    let tilde = |n: u8| match modifier {
        1 => format!("\x1b[{n}~"),
        _ => format!("\x1b[{n};{modifier}~"),
    };
    let special = match rest {
        "Up" => letter('A', app_cursor),
        "Down" => letter('B', app_cursor),
        "Right" => letter('C', app_cursor),
        "Left" => letter('D', app_cursor),
        "Home" => letter('H', app_cursor),
        "End" => letter('F', app_cursor),
        "F1" => letter('P', true),
        "F2" => letter('Q', true),
        "F3" => letter('R', true),
        "F4" => letter('S', true),
        "Insert" => tilde(2),
        "Delete" => tilde(3),
        "PageUp" => tilde(5),
        "PageDown" => tilde(6),
        "F5" => tilde(15),
        "F6" => tilde(17),
        "F7" => tilde(18),
        "F8" => tilde(19),
        "F9" => tilde(20),
        "F10" => tilde(21),
        "F11" => tilde(23),
        "F12" => tilde(24),
        "Tab" if shift => "\x1b[Z".into(),
        _ => String::new(),
    };
    if !special.is_empty() {
        return special.into_bytes();
    }
    let mut out = if alt { vec![0x1b] } else { vec![] };
    let plain = match rest {
        "Enter" => "\r",
        "Tab" => "\t",
        "Esc" => "\x1b",
        "Space" if ctrl => "\0",
        "Space" => " ",
        "Backspace" if ctrl => "\x08",
        "Backspace" => "\x7f",
        _ => {
            let mut chars = rest.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if ctrl => match c {
                    'a'..='z' | 'A'..='Z' | '[' | '\\' | ']' | '^' | '_' => out.push(c as u8 & 0x1f),
                    '4'..='7' => out.push(c as u8 - b'4' + 0x1c), // Ctrl+\ ] ^ _
                    '@' | '2' => out.push(0),
                    _ => return vec![],
                },
                (Some(c), None) => out.extend(c.to_string().bytes()),
                _ => return vec![], // a key we do not know
            }
            return out;
        }
    };
    out.extend(plain.bytes());
    out
}

/// Empty if the program did not ask for this kind of event.
pub fn mouse(mode: Mode, enc: Encoding, action: MouseAction, button: MouseButton, x: u16, y: u16) -> Vec<u8> {
    let wanted = match action {
        MouseAction::Down | MouseAction::WheelUp | MouseAction::WheelDown => mode != Mode::None,
        MouseAction::Up => !matches!(mode, Mode::None | Mode::Press),
        MouseAction::Drag => matches!(mode, Mode::ButtonMotion | Mode::AnyMotion),
    };
    if !wanted {
        return vec![];
    }
    let b = match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let up = action == MouseAction::Up;
    let code = match action {
        MouseAction::WheelUp => 64,
        MouseAction::WheelDown => 65,
        MouseAction::Drag => b + 32,
        _ => b,
    };
    match enc {
        Encoding::Sgr => format!("\x1b[<{code};{};{}{}", x + 1, y + 1, if up { 'm' } else { 'M' }).into_bytes(),
        // The old formats cannot safely go past column 95 (or 223).
        _ if x > 94 || y > 94 => vec![],
        _ => vec![
            0x1b,
            b'[',
            b'M',
            32 + if up { 3 } else { code },
            33 + x as u8,
            33 + y as u8,
        ],
    }
}

/// Pasted text. ESC is dropped so malicious text cannot pass for keystrokes.
pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let clean: String = text.replace("\r\n", "\r").replace('\n', "\r");
    let clean: String = clean
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\r' | '\t'))
        .collect();
    if bracketed {
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        clean.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_bytes() {
        for (name, app, want) in [
            ("a", false, "a"),
            ("ç", false, "ç"),
            ("+", false, "+"),
            ("Ctrl+c", false, "\x03"),
            ("Alt+.", false, "\x1b."),
            ("Ctrl+4", false, "\x1c"),
            ("Up", false, "\x1b[A"),
            ("Up", true, "\x1bOA"),
            ("Ctrl+Left", true, "\x1b[1;5D"),
            ("Shift+Tab", false, "\x1b[Z"),
            ("F2", false, "\x1bOQ"),
            ("Shift+F5", false, "\x1b[15;2~"),
            ("Backspace", false, "\x7f"),
            ("Alt+Enter", false, "\x1b\r"),
        ] {
            assert_eq!(key(name, app), want.as_bytes(), "{name}");
        }
    }

    #[test]
    fn pasting_does_not_inject_commands() {
        assert_eq!(paste("a\nb\x1b[201~", true), b"\x1b[200~a\rb[201~\x1b[201~");
    }

    #[test]
    fn mouse_only_when_requested() {
        let m = |mode| mouse(mode, Encoding::Sgr, MouseAction::Drag, MouseButton::Left, 4, 2);
        assert_eq!(m(Mode::ButtonMotion), b"\x1b[<32;5;3M");
        assert!(m(Mode::PressRelease).is_empty());
    }
}
