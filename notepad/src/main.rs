//! Notepad: a plain text editor. `tiriva-notepad FILE` opens a file.

mod file;
mod page;
mod picker;
mod text;

use file::{Format, Stamp};
use page::{Page, Row};
use picker::Picker;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use text::{Move, Pos, Text};
use tiriva_kit::i18n::{self, tr, trf};
use tiriva_kit::{buttons, canvas, input, io_error, paths, row, styled};
use tiriva_kit::{App, Color, Event, Handle, Look, MenuItem, MouseAction, MouseButton, Span, Style, Widget};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const WHEEL: usize = 3;

/// What to do once the text is safe.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    New,
    Open,
    Quit,
}

enum Question {
    /// There are changes that were not saved.
    Unsaved(Next),
    /// The name chosen is taken.
    Replace(PathBuf),
    /// Someone else changed the file.
    Changed(PathBuf),
}

enum Mode {
    Edit,
    Find,
    Pick(Picker),
    Ask(Question),
}

enum Drag {
    Text,
    Scrollbar,
}

struct Notepad {
    handle: Option<Handle>,
    text: Text,
    page: Page,
    path: Option<PathBuf>,
    format: Format,
    stamp: Option<Stamp>,
    mode: Mode,
    /// Waiting for the text to be saved.
    next: Option<Next>,
    status: Result<String, String>,
    find: String,
    drag: Option<Drag>,
    last_click: Option<(Instant, u16, u16)>,
}

impl Notepad {
    fn new(path: Option<PathBuf>) -> Self {
        let mut n = Notepad {
            handle: None,
            text: Text::new(""),
            page: Page::default(),
            path: None,
            format: Format::default(),
            stamp: None,
            mode: Mode::Edit,
            next: None,
            status: Ok(String::new()),
            find: String::new(),
            drag: None,
            last_click: None,
        };
        match path {
            // A name that does not exist yet is a file to be created.
            Some(p) if !p.exists() => n.path = Some(p),
            Some(p) => n.open(p),
            None => {}
        }
        n
    }

    fn name(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name());
        name.map_or(tr("Untitled").into(), |n| n.to_string_lossy().into_owned())
    }

    fn open(&mut self, path: PathBuf) {
        let stamp = file::stamp(&path);
        match file::load(&path) {
            Ok((text, format)) => {
                self.text = Text::new(&text);
                (self.path, self.format, self.stamp) = (Some(path), format, stamp);
                self.status = Ok(String::new());
                self.page.go_to(&self.text, 0);
            }
            Err(e) => {
                let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                let args: i18n::Args = &[("name", &name), ("error", &io_error(&e))];
                self.status = Err(trf("Could not open {name}: {error}", args));
            }
        }
    }

    /// Does something that leaves this text behind, asking first if it has to.
    fn leave(&mut self, next: Next) {
        if self.text.changed() {
            self.mode = Mode::Ask(Question::Unsaved(next));
        } else {
            self.go_on(next);
        }
    }

    fn go_on(&mut self, next: Next) {
        self.mode = Mode::Edit;
        match next {
            Next::New => {
                self.text = Text::new("");
                (self.path, self.format, self.stamp) = (None, Format::default(), None);
                self.status = Ok(String::new());
            }
            Next::Open => self.mode = Mode::Pick(Picker::new(false, self.folder(), "")),
            Next::Quit => {
                if let Some(h) = &self.handle {
                    h.quit();
                }
            }
        }
    }

    fn folder(&self) -> PathBuf {
        let folder = self.path.as_deref().and_then(Path::parent);
        folder
            .filter(|p| p.is_dir())
            .map_or_else(paths::home, Path::to_path_buf)
    }

    fn save(&mut self) {
        let Some(path) = self.path.clone() else {
            return self.save_as();
        };
        let now = file::stamp(&path);
        if now.is_some() && now != self.stamp {
            self.mode = Mode::Ask(Question::Changed(path));
        } else {
            self.write(path);
        }
    }

    fn save_as(&mut self) {
        let name = match &self.path {
            Some(_) => self.name(),
            None => tr("untitled.txt").into(),
        };
        self.mode = Mode::Pick(Picker::new(true, self.folder(), &name));
    }

    fn write(&mut self, path: PathBuf) {
        self.mode = Mode::Edit;
        let next = self.next.take();
        match file::save(&path, &self.text.contents(), self.format) {
            Ok(format) => {
                self.format = format;
                self.stamp = file::stamp(&path);
                self.path = Some(path);
                self.text.mark_saved();
                self.status = Ok(tr("Saved").into());
                if let Some(next) = next {
                    self.go_on(next);
                }
            }
            Err(e) => self.status = Err(trf("Could not save: {error}", &[("error", &io_error(&e))])),
        }
    }

    fn picked(&mut self, path: PathBuf) {
        let Mode::Pick(p) = &self.mode else { return };
        if !p.saving {
            self.mode = Mode::Edit;
            self.open(path);
        } else if path.exists() && Some(&path) != self.path.as_ref() {
            self.mode = Mode::Ask(Question::Replace(path));
        } else {
            self.path = Some(path);
            self.save();
        }
    }

    fn cancel(&mut self) {
        (self.mode, self.next) = (Mode::Edit, None);
    }

    fn copy(&self) -> bool {
        let (Some(h), Some(s)) = (&self.handle, self.text.selected()) else {
            return false;
        };
        h.copy(s);
        true
    }

    fn insert(&mut self, s: &str) {
        self.text.insert(s);
        self.changed();
    }

    /// After every change of the text or of the cursor.
    fn changed(&mut self) {
        self.status = Ok(String::new());
        self.page.follow(&self.text);
    }

    fn search(&mut self, back: bool) {
        let (from, to) = self.text.selection().unwrap_or((self.text.cursor, self.text.cursor));
        let found = self.text.find(&self.find, if back { from } else { to }, back);
        self.changed();
        if !found && !self.find.is_empty() {
            self.status = Err(tr("Not found").into());
        }
    }

    fn action(&mut self, id: &str) {
        match id {
            "menu_file" | "menu_edit" => self.menu(id),
            "new" => self.leave(Next::New),
            "open" => self.leave(Next::Open),
            "quit" => self.leave(Next::Quit),
            "save" => self.save(),
            "save_as" => self.save_as(),
            "undo" => {
                self.text.undo();
                self.changed();
            }
            "redo" => {
                self.text.redo();
                self.changed();
            }
            "cut" => {
                if self.copy() {
                    self.insert("");
                }
            }
            "copy" => {
                self.copy();
            }
            "paste" => {
                if let Some(h) = &self.handle {
                    h.paste();
                }
            }
            "select_all" => self.text.select_all(),
            "find" => {
                // Looks for the word that is selected, if it is just one line.
                if let Some(s) = self.text.selected().filter(|s| !s.contains('\n')) {
                    self.find = s;
                }
                self.mode = Mode::Find;
            }
            "next" | "previous" if self.find.is_empty() => self.mode = Mode::Find,
            "next" => self.search(false),
            "previous" => self.search(true),
            "pick" => {
                if let Mode::Pick(p) = &mut self.mode {
                    if let Some(path) = p.submit() {
                        self.picked(path);
                    }
                }
            }
            "cancel" => self.cancel(),
            "yes" | "no" => {
                if let Mode::Ask(q) = std::mem::replace(&mut self.mode, Mode::Edit) {
                    match q {
                        Question::Unsaved(next) if id == "yes" => {
                            self.next = Some(next);
                            self.save();
                        }
                        Question::Unsaved(next) => self.go_on(next),
                        Question::Replace(path) | Question::Changed(path) => self.write(path),
                    }
                }
            }
            _ => {}
        }
    }

    fn menu(&self, id: &str) {
        let line = MenuItem::divider;
        let items = if id == "menu_file" {
            vec![
                MenuItem::new("new", tr("New"), "Ctrl+N"),
                MenuItem::new("open", tr("Open…"), "Ctrl+O"),
                line(),
                MenuItem::new("save", tr("Save"), "Ctrl+S"),
                MenuItem::new("save_as", tr("Save as…"), ""),
                line(),
                MenuItem::new("quit", tr("Close"), "Ctrl+W"),
            ]
        } else {
            let some = self.text.selection().is_some();
            vec![
                MenuItem::new("undo", tr("Undo"), "Ctrl+Z").enabled(self.text.can_undo()),
                MenuItem::new("redo", tr("Redo"), "Ctrl+Y").enabled(self.text.can_redo()),
                line(),
                MenuItem::new("cut", tr("Cut"), "Ctrl+X").enabled(some),
                MenuItem::new("copy", tr("Copy"), "Ctrl+C").enabled(some),
                MenuItem::new("paste", tr("Paste"), "Ctrl+V"),
                MenuItem::new("select_all", tr("Select all"), "Ctrl+A"),
                line(),
                MenuItem::new("find", tr("Find…"), "Ctrl+F"),
                MenuItem::new("next", tr("Find next"), "F3"),
            ]
        };
        if let Some(h) = &self.handle {
            h.menu(items);
        }
    }

    fn key(&mut self, name: &str) {
        match name {
            "Esc" => return self.cancel(),
            "Ctrl+n" => return self.action("new"),
            "Ctrl+o" => return self.action("open"),
            "Ctrl+s" => return self.action("save"),
            "Ctrl+z" => return self.action("undo"),
            "Ctrl+y" => return self.action("redo"),
            "Ctrl+x" => return self.action("cut"),
            "Ctrl+c" => return self.action("copy"),
            "Ctrl+a" => return self.action("select_all"),
            "Ctrl+f" => return self.action("find"),
            "F3" => return self.action("next"),
            "Shift+F3" => return self.action("previous"),
            "Shift+F10" => return self.menu("menu_edit"),
            _ => {}
        }
        let plain = name.replacen("Shift+", "", 1);
        let (extend, plain) = (plain != name, plain.as_str());
        let page = self.page.height.saturating_sub(1).max(1);
        match plain {
            "Left" => self.text.go_by(Move::Left, extend),
            "Right" => self.text.go_by(Move::Right, extend),
            "Ctrl+Left" => self.text.go_by(Move::WordLeft, extend),
            "Ctrl+Right" => self.text.go_by(Move::WordRight, extend),
            "Ctrl+Home" => self.text.go_by(Move::Start, extend),
            "Ctrl+End" => self.text.go_by(Move::End, extend),
            "Home" | "End" => self.text.go(self.page.edge(&self.text, plain == "End"), extend),
            "Up" | "Down" => self.page.move_rows(&mut self.text, plain == "Down", 1, extend),
            "PageUp" | "PageDown" => self.page.move_rows(&mut self.text, plain == "PageDown", page, extend),
            "Enter" => self.text.insert("\n"),
            "Tab" if !extend => self.text.insert("\t"),
            "Space" => self.text.insert(" "),
            "Backspace" => self.text.erase(Move::Left),
            "Delete" => self.text.erase(Move::Right),
            "Ctrl+Backspace" => self.text.erase(Move::WordLeft),
            "Ctrl+Delete" => self.text.erase(Move::WordRight),
            c if c.chars().nth(1).is_none() => self.text.insert(c),
            _ => return,
        }
        self.changed();
    }

    fn mouse(&mut self, action: MouseAction, button: MouseButton, x: u16, y: u16) {
        let bar = x as usize >= self.page.width;
        match (action, button) {
            (MouseAction::WheelUp, _) => self.page.scroll(&self.text, false, WHEEL),
            (MouseAction::WheelDown, _) => self.page.scroll(&self.text, true, WHEEL),
            (MouseAction::Up, _) => self.drag = None,
            (MouseAction::Down, MouseButton::Left) if bar => {
                self.drag = Some(Drag::Scrollbar);
                self.scroll_to(y);
            }
            (MouseAction::Down, MouseButton::Left) => {
                let same = |(t, cx, cy): &(Instant, u16, u16)| t.elapsed() < DOUBLE_CLICK && (*cx, *cy) == (x, y);
                let place = self.page.place(&self.text, x, y);
                if self.last_click.as_ref().is_some_and(same) {
                    self.text.select_word(place);
                    self.last_click = None;
                } else {
                    self.text.go(place, false);
                    self.last_click = Some((Instant::now(), x, y));
                    self.drag = Some(Drag::Text);
                }
            }
            (MouseAction::Drag, MouseButton::Left) => match self.drag {
                Some(Drag::Scrollbar) => self.scroll_to(y),
                Some(Drag::Text) => self.text.go(self.page.place(&self.text, x, y), true),
                None => {}
            },
            (MouseAction::Down, MouseButton::Right) if !bar => {
                let place = self.page.place(&self.text, x, y);
                let inside = |(from, to): (Pos, Pos)| (from..to).contains(&place);
                if !self.text.selection().is_some_and(inside) {
                    self.text.go(place, false);
                }
                self.menu("menu_edit");
            }
            _ => {}
        }
    }

    fn scroll_to(&mut self, y: u16) {
        let last = self.page.height.saturating_sub(1).max(1);
        self.page.go_to(&self.text, y as usize * 1000 / last);
    }

    /// A row of the window, with the selection in reverse.
    fn draw(&self, r: &Row) -> Vec<Span> {
        let selected = self.text.selection();
        let is_on = |at| selected.is_some_and(|(a, b)| (a..b).contains(&Pos { line: r.line, at }));
        let line = &self.text.lines[r.line];
        let mut spans: Vec<Span> = vec![];
        let mut add = |s: &str, on: bool| match spans.last_mut() {
            Some(last) if last.look.reverse == on => last.text.push_str(s),
            _ => spans.push(Span {
                text: s.into(),
                look: Look {
                    reverse: on,
                    ..Look::default()
                },
            }),
        };
        let mut column = 0;
        for (i, c) in line[r.from..r.to].char_indices() {
            let width = page::cell(c, column);
            if column + width > self.page.width {
                break;
            }
            let on = is_on(r.from + i);
            match c {
                '\t' => add(&" ".repeat(width), on),
                c if c.is_control() => add("·", on),
                c => add(c.encode_utf8(&mut [0; 4]), on),
            }
            column += width;
        }
        // The end of the line is also part of the selection.
        if !r.wrapped && column < self.page.width && is_on(line.len()) {
            add(" ", true);
        }
        spans
    }

    fn editor(&self) -> Widget {
        let rows = self.page.rows(&self.text);
        let mut out: Vec<Vec<Span>> = rows.iter().map(|r| self.draw(r)).collect();
        if let Some(progress) = self.page.progress(&self.text) {
            out.resize(self.page.height, vec![]);
            let last = self.page.height.saturating_sub(1);
            for (y, line) in out.iter_mut().enumerate() {
                let used: usize = line.iter().flat_map(|s| s.text.chars()).map(|c| page::cell(c, 0)).sum();
                line.push(" ".repeat(self.page.width.saturating_sub(used)).into());
                line.push(Span {
                    text: if y == progress * last / 1000 { "█" } else { "░" }.into(),
                    look: Look {
                        fg: Some(Color::Index(8)),
                        ..Look::default()
                    },
                });
            }
        }
        let cursor = self.page.find(&self.text, self.text.cursor);
        let cursor = cursor.filter(|_| !matches!(self.mode, Mode::Ask(_)));
        canvas("text", out).cursor(cursor).editor()
    }

    fn status_line(&self) -> Widget {
        let line = &self.text.lines[self.text.cursor.line];
        let column = line[..self.text.cursor.at].chars().count() + 1;
        let place = trf(
            "Line {line}, column {column}",
            &[("line", &(self.text.cursor.line + 1)), ("column", &column)],
        );
        let left = match &self.status {
            Err(e) => styled(e, Style::Error),
            Ok(s) if !s.is_empty() => styled(s, Style::Dim),
            Ok(_) => styled(
                match (self.format.latin1, self.format.crlf) {
                    (true, true) => "Latin-1, Windows",
                    (true, false) => "Latin-1",
                    (false, true) => "Windows",
                    (false, false) => "",
                },
                Style::Dim,
            ),
        };
        let width = place.chars().count() as u16;
        row(vec![(0, vec![left]), (width, vec![styled(place, Style::Dim)])])
    }

    fn question(&self, q: &Question) -> Vec<Widget> {
        let cancel = ("cancel", tr("Cancel"));
        match q {
            Question::Unsaved(_) => vec![
                styled(
                    trf("Save the changes to {name}?", &[("name", &self.name())]),
                    Style::Strong,
                ),
                buttons(&[("yes", tr("Save")), ("no", tr("Do not save")), cancel]).autofocus(),
            ],
            // What cannot be undone has Cancel in focus.
            Question::Replace(p) => {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                vec![
                    styled(
                        trf("{name} already exists. Replace what is in it?", &[("name", &name)]),
                        Style::Strong,
                    ),
                    buttons(&[cancel, ("yes", tr("Replace"))]).autofocus(),
                ]
            }
            Question::Changed(_) => vec![
                styled(
                    tr("Another program changed this file after you opened it. Save over it?"),
                    Style::Strong,
                ),
                buttons(&[cancel, ("yes", tr("Save anyway"))]).autofocus(),
            ],
        }
    }
}

impl App for Notepad {
    fn title(&self) -> String {
        let mark = if self.text.changed() { "*" } else { "" };
        format!("{mark}{}", trf("{name} - Notepad", &[("name", &self.name())]))
    }

    fn size(&self) -> (u16, u16) {
        (70, 22)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    fn can_close(&mut self) -> bool {
        if !self.text.changed() {
            return true;
        }
        if let Some(h) = &self.handle {
            h.stay_open();
        }
        self.next = None;
        self.leave(Next::Quit);
        false
    }

    fn update(&mut self, ev: Event) {
        match ev {
            Event::CanvasSize { width, height, .. } => {
                self.page.width = (width as usize).saturating_sub(1).max(1);
                self.page.height = height as usize;
                self.page.follow(&self.text);
            }
            Event::Button { id } => self.action(&id),
            Event::Key { key } if key == "Esc" => self.cancel(),
            // While there is a question or a list, the text waits.
            Event::Key { key } if matches!(self.mode, Mode::Edit | Mode::Find) => self.key(&key),
            Event::Paste { text, .. } if matches!(self.mode, Mode::Edit | Mode::Find) => {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                let keep = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
                self.insert(&text.chars().filter(keep).collect::<String>());
            }
            Event::Mouse {
                action, button, x, y, ..
            } if matches!(self.mode, Mode::Edit | Mode::Find) => self.mouse(action, button, x, y),
            Event::Change { id, value } => match &mut self.mode {
                Mode::Pick(p) if id == "name" => p.typed(value),
                Mode::Find if id == "find" => {
                    // Searches while typing, from the same place.
                    let from = self.text.selection().map_or(self.text.cursor, |(from, _)| from);
                    self.find = value;
                    self.text.go(from, false);
                    self.search(false);
                }
                _ => {}
            },
            Event::Submit { id, value } => match &mut self.mode {
                Mode::Pick(p) if id == "name" => {
                    // Typing and pressing Enter may arrive together.
                    if p.value() != value {
                        p.typed(value);
                    }
                    self.action("pick");
                }
                Mode::Find if id == "find" => {
                    self.find = value;
                    self.search(false);
                }
                _ => {}
            },
            Event::Select { index, key, .. } => {
                if let Mode::Pick(p) = &mut self.mode {
                    p.select(index, &key);
                }
            }
            Event::Activate { index, key, .. } => {
                if let Mode::Pick(p) = &mut self.mode {
                    if let Some(path) = p.activate(index, &key) {
                        self.picked(path);
                    }
                }
            }
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        if let Mode::Pick(p) = &self.mode {
            return p.view();
        }
        let mut out = vec![
            buttons(&[("menu_file", tr("File")), ("menu_edit", tr("Edit"))]),
            self.editor(),
        ];
        match &self.mode {
            Mode::Ask(q) => out.extend(self.question(q)),
            Mode::Find => {
                let label = tr("Find:");
                let tools = [("previous", "↑"), ("next", "↓"), ("cancel", "x")];
                out.push(row(vec![
                    (label.chars().count() as u16, vec![styled(label, Style::Normal)]),
                    (0, vec![input("find", &self.find)]),
                    (11, vec![buttons(&tools)]),
                ]));
                out.push(self.status_line());
            }
            _ => out.push(self.status_line()),
        }
        out
    }
}

fn main() {
    i18n::init("notepad", LOCALES);
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    // Relative names stop working if the folder changes.
    let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
    tiriva_kit::run(Notepad::new(path));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(n: &mut Notepad, keys: &str) {
        for k in keys.split(' ') {
            n.update(Event::Key { key: k.into() });
        }
    }

    #[test]
    fn keys_write_and_select() {
        let mut n = Notepad::new(None);
        n.update(Event::CanvasSize {
            id: "text".into(),
            width: 20,
            height: 5,
        });
        press(&mut n, "a + Space ç Enter b Tab c");
        assert_eq!(n.text.contents(), "a+ ç\nb\tc");
        press(&mut n, "Shift+Home Backspace Up Ctrl+Shift+Right Alt+x F7");
        assert_eq!(n.text.contents(), "a+ ç\n");
        assert_eq!(n.text.selected().as_deref(), Some("a+ "));
        assert!(n.title().starts_with('*'));
    }

    #[test]
    fn nothing_is_thrown_away_without_asking() {
        let dir = std::env::temp_dir().join(format!("tiriva-notepad-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        let read = || std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, "one").unwrap();
        let mut n = Notepad::new(Some(file.clone()));
        press(&mut n, "x Ctrl+n");
        assert!(matches!(n.mode, Mode::Ask(Question::Unsaved(Next::New))));
        press(&mut n, "y Esc"); // the text does not change during a question
        assert_eq!(n.text.contents(), "xone");
        press(&mut n, "Ctrl+s");
        assert_eq!((read().as_str(), n.text.changed()), ("xone", false));
        // Someone else writes on the file.
        std::fs::write(&file, "another").unwrap();
        press(&mut n, "y Ctrl+s");
        assert!(matches!(n.mode, Mode::Ask(Question::Changed(_))));
        assert_eq!(read(), "another");
        n.action("yes");
        assert_eq!(read(), "xyone");
        // Saving and then going on with what was asked.
        press(&mut n, "z Ctrl+n");
        n.action("yes");
        assert_eq!(read(), "xyzone");
        assert!(n.path.is_none() && n.text.contents().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn translations_are_complete() {
        let sources = [
            include_str!("main.rs"),
            include_str!("file.rs"),
            include_str!("picker.rs"),
        ];
        assert_eq!(i18n::audit(&sources, LOCALES), Vec::<String>::new());
    }
}
