//! Starting from the text console of Linux, with no graphical screen.
//!
//! The console does not give the mouse to programs, and has few colors and
//! symbols. So there Tiriva opens as a session, the same of the login screen.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use tiriva_kit::i18n::tr;

/// `/dev/tty1` is a console. `/dev/pts/1`, `/dev/ttyS0` and `/dev/tty` are not.
fn is_console(terminal: &Path) -> bool {
    let number = terminal.to_str().and_then(|t| t.strip_prefix("/dev/tty"));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn installed(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

pub enum Start {
    /// Go on in this terminal, perhaps with something to tell the user.
    Here(Option<&'static str>),
    /// There was a session, and the user has already left it.
    Done,
}

/// Opens the session if this is a console, and waits for its end.
pub fn start() -> Start {
    let terminal = std::fs::read_link("/proc/self/fd/0").unwrap_or_default();
    let stay = std::env::var_os("TIRIVA_CONSOLE").is_some_and(|v| !v.is_empty());
    if stay || !is_console(&terminal) {
        return Start::Here(None);
    }
    if !["tiriva-session", "labwc", "foot"].into_iter().all(installed) {
        return Start::Here(Some(tr("No mouse on this console. Install labwc and foot to have it.")));
    }
    // One that ends right away never showed up.
    const TOO_SOON: Duration = Duration::from_secs(3);
    let since = Instant::now();
    let ended = Command::new("tiriva-session").status();
    if ended.is_ok_and(|s| s.success()) && since.elapsed() > TOO_SOON {
        return Start::Done;
    }
    Start::Here(Some(tr(
        "The session with the mouse failed. See ~/.local/state/tiriva/session.log",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telling_the_console_from_other_terminals() {
        for (terminal, want) in [
            ("/dev/tty1", true),
            ("/dev/tty12", true),
            ("/dev/tty", false),
            ("/dev/ttyS0", false),
            ("/dev/ttyUSB0", false),
            ("/dev/pts/1", false),
            ("pipe:[123]", false),
        ] {
            assert_eq!(is_console(Path::new(terminal)), want, "{terminal}");
        }
    }
}
