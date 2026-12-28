//! File manager. An ordinary app: it only uses the public kit.

mod ops;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tiriva_kit::i18n::{tr, trf};
use tiriva_kit::{buttons, input, io_error, list, styled, text, App, Event, Handle, Item, Style, Widget};

struct Entry {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
}

enum Mode {
    Browse,
    /// Typing a name: a new folder or, given a path, a rename.
    Naming {
        target: Option<PathBuf>,
        value: String,
        error: String,
    },
    ConfirmTrash(PathBuf),
    Viewing {
        title: String,
        lines: Vec<String>,
    },
}

struct Files {
    handle: Option<Handle>,
    dir: PathBuf,
    entries: Vec<Entry>,
    sel: usize,
    /// Changes on every folder read; discards clicks made on the old list.
    generation: u32,
    hidden: bool,
    clipboard: Option<(PathBuf, bool)>,
    busy: bool,
    status: Result<String, String>,
    mode: Mode,
}

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];

fn file_name(p: &Path) -> std::borrow::Cow<'_, str> {
    p.file_name().unwrap_or_default().to_string_lossy()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn read_dir(dir: &Path, hidden: bool) -> std::io::Result<Vec<Entry>> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| {
            let path = e.path();
            let meta = std::fs::metadata(&path).ok(); // follows links
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                size: meta.map_or(0, |m| m.len()),
                path,
            }
        })
        .filter(|e| hidden || !e.name.starts_with('.'))
        .collect();
    v.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    Ok(v)
}

/// The beginning of the file, if it is text.
fn read_text(p: &Path) -> Option<Vec<String>> {
    const MAX: u64 = 256 * 1024;
    if !std::fs::metadata(p).ok()?.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    std::fs::File::open(p).ok()?.take(MAX).read_to_end(&mut raw).ok()?;
    let s = match std::str::from_utf8(&raw) {
        Ok(s) => s,
        // Only a character cut in half at the very end is acceptable.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&raw[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    if s.contains('\0') {
        return None;
    }
    let mut lines: Vec<String> = s.lines().map(|l| l.replace('\t', "    ")).collect();
    if raw.len() as u64 == MAX {
        lines.push(format!("… {}", tr("(file truncated here)")));
    }
    Some(lines)
}

impl Files {
    fn new(dir: PathBuf) -> Self {
        let mut f = Files {
            handle: None,
            dir: "/".into(),
            entries: vec![],
            sel: 0,
            generation: 0,
            hidden: false,
            clipboard: None,
            busy: false,
            status: Ok(String::new()),
            mode: Mode::Browse,
        };
        f.go(dir, None);
        f
    }

    fn go(&mut self, dir: PathBuf, select: Option<&Path>) {
        match read_dir(&dir, self.hidden) {
            Ok(entries) => {
                self.sel = select
                    .and_then(|p| entries.iter().position(|e| e.path == p))
                    .unwrap_or(0);
                self.dir = dir;
                self.entries = entries;
                self.generation += 1;
                self.status = Ok(trf("Items: {n}", &[("n", &self.entries.len())]));
            }
            Err(e) => self.status = Err(format!("{}: {}", dir.display(), io_error(&e))),
        }
    }

    /// Reads the folder again, keeping the selected item or its position.
    fn reload(&mut self) {
        let (at, sel) = (self.sel, self.current().map(|e| e.path.clone()));
        self.go(self.dir.clone(), sel.as_deref());
        if sel.is_none_or(|p| !self.entries.iter().any(|e| e.path == p)) {
            self.sel = at.min(self.entries.len().saturating_sub(1));
        }
    }

    fn current(&self) -> Option<&Entry> {
        self.entries.get(self.sel)
    }

    fn up(&mut self) {
        if let Some(p) = self.dir.parent() {
            let from = self.dir.clone();
            self.go(p.to_path_buf(), Some(&from));
        }
    }

    fn open(&mut self) {
        let Some(e) = self.current() else { return };
        let path = e.path.clone();
        if e.dir {
            self.go(path, None);
        } else if let Some(lines) = read_text(&path) {
            self.mode = Mode::Viewing {
                title: e.name.clone(),
                lines,
            };
        } else {
            let null = Stdio::null;
            let run = Command::new("xdg-open")
                .arg(&path)
                .stdin(null())
                .stdout(null())
                .stderr(null())
                .spawn();
            self.status = match run {
                Ok(mut child) => {
                    std::thread::spawn(move || child.wait());
                    Ok(trf("Opening {name}", &[("name", &e.name)]))
                }
                Err(_) => Err(tr("No program to open this file").into()),
            };
        }
    }

    fn grab(&mut self, cut: bool) {
        if let Some(e) = self.current() {
            let name: tiriva_kit::i18n::Args = &[("name", &e.name)];
            let status = if cut {
                trf("Cut: {name}", name)
            } else {
                trf("Copied: {name}", name)
            };
            let path = e.path.clone();
            self.clipboard = Some((path, cut));
            self.status = Ok(status);
        }
    }

    fn paste(&mut self) {
        if self.busy {
            return;
        }
        let Some((from, cut)) = self.clipboard.clone() else {
            self.status = Err(tr("Nothing to paste").into());
            return;
        };
        if cut {
            self.clipboard = None;
        }
        self.busy = true;
        self.status = Ok(tr("Copying…").into());
        let (dir, handle) = (self.dir.clone(), self.handle.clone().expect("app started"));
        // On another thread, so the window keeps responding.
        std::thread::spawn(move || {
            handle.wake(match ops::paste(&from, &dir, cut) {
                Ok(_) => String::new(),
                Err(e) => trf("Could not paste: {error}", &[("error", &io_error(&e))]),
            });
        });
    }

    fn rename_or_create(&mut self) {
        let Mode::Naming { target, value, error } = &mut self.mode else {
            return;
        };
        let done = ops::check_name(&self.dir, value).and_then(|to| {
            let r = match target {
                Some(from) => std::fs::rename(from, &to),
                None => std::fs::create_dir(&to),
            };
            r.map(|_| to).map_err(|e| io_error(&e))
        });
        match done {
            Ok(to) => {
                self.mode = Mode::Browse;
                self.go(self.dir.clone(), Some(&to));
            }
            Err(e) => *error = e,
        }
    }

    fn action(&mut self, id: &str) {
        match id {
            "up" => self.up(),
            "home" => self.go(home(), None),
            "hidden" => {
                self.hidden = !self.hidden;
                self.reload();
            }
            "mkdir" => {
                self.mode = Mode::Naming {
                    target: None,
                    value: String::new(),
                    error: String::new(),
                }
            }
            "rename" => {
                if let Some(e) = self.current() {
                    let (target, value) = (Some(e.path.clone()), e.name.clone());
                    self.mode = Mode::Naming {
                        target,
                        value,
                        error: String::new(),
                    };
                }
            }
            "copy" => self.grab(false),
            "cut" => self.grab(true),
            "paste" => self.paste(),
            "trash" => {
                if let Some(e) = self.current() {
                    self.mode = Mode::ConfirmTrash(e.path.clone());
                }
            }
            "ok" => self.rename_or_create(),
            "trash_yes" => {
                if let Mode::ConfirmTrash(p) = std::mem::replace(&mut self.mode, Mode::Browse) {
                    let r = trash::delete(&p);
                    self.reload();
                    if let Err(e) = r {
                        self.status = Err(trf("Could not move to trash: {error}", &[("error", &e)]));
                    }
                }
            }
            "back" => self.mode = Mode::Browse,
            _ => {}
        }
    }
}

impl App for Files {
    fn title(&self) -> String {
        match &self.mode {
            Mode::Viewing { title, .. } => trf("{name} - Files", &[("name", title)]),
            _ => {
                let name = self.dir.file_name().map_or("/".into(), |n| n.to_string_lossy());
                trf("{name} - Files", &[("name", &name)])
            }
        }
    }

    fn size(&self) -> (u16, u16) {
        (54, 18)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    fn can_close(&mut self) -> bool {
        if self.busy {
            if let Some(h) = &self.handle {
                h.notify(tr("Copy in progress. Close again to interrupt it."));
            }
        }
        !self.busy
    }

    fn update(&mut self, ev: Event) {
        let browsing = matches!(self.mode, Mode::Browse);
        match ev {
            Event::Select { index, key, .. } if browsing && key == self.generation.to_string() => self.sel = index,
            Event::Activate { index, key, .. } if browsing && key == self.generation.to_string() => {
                self.sel = index;
                self.open();
            }
            Event::Button { id } => self.action(&id),
            Event::Change { value: v, .. } => {
                if let Mode::Naming { value, error, .. } = &mut self.mode {
                    *value = v;
                    error.clear();
                }
            }
            Event::Submit { .. } => self.rename_or_create(),
            Event::Key { key } if browsing => match key.as_str() {
                "Backspace" => self.up(),
                "Delete" => self.action("trash"),
                "F2" => self.action("rename"),
                "F5" => self.reload(),
                "Ctrl+c" => self.grab(false),
                "Ctrl+x" => self.grab(true),
                "Ctrl+v" => self.paste(),
                _ => {}
            },
            Event::Key { key } if key == "Esc" => self.mode = Mode::Browse,
            Event::Wake { text: error } => {
                self.busy = false;
                self.reload();
                if !error.is_empty() {
                    self.status = Err(error);
                }
            }
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        match &self.mode {
            Mode::Browse => {
                let items = self.entries.iter().map(|e| Item {
                    text: format!("{} {}", if e.dir { "▸" } else { " " }, e.name),
                    detail: if e.dir { String::new() } else { ops::size_label(e.size) },
                });
                let hidden = if self.hidden {
                    tr("Hide hidden")
                } else {
                    tr("Show hidden")
                };
                vec![
                    buttons(&[
                        ("up", &format!("↑ {}", tr("Up"))),
                        ("home", tr("Home")),
                        ("hidden", hidden),
                    ]),
                    styled(self.dir.to_string_lossy(), Style::Strong),
                    list("files", items).selected(self.sel).key(self.generation.to_string()),
                    match &self.status {
                        Ok(s) => styled(s, Style::Dim),
                        Err(s) => styled(s, Style::Error),
                    },
                    buttons(&[
                        ("copy", tr("Copy")),
                        ("cut", tr("Cut")),
                        ("paste", tr("Paste")),
                        ("mkdir", tr("New folder")),
                        ("rename", tr("Rename")),
                        ("trash", tr("Trash")),
                    ]),
                ]
            }
            Mode::Naming { target, value, error } => vec![
                text(match target {
                    Some(p) => trf("New name for \"{name}\":", &[("name", &file_name(p))]),
                    None => tr("Name of the new folder:").into(),
                }),
                input("name", value),
                styled(error, Style::Error),
                buttons(&[("ok", tr("OK")), ("back", tr("Cancel"))]),
            ],
            Mode::ConfirmTrash(p) => vec![
                text(trf("Move \"{name}\" to the trash?", &[("name", &file_name(p))])),
                text(""),
                buttons(&[("trash_yes", tr("Move to trash")), ("back", tr("Cancel"))]),
            ],
            Mode::Viewing { lines, .. } => {
                vec![
                    buttons(&[("back", &format!("← {}", tr("Back")))]),
                    list("text", lines.iter().map(String::as_str)),
                ]
            }
        }
    }
}

fn main() {
    tiriva_kit::i18n::init("files", LOCALES);
    let dir = std::env::args_os().nth(1).map_or_else(home, PathBuf::from);
    tiriva_kit::run(Files::new(std::fs::canonicalize(&dir).unwrap_or(dir)));
}

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        let sources = [include_str!("main.rs"), include_str!("ops.rs")];
        assert_eq!(tiriva_kit::i18n::audit(&sources, super::LOCALES), Vec::<String>::new());
    }
}
