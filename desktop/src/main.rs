//! Text-mode desktop: floating windows, menu, taskbar and icons.

mod apps;
mod console;
mod theme;
mod window;

use apps::Proc;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self as term, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, KeyCode,
    KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::Rect;
use std::collections::HashMap;
use std::io::Write;
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};
use theme::Theme;
use tiriva_kit::i18n::{self, tr, trf};
use tiriva_kit::manifest::{self, Manifest};
use tiriva_kit::{io_error, Command as FromApp, Event, Frame, MenuItem, MouseAction, Style, TrayItem};
use unicode_width::UnicodeWidthStr;
use window::{fill, key_name, put, Part, Window, MIN_H, MIN_W};

const TOAST: Duration = Duration::from_secs(5);
/// Closing again before this is a double click, not a second request.
const INSIST: Duration = Duration::from_millis(500);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const APPS_DIR: &str = "~/.local/share/tiriva/apps";
const LOG_PATH: &str = "~/.local/state/tiriva/tiriva.log";
const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const ICON_W: u16 = 16;

pub enum Msg {
    Term(term::Event),
    App(usize, FromApp),
    BadApp(usize, String),
    Gone(usize),
    /// The outer terminal was closed.
    TermGone,
}

enum Drag {
    /// Distance from the pointer to the window's corner.
    Move(usize, u16, u16),
    Resize(usize),
    Scroll(usize, usize),
    /// The app receives the drag.
    Canvas(usize, usize),
}

/// A running app.
struct Running {
    name: String,
    exec: Vec<String>,
    proc: Proc,
    tray: Vec<TrayItem>,
    /// Has shown something: a window or a taskbar item.
    seen: bool,
}

/// A menu opened by an app.
struct Popup {
    window: usize,
    items: Vec<MenuItem>,
    selected: Option<usize>,
    rect: Rect,
}

impl Popup {
    fn new(window: usize, items: Vec<MenuItem>, (x, y): (u16, u16), area: Rect) -> Self {
        let wide = |i: &MenuItem| i.label.width() + if i.hint.is_empty() { 0 } else { i.hint.width() + 3 };
        let w = (items.iter().map(wide).max().unwrap_or(0) as u16 + 4).min(area.width);
        let h = (items.len() as u16 + 2).min(area.height);
        // Above the pointer when there is no room below.
        let y = if y + h <= area.height {
            y
        } else {
            y.saturating_sub(h + 1)
        };
        let rect = Rect::new(x.min(area.width - w), y.min(area.height - h), w, h);
        Popup {
            window,
            items,
            selected: None,
            rect,
        }
    }

    fn usable(&self, i: usize) -> bool {
        self.items.get(i).is_some_and(|m| !m.id.is_empty() && !m.disabled)
    }

    fn at(&self, x: u16, y: u16) -> Option<usize> {
        let inside = self.rect.contains((x, y).into()) && y > self.rect.y;
        inside
            .then(|| (y - self.rect.y - 1) as usize)
            .filter(|i| self.usable(*i))
    }

    fn step(&mut self, back: bool) {
        let n = self.items.len();
        let from = self.selected.unwrap_or(if back { 0 } else { n.wrapping_sub(1) });
        let next = |k: usize| if back { (from + n - k % n) % n } else { (from + k) % n };
        self.selected = (1..=n).map(next).find(|i| self.usable(*i));
    }

    fn draw(&self, buf: &mut Buffer, t: &Theme) {
        let r = self.rect;
        for y in r.y + 1..=r.bottom() {
            let from = if y == r.bottom() { r.x + 1 } else { r.right() };
            for x in from..=r.right() {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_style(t.shadow);
                }
            }
        }
        fill(buf, r, " ", t.body);
        let line = "─".repeat(r.width as usize - 2);
        put(buf, r.x, r.y, r.width, &format!("┌{line}┐"), t.dim);
        put(buf, r.x, r.bottom() - 1, r.width, &format!("└{line}┘"), t.dim);
        for (i, y) in (0..self.items.len()).zip(r.y + 1..r.bottom() - 1) {
            let m = &self.items[i];
            put(buf, r.x, y, 1, "│", t.dim);
            put(buf, r.right() - 1, y, 1, "│", t.dim);
            if m.id.is_empty() {
                put(buf, r.x, y, r.width, &format!("├{line}┤"), t.dim);
                continue;
            }
            let on = self.selected == Some(i);
            let s = match (on, m.disabled) {
                (_, true) => t.dim,
                (true, _) => t.select,
                _ => t.body,
            };
            fill(buf, Rect::new(r.x + 1, y, r.width - 2, 1), " ", s);
            put(buf, r.x + 2, y, r.width - 4, &m.label, s);
            let w = m.hint.width() as u16;
            let hint = if on { t.select } else { t.dim };
            put(buf, (r.right() - 2).saturating_sub(w), y, w, &m.hint, hint);
        }
    }
}

struct Desktop {
    tx: SyncSender<Msg>,
    theme: Theme,
    /// Where windows live: the screen minus the taskbar.
    area: Rect,
    apps: Vec<Manifest>,
    /// Back to front: the last one is active.
    windows: Vec<Window>,
    procs: HashMap<usize, Running>,
    next_id: usize,
    menu: Option<usize>,
    /// The app that takes the place of the plain menu, if there is one.
    start: Option<Manifest>,
    popup: Option<Popup>,
    /// Where a menu asked for by an app opens.
    anchor: (u16, u16),
    icon: Option<usize>,
    drag: Option<Drag>,
    last_click: Option<(Instant, u16, u16)>,
    toasts: Vec<(Instant, String)>,
    quit_armed: Option<Instant>,
    quit: bool,
    /// The last text copied by an app.
    clipboard: String,
    /// It still has to be offered to the outer terminal.
    copied: bool,
}

fn menu_button_width() -> u16 {
    tr("Menu").width() as u16 + 2
}

fn fit(rect: Rect, area: Rect) -> Rect {
    let w = rect.width.max(MIN_W).min(area.width);
    let h = rect.height.max(MIN_H).min(area.height);
    Rect::new(rect.x.min(area.width - w), rect.y.min(area.height - h), w, h)
}

impl Desktop {
    fn new(tx: SyncSender<Msg>) -> Self {
        let (found, errors) = manifest::discover();
        let autostart: Vec<Manifest> = found.iter().filter(|m| m.autostart).cloned().collect();
        let start = found.iter().find(|m| m.menu).cloned();
        let apps = found.into_iter().filter(|m| !m.hidden && !m.menu).collect();
        let mut d = Desktop {
            tx,
            theme: Theme::detect(),
            area: Rect::ZERO,
            apps,
            windows: vec![],
            procs: HashMap::new(),
            next_id: 1,
            menu: None,
            start,
            popup: None,
            anchor: (0, 0),
            icon: None,
            drag: None,
            last_click: None,
            toasts: vec![],
            quit_armed: None,
            quit: false,
            clipboard: String::new(),
            copied: false,
        };
        for e in errors {
            d.toast(e);
        }
        if d.apps.is_empty() {
            d.toast(trf("No apps found in {path}", &[("path", &APPS_DIR)]));
        }
        for m in &autostart {
            d.spawn(m);
        }
        d
    }

    fn toast(&mut self, text: String) {
        self.toasts.push((Instant::now(), text));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn launch(&mut self, app: usize) {
        let m = self.apps[app].clone();
        self.open(&m);
    }

    /// Opens an app or, if there can be only one, brings it forward.
    fn open(&mut self, m: &Manifest) {
        let single = self.apps.iter().any(|a| a.single && a.exec == m.exec);
        let same = |w: &Window| self.procs.get(&w.id).is_some_and(|a| a.exec == m.exec);
        match self.windows.iter().position(same).filter(|_| single) {
            Some(i) => self.raise(i),
            None => self.spawn(m),
        }
    }

    fn spawn(&mut self, m: &Manifest) {
        match Proc::spawn(m, self.next_id, self.tx.clone()) {
            Ok(proc) => {
                let app = Running {
                    name: m.name.clone(),
                    exec: m.exec.clone(),
                    proc,
                    tray: vec![],
                    seen: false,
                };
                self.procs.insert(self.next_id, app);
                self.next_id += 1;
            }
            Err(e) => self.toast(trf(
                "Could not open {name}: {error}",
                &[("name", &m.name), ("error", &io_error(&e))],
            )),
        }
    }

    fn send(&self, id: usize, events: impl IntoIterator<Item = Event>) {
        if let Some(app) = self.procs.get(&id) {
            events.into_iter().for_each(|e| app.proc.send(e));
        }
    }

    fn index(&self, id: usize) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    /// Position of the active window.
    fn active(&self) -> Option<usize> {
        self.windows.iter().rposition(|w| !w.minimized)
    }

    fn raise(&mut self, i: usize) {
        let mut w = self.windows.remove(i);
        w.minimized = false;
        self.windows.push(w);
    }

    /// The window of the app that is the menu, while it is open.
    fn start_window(&self) -> Option<usize> {
        self.windows.iter().position(|w| w.frame == Frame::Menu && !w.minimized)
    }

    /// Hides the menu right away and lets its app end by itself.
    fn dismiss(&mut self, i: usize) {
        let w = &mut self.windows[i];
        (w.minimized, w.closing) = (true, Some(Instant::now()));
        let id = w.id;
        self.popup.take_if(|p| p.window == id);
        self.send(id, [Event::Close]);
    }

    /// Opens the menu or, if it is open, closes it.
    fn toggle_menu(&mut self) {
        let Some(m) = self.start.clone() else {
            self.menu = if self.menu.is_some() { None } else { Some(0) };
            return;
        };
        if let Some(i) = self.start_window() {
            return self.dismiss(i);
        }
        // Not twice, while the first one is on its way.
        let coming = |(id, a): (&usize, &Running)| a.exec == m.exec && self.index(*id).is_none();
        if !self.procs.iter().any(coming) {
            self.spawn(&m);
        }
    }

    fn close(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let id = w.id;
        if let Some(asked) = w.closing {
            if asked.elapsed() < INSIST {
                return;
            }
            if let Some(app) = self.procs.get_mut(&id) {
                app.proc.kill(); // the reader thread reports it as Gone
            }
        } else {
            w.closing = Some(Instant::now());
            self.send(id, [Event::Close]);
        }
    }

    /// Whether the window belongs to an app that lives on the taskbar.
    fn docked(&self, id: usize) -> bool {
        self.procs.get(&id).is_some_and(|app| !app.tray.is_empty())
    }

    /// A docked window just closes: its item on the taskbar brings it back.
    fn minimize(&mut self, i: usize) {
        if self.docked(self.windows[i].id) {
            self.close(i);
        } else {
            self.windows[i].minimized = true;
        }
    }

    fn toggle_max(&mut self, i: usize) {
        let (area, w) = (self.area, &mut self.windows[i]);
        w.rect = match w.restore.take() {
            Some(r) => fit(r, area),
            None => {
                w.restore = Some(w.rect);
                area
            }
        };
        let (id, evs) = (w.id, w.resized());
        self.send(id, evs);
    }

    fn try_quit(&mut self) {
        let armed = self.quit_armed.is_some_and(|t| t.elapsed() < TOAST);
        if self.windows.iter().all(|w| w.frame == Frame::Menu) || armed {
            self.quit = true;
        } else {
            self.quit_armed = Some(Instant::now());
            self.toast(tr("Some apps are still open. Repeat to quit anyway.").into());
        }
    }

    fn handle(&mut self, msg: Msg) {
        self.react(msg);
        // The menu goes away when something else takes its place.
        if let Some(i) = self.start_window().filter(|i| self.active() != Some(*i)) {
            self.dismiss(i);
        }
    }

    fn react(&mut self, msg: Msg) {
        match msg {
            Msg::Term(term::Event::Key(k)) if k.kind != KeyEventKind::Release => self.key(k),
            Msg::Term(term::Event::Mouse(m)) => self.mouse(m),
            Msg::Term(term::Event::Paste(s)) => {
                if let Some(i) = self.active() {
                    self.paste(i, &s);
                }
            }
            Msg::Term(_) => {}
            Msg::TermGone => self.quit = true,
            Msg::App(id, cmd) => self.command(id, cmd),
            Msg::BadApp(id, e) => {
                let name = self.procs.get(&id).map_or("App", |a| &a.name);
                self.toast(trf(
                    "{name} sent an invalid message: {error}",
                    &[("name", &name), ("error", &e)],
                ));
            }
            Msg::Gone(id) => {
                let window = self.index(id).map(|i| self.windows.remove(i));
                self.popup.take_if(|p| p.window == id);
                if let Some(Running { name, proc, seen, .. }) = self.procs.remove(&id) {
                    let closing = window.as_ref().is_some_and(|w| w.closing.is_some());
                    if (proc.finish() || !seen) && !closing {
                        self.toast(trf(
                            "{name} stopped with an error. See {path}",
                            &[("name", &name), ("path", &LOG_PATH)],
                        ));
                    }
                }
            }
        }
    }

    fn command(&mut self, id: usize, cmd: FromApp) {
        let (area, index) = (self.area, self.index(id));
        let Some(app) = self.procs.get_mut(&id) else { return };
        app.seen |= matches!(cmd, FromApp::Window { .. } | FromApp::Tray { .. });
        // Windows of taskbar apps open right above their items.
        let corner = |w: u16, h: u16| Rect::new(area.width.saturating_sub(w), area.height.saturating_sub(h), w, h);
        let docked = !app.tray.is_empty();
        match (cmd, index) {
            (FromApp::Tray { items }, _) => app.tray = items,
            (FromApp::Copy { text }, _) => (self.clipboard, self.copied) = (text, true),
            (FromApp::Paste, Some(i)) => self.paste_clipboard(i),
            (FromApp::Paste, None) => {}
            (FromApp::StayOpen, i) => {
                if let Some(i) = i {
                    self.windows[i].closing = None;
                }
            }
            (FromApp::CloseWindow, Some(i)) => {
                self.windows.remove(i);
            }
            (FromApp::CloseWindow, None) => {}
            (FromApp::Exit, _) => self.try_quit(),
            (
                FromApp::Window {
                    title, width, height, ..
                },
                Some(i),
            ) => {
                let w = &mut self.windows[i];
                w.title = title;
                if (width, height) != (0, 0) {
                    let to = if docked {
                        corner(width, height)
                    } else {
                        Rect {
                            width,
                            height,
                            ..w.rect
                        }
                    };
                    w.restore = None;
                    w.rect = fit(to, area);
                    let evs = w.resized();
                    self.send(id, evs);
                }
            }
            (
                FromApp::Window {
                    title,
                    width,
                    height,
                    frame,
                },
                None,
            ) => {
                let n = (self.windows.len() % 6) as u16;
                let rect = if frame == Frame::Menu {
                    Rect::new(0, area.height.saturating_sub(height), width, height)
                } else if docked {
                    corner(width, height)
                } else {
                    Rect::new(ICON_W + 3 + n * 4, 1 + n * 2, width, height)
                };
                let mut w = Window::new(id, title, fit(rect, self.area));
                w.frame = frame;
                self.send(id, w.resized());
                self.windows.push(w);
            }
            (FromApp::View { body }, Some(i)) => {
                self.windows[i].set_body(body);
                let evs = self.windows[i].canvas_sizes();
                self.send(id, evs);
            }
            (FromApp::View { .. }, None) => {
                let name = self.procs.get(&id).map_or("App", |a| &a.name);
                self.toast(trf("{name} sent content before opening its window", &[("name", &name)]));
            }
            (FromApp::Menu { items }, Some(i)) => {
                // Too late if the user has already gone to another window.
                if self.active() == Some(i) && self.menu.is_none() && !items.is_empty() {
                    self.popup = Some(Popup::new(id, items, self.anchor, area));
                }
            }
            (FromApp::Menu { .. }, None) => {}
            (FromApp::Launch { name, exec }, _) => {
                if !exec.is_empty() {
                    self.open(&Manifest::new(name, exec));
                }
            }
            (FromApp::Notify { text }, _) => self.toast(text),
            (FromApp::Quit, i) => {
                // The process ends by itself right after; Gone cleans up.
                if let Some(i) = i {
                    self.windows[i].closing = Some(Instant::now());
                    self.windows[i].minimized = true;
                }
            }
        }
    }

    fn paste(&mut self, i: usize, text: &str) {
        let evs = self.windows[i].paste(text);
        self.send(self.windows[i].id, evs);
    }

    fn paste_clipboard(&mut self, i: usize) {
        if self.clipboard.is_empty() {
            self.toast(tr("Nothing copied here yet. For text from other programs, paste with the terminal.").into());
        }
        let text = std::mem::take(&mut self.clipboard);
        self.paste(i, &text);
        self.clipboard = text;
    }

    fn popup_pick(&mut self, i: usize) {
        if let Some(p) = self.popup.take() {
            let id = p.items[i].id.clone();
            self.send(p.window, [Event::Button { id }]);
        }
    }

    fn key(&mut self, k: KeyEvent) {
        if let Some(name) = key_name(k) {
            if let Some(i) = self.apps.iter().position(|a| a.shortcut == name) {
                (self.menu, self.popup) = (None, None);
                return self.launch(i);
            }
        }
        if let Some(p) = &mut self.popup {
            match k.code {
                KeyCode::Up => p.step(true),
                KeyCode::Down => p.step(false),
                KeyCode::Enter => {
                    if let Some(i) = p.selected {
                        self.popup_pick(i);
                    }
                }
                _ => self.popup = None,
            }
            return;
        }
        if let Some(sel) = self.menu {
            let last = self.apps.len(); // the last entry is "Quit"
            match k.code {
                KeyCode::Up => self.menu = Some(sel.checked_sub(1).unwrap_or(last)),
                KeyCode::Down => self.menu = Some(if sel == last { 0 } else { sel + 1 }),
                KeyCode::Enter => self.menu_pick(sel),
                KeyCode::Esc | KeyCode::F(10 | 12) => self.menu = None,
                // With the menu open, shortcuts work even from a terminal.
                _ if self.is_shortcut(k) => {
                    self.menu = None;
                    self.shortcut(k);
                }
                _ => {}
            }
            return;
        }
        if k.code == KeyCode::F(12) {
            return self.toggle_menu();
        }
        if let Some(i) = self.start_window() {
            // With the menu open, shortcuts are for the window below it.
            if self.is_shortcut(k) {
                if k.code == KeyCode::F(10) {
                    return self.toggle_menu();
                }
                self.dismiss(i);
                self.shortcut(k);
                return;
            }
        }
        let Some(i) = self.active() else {
            self.shortcut(k);
            return;
        };
        self.anchor = self.windows[i].focus_point();
        let paste = key_name(k).is_some_and(|k| k == "Ctrl+v");
        if paste && self.windows[i].takes_text() {
            self.paste_clipboard(i);
        } else if self.windows[i].grabs() || !self.shortcut(k) {
            let evs = self.windows[i].key(k);
            self.send(self.windows[i].id, evs);
        }
    }

    fn is_shortcut(&self, k: KeyEvent) -> bool {
        let (ctrl, shift) = (KeyModifiers::CONTROL, KeyModifiers::SHIFT);
        match k.code {
            KeyCode::F(10) => !k.modifiers.contains(shift),
            KeyCode::F(6) => true,
            KeyCode::Char('q' | 'w') => k.modifiers.contains(ctrl),
            _ => false,
        }
    }

    /// Desktop shortcuts. `true` if the key was one of them.
    fn shortcut(&mut self, k: KeyEvent) -> bool {
        if !self.is_shortcut(k) {
            return false;
        }
        match k.code {
            KeyCode::F(10) => self.toggle_menu(),
            KeyCode::Char('q') => self.try_quit(),
            KeyCode::F(6) => {
                if let Some(i) = self.windows.iter().position(|w| !w.minimized) {
                    self.raise(i);
                }
            }
            _ => {
                if let Some(i) = self.active() {
                    self.close(i);
                }
            }
        }
        true
    }

    fn menu_pick(&mut self, i: usize) {
        self.menu = None;
        if i < self.apps.len() {
            self.launch(i);
        } else {
            self.try_quit();
        }
    }

    fn menu_rect(&self) -> Rect {
        let w = self
            .apps
            .iter()
            .map(|a| a.name.width())
            .max()
            .unwrap_or(0)
            .clamp(14, 40) as u16
            + 6;
        let h = (self.apps.len() as u16 + 2).min(self.area.height);
        Rect::new(0, self.area.height - h, w.min(self.area.width), h)
    }

    /// Menu entry at this position: apps, a divider and "Quit".
    fn menu_at(&self, x: u16, y: u16) -> Option<usize> {
        let r = self.menu_rect();
        let row = r.contains((x, y).into()).then(|| (y - r.y) as usize)?;
        match row {
            n if n < self.apps.len() => Some(n),
            n if n == self.apps.len() + 1 => Some(self.apps.len()),
            _ => None,
        }
    }

    /// Taskbar buttons, in the order windows were opened.
    fn bar_slots(&self) -> Vec<(usize, Rect)> {
        let mut ids: Vec<usize> = self
            .windows
            .iter()
            .filter(|w| w.frame == Frame::Normal)
            .map(|w| w.id)
            .filter(|id| !self.docked(*id))
            .collect();
        ids.sort_unstable();
        let from = menu_button_width() + 1;
        let end = self
            .tray_slots()
            .last()
            .map_or(self.area.width.saturating_sub(7), |(.., r)| r.x);
        let room = end.saturating_sub(from + 1);
        let w = (room / (ids.len().max(1) as u16)).min(20);
        if w < 4 {
            return vec![];
        }
        let slot = |(n, id)| (id, Rect::new(from + n as u16 * w, self.area.height, w - 1, 1));
        ids.into_iter().enumerate().map(slot).collect()
    }

    /// Taskbar items of the apps, from right to left. What does not fit is left out.
    fn tray_slots(&self) -> Vec<(usize, &TrayItem, Rect)> {
        let mut ids: Vec<&usize> = self.procs.keys().collect();
        ids.sort_unstable();
        let items = ids
            .into_iter()
            .flat_map(|id| self.procs[id].tray.iter().map(|t| (*id, t)));
        let mut x = self.area.width.saturating_sub(7);
        let limit = self.area.width / 3;
        let mut out = vec![];
        for (id, item) in items.collect::<Vec<_>>().into_iter().rev() {
            let w = item.text.width() as u16 + 2;
            if x < limit + w {
                break;
            }
            x -= w;
            out.push((id, item, Rect::new(x, self.area.height, w, 1)));
        }
        out
    }

    /// Reports a click or wheel on a taskbar item. `false` if there is none here.
    fn tray(&mut self, x: u16, y: u16, action: MouseAction) -> bool {
        let hit = self.tray_slots().into_iter().find(|(.., r)| r.contains((x, y).into()));
        let Some((id, item, _)) = hit else { return false };
        let event = Event::Tray {
            id: item.id.clone(),
            action,
        };
        match self.index(id) {
            // Its window is open behind another one: just bring it forward.
            Some(i) if action == MouseAction::Down && self.active() != Some(i) => self.raise(i),
            _ => self.send(id, [event]),
        }
        true
    }

    fn icon_rect(&self, i: usize) -> Rect {
        let rows = (self.area.height.saturating_sub(1) / 3).max(1) as usize;
        Rect::new(1 + (i / rows) as u16 * ICON_W, 1 + (i % rows) as u16 * 3, ICON_W - 1, 2)
    }

    fn mouse(&mut self, m: MouseEvent) {
        let (x, y) = (m.column, m.row);
        let top = self
            .windows
            .iter()
            .rposition(|w| !w.minimized && w.part_at(x, y).is_some());
        if matches!(m.kind, MouseEventKind::Down(_)) {
            if let Some(p) = &self.popup {
                if let Some(i) = p.at(x, y) {
                    return self.popup_pick(i);
                }
                if p.rect.contains((x, y).into()) {
                    return;
                }
                // Outside, the click closes the menu and does its own job.
                self.popup = None;
            }
            self.anchor = (x, y + 1);
            if let Some(i) = self.start_window().filter(|i| top != Some(*i)) {
                self.dismiss(i);
                if y == self.area.height && x < menu_button_width() {
                    return;
                }
            }
        }
        match m.kind {
            MouseEventKind::Moved if self.popup.is_some() => {
                if let Some(p) = &mut self.popup {
                    p.selected = p.at(x, y).or(p.selected);
                }
            }
            MouseEventKind::Moved if self.menu.is_some() => {
                if let Some(i) = self.menu_at(x, y) {
                    self.menu = Some(i);
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = m.kind == MouseEventKind::ScrollDown;
                let action = if down {
                    MouseAction::WheelDown
                } else {
                    MouseAction::WheelUp
                };
                if self.tray(x, y, action) {
                    return;
                }
                let Some(i) = top else { return };
                let w = &mut self.windows[i];
                w.wheel(x, y, down);
                if let Some(c) = w.canvas_at(x, y) {
                    self.canvas(i, c, action, MouseButton::Left, x, y);
                }
            }
            MouseEventKind::Up(b) => match self.drag.take() {
                Some(Drag::Resize(id)) => {
                    if let Some(i) = self.index(id) {
                        let evs = self.windows[i].resized();
                        self.send(id, evs);
                    }
                }
                Some(Drag::Canvas(id, c)) => {
                    if let Some(i) = self.index(id) {
                        self.canvas(i, c, MouseAction::Up, b, x, y);
                    }
                }
                _ => {}
            },
            MouseEventKind::Drag(b) => match self.drag {
                Some(Drag::Canvas(id, c)) => {
                    if let Some(i) = self.index(id) {
                        self.canvas(i, c, MouseAction::Drag, b, x, y);
                    }
                }
                _ => self.dragging(x, y),
            },
            MouseEventKind::Down(b @ (MouseButton::Right | MouseButton::Middle)) if self.menu.is_none() => {
                let Some(i) = top else { return };
                self.raise(i);
                let i = self.windows.len() - 1;
                if let Some(c) = self.windows[i].canvas_at(x, y) {
                    self.canvas(i, c, MouseAction::Down, b, x, y);
                } else if b == MouseButton::Right {
                    let evs = self.windows[i].context(x, y);
                    self.send(self.windows[i].id, evs);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let same = |&(t, cx, cy): &(Instant, u16, u16)| t.elapsed() < DOUBLE_CLICK && (cx, cy) == (x, y);
                let double = self.last_click.as_ref().is_some_and(same);
                self.last_click = (!double).then_some((now, x, y));
                self.press(x, y, top, double, m.modifiers);
            }
            _ => {}
        }
    }

    /// Forwards the mouse to a canvas.
    fn canvas(&mut self, i: usize, c: usize, action: MouseAction, b: MouseButton, x: u16, y: u16) {
        let b = match b {
            MouseButton::Left => tiriva_kit::MouseButton::Left,
            MouseButton::Middle => tiriva_kit::MouseButton::Middle,
            MouseButton::Right => tiriva_kit::MouseButton::Right,
        };
        let w = &mut self.windows[i];
        if action == MouseAction::Down {
            self.drag = Some(Drag::Canvas(w.id, c));
        }
        let (id, ev) = (w.id, w.canvas_mouse(c, action, b, x, y));
        self.send(id, ev);
    }

    fn dragging(&mut self, x: u16, y: u16) {
        let area = self.area;
        let id = match self.drag {
            Some(Drag::Move(id, ..) | Drag::Resize(id) | Drag::Scroll(id, _)) => id,
            Some(Drag::Canvas(..)) | None => return,
        };
        let Some(i) = self.index(id) else { return };
        let w = &mut self.windows[i];
        match self.drag {
            Some(Drag::Move(_, dx, dy)) => {
                if let Some(old) = w.restore.take() {
                    w.rect = old; // dragging a maximized window restores it
                }
                let to = Rect {
                    x: x.saturating_sub(dx),
                    y: y.saturating_sub(dy),
                    ..w.rect
                };
                w.rect = fit(to, area);
            }
            Some(Drag::Resize(_)) => {
                let (r, x, y) = (w.rect, x.min(area.right() - 1), y.min(area.bottom() - 1));
                w.restore = None;
                w.rect.width = (x + 1).saturating_sub(r.x).max(MIN_W.min(area.width - r.x));
                w.rect.height = (y + 1).saturating_sub(r.y).max(MIN_H.min(area.height - r.y));
            }
            Some(Drag::Scroll(_, widget)) => w.drag_scroll(widget, y),
            _ => {}
        }
    }

    fn press(&mut self, x: u16, y: u16, top: Option<usize>, double: bool, modifiers: KeyModifiers) {
        if self.menu.is_some() {
            let on_button = y == self.area.height && x < menu_button_width();
            match self.menu_at(x, y) {
                Some(i) => return self.menu_pick(i),
                None if self.menu_rect().contains((x, y).into()) => return,
                None => self.menu = None,
            }
            if on_button {
                return;
            }
        }
        if y >= self.area.height {
            if x < menu_button_width() {
                self.toggle_menu();
            } else if let Some((id, _)) = self.bar_slots().into_iter().find(|(_, r)| r.contains((x, y).into())) {
                let i = self.index(id).unwrap();
                if self.active() == Some(i) {
                    self.minimize(i);
                } else {
                    self.raise(i);
                }
            } else {
                self.tray(x, y, MouseAction::Down);
            }
            return;
        }
        let Some(i) = top else {
            self.icon = (0..self.apps.len()).find(|i| self.icon_rect(*i).contains((x, y).into()));
            if let (Some(i), true) = (self.icon, double) {
                self.launch(i);
            }
            return;
        };
        self.icon = None;
        self.raise(i);
        let i = self.windows.len() - 1;
        let w = &mut self.windows[i];
        let id = w.id;
        match w.part_at(x, y).unwrap() {
            Part::Close => self.close(i),
            Part::Minimize => self.minimize(i),
            Part::Maximize => self.toggle_max(i),
            Part::Title if double => self.toggle_max(i),
            // When the drag restores the window, the pointer stays on the title.
            Part::Title => {
                let width = w.restore.map_or(w.rect.width, |r| r.width);
                self.drag = Some(Drag::Move(
                    id,
                    (x - w.rect.x).min(width.saturating_sub(10)),
                    y - w.rect.y,
                ));
            }
            Part::Corner => self.drag = Some(Drag::Resize(id)),
            Part::Body => {
                if let Some(c) = w.canvas_at(x, y) {
                    return self.canvas(i, c, MouseAction::Down, MouseButton::Left, x, y);
                }
                if let Some(widget) = w.scrollbar_at(x, y) {
                    self.drag = Some(Drag::Scroll(id, widget));
                }
                let evs = w.click(x, y, double, modifiers);
                self.send(id, evs);
            }
        }
    }

    fn set_screen(&mut self, screen: Rect) {
        let area = Rect::new(0, 0, screen.width, screen.height.saturating_sub(1));
        if area == self.area {
            return;
        }
        self.area = area;
        self.popup = None;
        for w in &mut self.windows {
            w.rect = if w.restore.is_some() {
                area
            } else if w.frame == Frame::Menu {
                let y = area.height.saturating_sub(w.rect.height);
                fit(Rect { y, ..w.rect }, area)
            } else {
                fit(w.rect, area)
            };
        }
        for i in 0..self.windows.len() {
            let (id, evs) = (self.windows[i].id, self.windows[i].resized());
            self.send(id, evs);
        }
    }

    fn draw(&mut self, buf: &mut Buffer) -> Option<(u16, u16)> {
        let area = self.area;
        if area.width < MIN_W || area.height < MIN_H {
            put(buf, 0, 0, buf.area.width, tr("Screen too small"), self.theme.toast);
            return None;
        }
        fill(buf, area, "░", self.theme.desk);
        for (i, app) in self.apps.iter().enumerate() {
            let (r, t) = (self.icon_rect(i), &self.theme);
            let on = self.icon == Some(i);
            let tile = Rect::new(r.x + (r.width - 5) / 2, r.y, 5, 1);
            fill(buf, tile, " ", if on { t.icon_on } else { t.icon });
            let glyph = if app.icon.is_empty() { "■" } else { &app.icon };
            put(buf, tile.x + 2, r.y, 2, glyph, if on { t.icon_on } else { t.icon });
            let w = (app.name.width() as u16).min(r.width);
            put(
                buf,
                r.x + (r.width - w) / 2,
                r.y + 1,
                w,
                &app.name,
                if on { t.icon_on } else { t.label },
            );
        }
        let active = self.active();
        let mut cursor = None;
        for (i, w) in self.windows.iter_mut().enumerate().filter(|(_, w)| !w.minimized) {
            cursor = w.draw(buf, &self.theme, active == Some(i));
        }
        self.draw_bar(buf, active.map(|i| self.windows[i].id));
        if let Some(sel) = self.menu {
            self.draw_menu(buf, sel);
            cursor = None;
        }
        if let Some(p) = &self.popup {
            p.draw(buf, &self.theme);
            cursor = None;
        }
        for (n, (_, text)) in self.toasts.iter().enumerate() {
            let w = (text.width() as u16 + 2).min(area.width);
            let r = Rect::new(area.width - w, n as u16, w, 1);
            fill(buf, r, " ", self.theme.toast);
            put(buf, r.x + 1, r.y, w - 2, text, self.theme.toast);
        }
        cursor
    }

    fn draw_bar(&self, buf: &mut Buffer, active: Option<usize>) {
        let (t, y) = (&self.theme, self.area.height);
        fill(buf, Rect::new(0, y, self.area.width, 1), " ", t.bar);
        put(
            buf,
            0,
            y,
            menu_button_width(),
            &format!(" {} ", tr("Menu")),
            if self.menu.is_some() || self.start_window().is_some() {
                t.bar_on
            } else {
                t.button
            },
        );
        for (id, r) in self.bar_slots() {
            let w = &self.windows[self.index(id).unwrap()];
            let s = if active == Some(id) { t.bar_on } else { t.button };
            fill(buf, r, " ", s);
            put(buf, r.x + 1, y, r.width.saturating_sub(2), &w.title, s);
        }
        for (_, item, r) in self.tray_slots() {
            let s = match item.style {
                Style::Normal | Style::Strong => t.bar,
                Style::Dim => t.bar_dim,
                Style::Error => t.bar_alert,
            };
            fill(buf, r, " ", s);
            put(buf, r.x + 1, y, r.width - 2, &item.text, s);
        }
        let clock = chrono::Local::now().format("%H:%M").to_string();
        put(buf, self.area.width - 6, y, 5, &clock, t.bar);
    }

    fn draw_menu(&self, buf: &mut Buffer, sel: usize) {
        let (t, r) = (&self.theme, self.menu_rect());
        fill(buf, r, " ", t.body);
        put(buf, r.x, r.bottom() - 2, r.width, &"─".repeat(r.width as usize), t.dim);
        let entries = self
            .apps
            .iter()
            .map(|a| (a.icon.as_str(), a.name.as_str()))
            .chain([("", tr("Quit"))]);
        for (i, (icon, name)) in entries.enumerate() {
            let y = r.y + i as u16 + (i == self.apps.len()) as u16;
            if y >= r.bottom() {
                break;
            }
            let s = if i == sel { t.select } else { t.body };
            fill(buf, Rect::new(r.x, y, r.width, 1), " ", s);
            put(buf, r.x + 1, y, 2, icon, s);
            put(buf, r.x + 4, y, r.width - 5, name, s);
        }
    }

    /// How long to sleep until something changes by itself (clock or notices).
    fn nap(&self) -> Duration {
        let ms = chrono::Local::now().timestamp_millis().rem_euclid(60_000) as u64;
        let minute = Duration::from_millis(60_000 - ms);
        let toast = self.toasts.iter().map(|(t, _)| TOAST.saturating_sub(t.elapsed())).min();
        toast.map_or(minute, |d| d.min(minute))
    }
}

/// The `language` in `~/.config/tiriva/config.json`, if any.
fn configured_language() -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Config {
        language: Option<String>,
    }
    let path = tiriva_kit::paths::config().join("tiriva/config.json");
    let raw = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str::<Config>(&raw) {
        Ok(c) => c.language,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            None
        }
    }
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        for i in 0..4 {
            let digit = DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char;
            out.push(if i > c.len() { '=' } else { digit });
        }
    }
    out
}

/// Asks the outer terminal to put text on the clipboard of the system (OSC 52).
/// Those that do not know how to just ignore it.
fn offer(text: &str) {
    const MAX: usize = 1 << 20;
    if text.len() <= MAX {
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
        let _ = out.flush();
    }
}

fn restore_terminal() {
    let _ = execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
}

fn main() -> std::io::Result<()> {
    let forced = std::env::var("TIRIVA_LANG").is_ok_and(|v| !v.is_empty());
    let language = if forced { None } else { configured_language() };
    i18n::init_as(&language.unwrap_or_else(i18n::detect), "desktop", LOCALES);
    let notice = match console::start() {
        console::Start::Here(notice) => notice,
        console::Start::Done => return Ok(()),
    };
    let mut terminal = ratatui::init();
    execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        hook(info);
    }));

    // Bounded queue: an app that talks too much waits instead of filling memory.
    let (tx, rx) = sync_channel(256);
    let mut desk = Desktop::new(tx.clone());
    if let Some(notice) = notice {
        desk.toast(notice.into());
    }
    std::thread::spawn(move || {
        while let Ok(ev) = term::read() {
            // Moving without a button only matters to the menu; the loop filters it.
            if tx.send(Msg::Term(ev)).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::TermGone);
    });

    let mut result = Ok(());
    let mut dirty = true;
    while !desk.quit {
        if dirty {
            let drawn = terminal.draw(|f| {
                desk.set_screen(f.area());
                if let Some(pos) = desk.draw(f.buffer_mut()) {
                    f.set_cursor_position(pos);
                }
            });
            if let Err(e) = drawn {
                result = Err(e);
                break;
            }
        }
        dirty = true;
        match rx.recv_timeout(desk.nap()) {
            Ok(first) => {
                dirty = false;
                // Batch what has already arrived, without putting off drawing forever.
                let until = Instant::now() + Duration::from_millis(10);
                let more = std::iter::from_fn(|| {
                    if Instant::now() < until {
                        rx.try_recv().ok()
                    } else {
                        None
                    }
                });
                for msg in std::iter::once(first).chain(more) {
                    let idle = matches!(&msg, Msg::Term(term::Event::Mouse(m)) if m.kind == MouseEventKind::Moved);
                    dirty |= !idle || desk.menu.is_some() || desk.popup.is_some();
                    desk.handle(msg);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if std::mem::take(&mut desk.copied) {
            offer(&desk.clipboard);
        }
        desk.toasts.retain(|(t, _)| t.elapsed() < TOAST);
    }
    restore_terminal();
    // Apps see stdin close and exit; stuck ones are killed.
    for (_, app) in desk.procs.drain() {
        app.proc.finish();
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_with_every_ending() {
        for (text, want) in [
            ("", ""),
            ("a", "YQ=="),
            ("ab", "YWI="),
            ("abc", "YWJj"),
            ("ção", "w6fDo28="),
        ] {
            assert_eq!(super::base64(text.as_bytes()), want);
        }
    }

    #[test]
    fn translations_are_complete() {
        let sources = [
            include_str!("main.rs"),
            include_str!("apps.rs"),
            include_str!("console.rs"),
            include_str!("window.rs"),
        ];
        assert_eq!(tiriva_kit::i18n::audit(&sources, super::LOCALES), Vec::<String>::new());
    }
}
