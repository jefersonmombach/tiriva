//! Terminal in a window. `tiriva-terminal` opens the shell; `tiriva-terminal htop`
//! opens a program, which turns any terminal program into an app.

mod keys;

use pty_process::blocking::{open, Command, Pty};
use pty_process::Size;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tiriva_kit::i18n::{tr, trf};
use tiriva_kit::{io_error, styled, App, Color, Event, Handle, Look, MouseAction, Span, Style, Widget};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const HISTORY: usize = 2000;
const FRAME: Duration = Duration::from_millis(16);

/// What the program asks of the terminal besides writing on the screen.
struct Requests {
    title: String,
    input: Sender<Vec<u8>>,
}

impl vt100::Callbacks for Requests {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let t = String::from_utf8_lossy(title);
        self.title = t.chars().filter(|c| !c.is_control()).take(80).collect();
    }

    /// Questions about the terminal: without an answer, some programs just wait.
    fn unhandled_csi(&mut self, s: &mut vt100::Screen, i: Option<u8>, _: Option<u8>, p: &[&[u16]], c: char) {
        let first = p.first().and_then(|p| p.first()).copied().unwrap_or(0);
        let reply = match (i, c, first) {
            (None, 'c', 0) => "\x1b[?62;22c".into(),
            (Some(b'>'), 'c', 0) => "\x1b[>0;0;0c".into(),
            (None, 'n', 5) => "\x1b[0n".into(),
            (None, 'n', 6) => {
                let (row, col) = s.cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1)
            }
            _ => return,
        };
        let _ = self.input.send(reply.into_bytes());
    }
}

type Parser = vt100::Parser<Requests>;

struct Shared {
    parser: Mutex<Parser>,
    /// A "new screen" notice is already on its way to the app.
    pending: AtomicBool,
}

struct Terminal {
    command: Vec<String>,
    /// Title until the program picks one.
    name: String,
    shared: Arc<Shared>,
    /// Bytes on their way to the program.
    input: Sender<Vec<u8>>,
    /// Handed to the thread that writes to the program once it opens.
    outbox: Option<Receiver<Vec<u8>>>,
    handle: Option<Handle>,
    pty: Option<Arc<Pty>>,
    pid: u32,
    error: Option<String>,
    last_frame: Instant,
}

fn pty_error(e: &pty_process::Error) -> String {
    match e {
        pty_process::Error::Io(e) => io_error(e),
        e => e.to_string(),
    }
}

fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

impl Terminal {
    fn new(name: String, command: Vec<String>) -> Self {
        let (input, outbox) = channel();
        let requests = Requests {
            title: String::new(),
            input: input.clone(),
        };
        let parser = Mutex::new(Parser::new_with_callbacks(nz(24), nz(80), HISTORY, requests));
        Terminal {
            command,
            name,
            shared: Arc::new(Shared {
                parser,
                pending: AtomicBool::new(false),
            }),
            input,
            outbox: Some(outbox),
            handle: None,
            pty: None,
            pid: 0,
            error: None,
            last_frame: Instant::now(),
        }
    }

    fn parser(&self) -> MutexGuard<'_, Parser> {
        self.shared.parser.lock().unwrap()
    }

    fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.input.send(bytes);
        }
    }

    /// Opens the program with the right window size from the start.
    fn spawn(&mut self, size: Size) -> Result<(), String> {
        let (Some(outbox), Some(handle)) = (self.outbox.take(), self.handle.clone()) else {
            return Ok(());
        };
        let (pty, pts) = open().map_err(|e| pty_error(&e))?;
        pty.resize(size).map_err(|e| pty_error(&e))?;
        let program = &self.command[0];
        let mut cmd = Command::new(program)
            .args(&self.command[1..])
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env_remove("TIRIVA_PROTOCOL");
        if let Some(home) = std::env::var_os("HOME").filter(|h| std::path::Path::new(h).is_dir()) {
            cmd = cmd.current_dir(home);
        }
        let mut child = cmd.spawn(pts).map_err(|e| format!("{program}: {}", pty_error(&e)))?;
        self.pid = child.id();
        let pty = Arc::new(pty);
        self.pty = Some(pty.clone());

        // Writes on another thread: the program may be slow to read pasted text.
        let writer = pty.clone();
        std::thread::spawn(move || {
            for bytes in outbox {
                if (&*writer).write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0; 64 * 1024];
            // The end of the program shows up here as an error or zero bytes.
            while let Ok(n @ 1..) = (&*pty).read(&mut buf) {
                shared.parser.lock().unwrap().process(&buf[..n]);
                if !shared.pending.swap(true, Ordering::AcqRel) {
                    handle.wake("");
                }
            }
            let _ = child.wait();
            handle.quit();
        });
        Ok(())
    }

    fn resize(&mut self, width: u16, height: u16) {
        self.parser().set_size(nz(height), nz(width));
        let size = Size::new(height.max(1), width.max(1));
        let done = match &self.pty {
            Some(pty) => pty.resize(size).map_err(|e| pty_error(&e)),
            None => self.spawn(size),
        };
        if let Err(e) = done {
            self.error = Some(trf("Could not open {error}", &[("error", &e)]));
        }
    }

    fn mouse(&self, action: MouseAction, button: tiriva_kit::MouseButton, x: u16, y: u16) {
        let mut p = self.parser();
        let s = p.screen_mut();
        let up = action == MouseAction::WheelUp;
        let wheel = up || action == MouseAction::WheelDown;
        let bytes = if s.mouse_protocol_mode() != vt100::MouseProtocolMode::None {
            keys::mouse(
                s.mouse_protocol_mode(),
                s.mouse_protocol_encoding(),
                action,
                button,
                x,
                y,
            )
        } else if wheel && s.alternate_screen() {
            // Full-screen programs without mouse, like less: the wheel becomes arrows.
            keys::key(if up { "Up" } else { "Down" }, s.application_cursor()).repeat(3)
        } else {
            if wheel {
                let at = s.scrollback();
                s.set_scrollback(if up { at + 3 } else { at.saturating_sub(3) });
            }
            vec![]
        };
        drop(p);
        self.write(bytes);
    }
}

fn color(c: vt100::Color) -> Option<Color> {
    match c {
        vt100::Color::Default => None,
        vt100::Color::Idx(n) => Some(Color::Index(n)),
        vt100::Color::Rgb(r, g, b) => Some(Color::Rgb(r, g, b)),
    }
}

/// Joins neighboring cells of the same style and drops blanks at the line's end.
fn row(s: &vt100::Screen, y: u16) -> Vec<Span> {
    let mut spans: Vec<Span> = vec![];
    for x in 0..s.size().1.get() {
        let Some(cell) = s.cell(y, x) else { break };
        if cell.is_wide_continuation() {
            continue;
        }
        let look = Look {
            fg: color(cell.fgcolor()),
            bg: color(cell.bgcolor()),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            reverse: cell.inverse(),
        };
        let text = if cell.has_contents() { cell.contents() } else { " " };
        match spans.last_mut() {
            Some(last) if last.look == look => last.text.push_str(text),
            _ => spans.push(Span {
                text: text.into(),
                look,
            }),
        }
    }
    if let Some(last) = spans.last_mut().filter(|l| l.look == Look::default()) {
        last.text.truncate(last.text.trim_end_matches(' ').len());
        if last.text.is_empty() {
            spans.pop();
        }
    }
    spans
}

impl App for Terminal {
    fn title(&self) -> String {
        let p = self.parser();
        match p.callbacks().title.as_str() {
            "" => self.name.clone(),
            t => t.into(),
        }
    }

    /// 80x24 usable, plus the frame.
    fn size(&self) -> (u16, u16) {
        (84, 26)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    /// With a program running inside the shell, asks for confirmation.
    fn can_close(&mut self) -> bool {
        let Some(pty) = &self.pty else { return true };
        let front = rustix::termios::tcgetpgrp(&**pty).map(|p| p.as_raw_nonzero().get() as u32);
        let busy = front.is_ok_and(|p| p != self.pid);
        if let (true, Some(h)) = (busy, &self.handle) {
            h.notify(tr("A program is running. Close again to end it."));
        }
        !busy
    }

    fn update(&mut self, ev: Event) {
        match ev {
            Event::CanvasSize { width, height, .. } => self.resize(width, height),
            Event::Key { key } => {
                let mut p = self.parser();
                p.screen_mut().set_scrollback(0); // typing goes back to the end
                let bytes = keys::key(&key, p.screen().application_cursor());
                drop(p);
                self.write(bytes);
            }
            Event::Paste { text, .. } => {
                let bracketed = self.parser().screen().bracketed_paste();
                self.write(keys::paste(&text, bracketed));
            }
            Event::Mouse {
                action, button, x, y, ..
            } => self.mouse(action, button, x, y),
            Event::Wake { .. } => {
                // Heavy output: at most one frame every 16 ms.
                std::thread::sleep(FRAME.saturating_sub(self.last_frame.elapsed()));
                self.last_frame = Instant::now();
                self.shared.pending.store(false, Ordering::Release);
            }
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        if let Some(e) = &self.error {
            return vec![styled(e, Style::Error)];
        }
        let p = self.parser();
        let s = p.screen();
        let (height, width) = s.size();
        let rows = (0..height.get()).map(|y| row(s, y)).collect();
        let (y, x) = s.cursor_position();
        let cursor = (!s.hide_cursor() && s.scrollback() == 0).then_some((x.min(width.get() - 1), y));
        vec![Widget::Canvas {
            id: "screen".into(),
            rows,
            cursor,
            grab: true,
        }]
    }
}

fn main() {
    tiriva_kit::i18n::init("terminal", LOCALES);
    let mut command: Vec<String> = std::env::args().skip(1).collect();
    let program = command.first().and_then(|c| std::path::Path::new(c).file_name());
    let name = program.map_or(tr("Terminal").into(), |n| n.to_string_lossy().into_owned());
    if command.is_empty() {
        command.push(
            std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/sh".into()),
        );
    }
    tiriva_kit::run(Terminal::new(name, command));
}

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        assert_eq!(
            tiriva_kit::i18n::audit(&[include_str!("main.rs")], super::LOCALES),
            Vec::<String>::new()
        );
    }
}
