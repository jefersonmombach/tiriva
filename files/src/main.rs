//! File manager, with places and drives on the side. An ordinary app: it only
//! uses the public kit.

mod drives;
mod kinds;
mod listing;
mod ops;
mod places;

use drives::Drive;
use listing::{By, Entry};
use std::borrow::Cow;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tiriva_kit::i18n::{tr, trf, Args};
use tiriva_kit::{buttons, input, io_error, list, row, styled, text};
use tiriva_kit::{App, Button, Color, Event, Handle, Header, Item, MenuItem, Style, Widget};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const SIDE_WIDTH: u16 = 24;
const NAVIGATION_WIDTH: u16 = 15;

#[derive(Debug, Clone, PartialEq)]
enum Location {
    Folder(PathBuf),
    Trash,
}

/// What an entry of the side panel does.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Title,
    Go(Location),
    Drive(Drive),
}

enum Mode {
    Browse,
    /// Typing an address.
    Address(String),
    /// Typing a name: a new folder or, given a path, a rename.
    Naming {
        target: Option<PathBuf>,
        value: String,
        error: String,
    },
    Confirm(Danger),
    Viewing {
        title: String,
        lines: Vec<String>,
    },
    Properties {
        path: PathBuf,
        /// Files and bytes inside, once counted.
        inside: Option<(u64, u64)>,
    },
}

/// What needs a confirmation.
enum Danger {
    Trash(Vec<PathBuf>),
    Purge(Vec<trash::TrashItem>),
}

/// What the threads report.
enum News {
    Drives(Vec<Drive>),
    /// Something in this folder changed.
    Changed(PathBuf),
    Progress(String),
    /// The work is over: the item to select, or what went wrong.
    Done(Result<Option<PathBuf>, String>),
    Mounted(Result<PathBuf, String>),
    Ejected(String, Result<(), String>),
    Measured(PathBuf, (u64, u64)),
}

struct Files {
    /// `/`, or a folder with fake `sys` and `proc` for tests.
    root: PathBuf,
    handle: Option<Handle>,
    news: Arc<Mutex<Vec<News>>>,
    /// The folder on the screen, for the thread that looks for changes.
    watched: Arc<Mutex<PathBuf>>,
    width: u16,
    here: Location,
    back: Vec<Location>,
    forward: Vec<Location>,
    entries: Vec<Entry>,
    sort: (By, bool),
    current: usize,
    marked: Vec<usize>,
    /// Changes with every new list; discards clicks made on the old one.
    generation: u32,
    drives: Vec<Drive>,
    side: Vec<(Item, Target)>,
    side_generation: u32,
    /// The drive a menu was opened for.
    chosen: Option<Drive>,
    hidden: bool,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    busy: bool,
    status: Result<String, String>,
    mode: Mode,
}

fn file_name(p: &Path) -> Cow<'_, str> {
    p.file_name().map_or("/".into(), |n| n.to_string_lossy())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn date(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return String::new() };
    let t = chrono::DateTime::<chrono::Local>::from(t);
    let part = |f: &str| t.format(f).to_string();
    let args: Args = &[
        ("year", &part("%Y")),
        ("month", &part("%m")),
        ("day", &part("%d")),
        ("time", &part("%H:%M")),
    ];
    trf("{year}-{month}-{day} {time}", args)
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

/// `rwxr-x---`
fn permissions(mode: u32) -> String {
    let bit = |i: u32| {
        if mode & (1 << (8 - i)) != 0 {
            "rwx".as_bytes()[i as usize % 3] as char
        } else {
            '-'
        }
    };
    (0..9).map(bit).collect()
}

fn user_name(uid: u32) -> String {
    let users = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut found = users.lines().filter_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() > 2 && f[2] == uid.to_string()).then(|| f[0].to_string())
    });
    found.next().unwrap_or_else(|| uid.to_string())
}

impl Files {
    fn new(dir: PathBuf) -> Self {
        let mut f = Files {
            root: std::env::var_os("TIRIVA_SYSROOT").map_or_else(|| "/".into(), PathBuf::from),
            handle: None,
            news: Arc::default(),
            watched: Arc::default(),
            width: 0,
            here: Location::Folder("/".into()),
            back: vec![],
            forward: vec![],
            entries: vec![],
            sort: (By::Name, false),
            current: 0,
            marked: vec![],
            generation: 0,
            drives: vec![],
            side: vec![],
            side_generation: 0,
            chosen: None,
            hidden: false,
            clipboard: None,
            busy: false,
            status: Ok(String::new()),
            mode: Mode::Browse,
        };
        if !f.show(Location::Folder(dir), None) {
            f.show(Location::Folder("/".into()), None);
        }
        f
    }

    fn folder(&self) -> Option<&Path> {
        match &self.here {
            Location::Folder(p) => Some(p),
            Location::Trash => None,
        }
    }

    /// Shows a place, without touching the history. `false` if it cannot.
    fn show(&mut self, to: Location, select: Option<&Path>) -> bool {
        let read = match &to {
            Location::Folder(p) => {
                listing::folder(p, self.hidden).map_err(|e| format!("{}: {}", p.display(), io_error(&e)))
            }
            Location::Trash => listing::trash().map_err(|e| e.to_string()),
        };
        let mut entries = match read {
            Ok(e) => e,
            Err(e) => {
                self.status = Err(e);
                return false;
            }
        };
        listing::sort(&mut entries, self.sort.0, self.sort.1);
        let position = select.and_then(|p| entries.iter().position(|e| e.path == p));
        self.current = position.unwrap_or(0);
        self.marked = if entries.is_empty() { vec![] } else { vec![self.current] };
        self.entries = entries;
        self.generation += 1;
        self.status = Ok(String::new());
        *self.watched.lock().unwrap() = match &to {
            Location::Folder(p) => p.clone(),
            Location::Trash => PathBuf::new(),
        };
        if self.here != to || self.side.is_empty() {
            self.here = to;
            self.fill_side();
        }
        true
    }

    fn go(&mut self, to: Location, select: Option<&Path>) {
        let from = self.here.clone();
        if self.show(to, select) && from != self.here {
            self.back.push(from);
            self.forward.clear();
        }
        self.mode = Mode::Browse;
    }

    fn go_history(&mut self, back: bool) {
        let from = self.here.clone();
        let next = if back { self.back.pop() } else { self.forward.pop() };
        let Some(to) = next else { return };
        // A folder that is gone just leaves the history.
        let came_from = self.folder().map(Path::to_path_buf);
        if self.show(to, came_from.as_deref()) {
            if back { &mut self.forward } else { &mut self.back }.push(from);
        }
    }

    fn up(&mut self) {
        let Some(dir) = self.folder().map(Path::to_path_buf) else {
            return;
        };
        if let Some(parent) = dir.parent() {
            self.go(Location::Folder(parent.into()), Some(&dir));
        }
    }

    /// Reads the place again, keeping the selected item or its position.
    fn reload(&mut self) {
        let at = self.current;
        let old: Vec<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
        let marked = std::mem::take(&mut self.marked);
        let generation = self.generation;
        let selected = old.get(at).cloned();
        if !self.show(self.here.clone(), selected.as_deref()) {
            // The folder is gone, maybe along with its drive.
            let status = self.status.clone();
            let mut parent = self.folder().and_then(Path::parent).unwrap_or(Path::new("/"));
            while !parent.is_dir() {
                parent = parent.parent().unwrap_or(Path::new("/"));
            }
            let parent = parent.to_path_buf();
            self.show(Location::Folder(parent), None);
            self.status = status;
            return;
        }
        if self.entries.iter().map(|e| &e.path).eq(&old) {
            // Same items: keep the list as it is, selection included.
            self.generation = generation;
            self.marked = marked;
        } else if selected.is_none_or(|p| !self.entries.iter().any(|e| e.path == p)) && !self.entries.is_empty() {
            self.current = at.min(self.entries.len() - 1);
            self.marked = vec![self.current];
        }
    }

    fn sort_by(&mut self, by: By) {
        let reverse = self.sort.0 == by && !self.sort.1;
        self.sort = (by, reverse);
        let selected = self.entries.get(self.current).map(|e| e.path.clone());
        self.show(self.here.clone(), selected.as_deref());
    }

    fn fill_side(&mut self) {
        let title = |t: &str| {
            let item = Item {
                text: t.into(),
                heading: true,
                ..Item::default()
            };
            (item, Target::Title)
        };
        let item = |name: String, icon: &str, color, detail| Item {
            text: name,
            icon: icon.into(),
            color: Some(color),
            detail,
            ..Item::default()
        };
        let place = |name: String, icon: &str, path: PathBuf| {
            let item = item(name, icon, kinds::FOLDER, String::new());
            (item, Target::Go(Location::Folder(path)))
        };
        let mut side = vec![title(tr("Places")), place(tr("Home").into(), "⌂", home())];
        side.extend(places::folders(&home()).into_iter().map(|(n, p)| place(n, "■", p)));
        let bin = item(tr("Trash").into(), "♻", Color::Index(8), String::new());
        side.push((bin, Target::Go(Location::Trash)));
        side.push(title(tr("Drives")));
        for d in &self.drives {
            let (icon, color) = match (&d.mount, d.removable) {
                (None, _) => ("□", 8),
                (_, true) => ("▪", 2),
                _ => ("▬", 4),
            };
            let detail = d.free.map_or(String::new(), ops::short_size);
            let item = item(d.name.clone(), icon, Color::Index(color), detail);
            side.push((item, Target::Drive(d.clone())));
        }
        self.side = side;
        self.side_generation += 1;
    }

    /// The entry of the side panel closest to where we are.
    fn side_selected(&self) -> usize {
        let closeness = |t: &Target| match (t, &self.here) {
            (Target::Go(l), here) if l == here => usize::MAX,
            (Target::Drive(d), Location::Folder(p)) => {
                let inside = d.mount.as_ref().filter(|m| p.starts_with(m));
                inside.map_or(0, |m| m.components().count())
            }
            _ => 0,
        };
        let all = self.side.iter().map(|(_, t)| closeness(t)).enumerate();
        // The first one wins a tie.
        all.rev().max_by_key(|(_, c)| *c).map_or(0, |(i, _)| i)
    }

    /// The removable drive we are in, if any.
    fn drive_here(&self) -> Option<Drive> {
        let here = self.folder()?;
        let inside = |d: &&Drive| d.removable && d.mount.as_ref().is_some_and(|m| here.starts_with(m));
        self.drives.iter().find(inside).cloned()
    }

    fn selected(&self) -> Vec<&Entry> {
        self.marked.iter().filter_map(|i| self.entries.get(*i)).collect()
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected().iter().map(|e| e.path.clone()).collect()
    }

    fn open(&mut self) {
        let Some(e) = self.entries.get(self.current) else {
            return;
        };
        if e.trashed.is_some() {
            return;
        }
        let path = e.path.clone();
        if e.dir {
            self.go(Location::Folder(path), None);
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
        let paths = self.selected_paths();
        if paths.is_empty() || self.here == Location::Trash {
            return;
        }
        let what = match &paths[..] {
            [one] => file_name(one).into_owned(),
            all => trf("{n} items", &[("n", &all.len())]),
        };
        let name: Args = &[("name", &what)];
        self.status = Ok(if cut {
            trf("Cut: {name}", name)
        } else {
            trf("Copied: {name}", name)
        });
        self.clipboard = Some((paths, cut));
    }

    /// Runs something slow on a thread, so the window keeps responding. One at
    /// a time, and the window does not close in the middle of it.
    fn work(&mut self, message: &str, job: impl FnOnce(&dyn Fn(News)) -> News + Send + 'static) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = Ok(message.into());
        self.spawn(job);
    }

    fn spawn(&self, job: impl FnOnce(&dyn Fn(News)) -> News + Send + 'static) {
        let Some(handle) = self.handle.clone() else { return };
        let news = self.news.clone();
        std::thread::spawn(move || {
            let tell = |n| {
                news.lock().unwrap().push(n);
                handle.wake("");
            };
            let last = job(&tell);
            tell(last);
        });
    }

    fn paste(&mut self) {
        let Some(dir) = self.folder().map(Path::to_path_buf) else {
            return;
        };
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
        self.work(tr("Copying…"), move |tell| {
            let mut last = None;
            for (i, path) in from.iter().enumerate() {
                if from.len() > 1 {
                    let progress: Args = &[("n", &(i + 1)), ("total", &from.len())];
                    tell(News::Progress(trf("Copying {n} of {total}…", progress)));
                }
                match ops::paste(path, &dir, cut) {
                    Ok(to) => last = Some(to),
                    Err(e) => {
                        let what = format!("{}: {}", file_name(path), io_error(&e));
                        return News::Done(Err(trf("Could not paste: {error}", &[("error", &what)])));
                    }
                }
            }
            News::Done(Ok(last))
        });
    }

    fn name_done(&mut self) {
        let Some(dir) = self.folder().map(Path::to_path_buf) else {
            return;
        };
        let Mode::Naming { target, value, error } = &mut self.mode else {
            return;
        };
        let done = ops::check_name(&dir, value).and_then(|to| {
            let r = match target {
                Some(from) => std::fs::rename(from, &to),
                None => std::fs::create_dir(&to),
            };
            r.map(|_| to).map_err(|e| io_error(&e))
        });
        match done {
            Ok(to) => {
                self.mode = Mode::Browse;
                self.show(self.here.clone(), Some(&to));
            }
            Err(e) => *error = e,
        }
    }

    fn address_done(&mut self) {
        let Mode::Address(typed) = &self.mode else { return };
        let typed = typed.trim();
        let path = match typed.strip_prefix('~') {
            Some(rest) => home().join(rest.trim_start_matches('/')),
            None => self.folder().unwrap_or(Path::new("/")).join(typed),
        };
        // Takes out the "..", which would confuse the address bar.
        match std::fs::canonicalize(&path) {
            Ok(p) if p.is_dir() => self.go(Location::Folder(p), None),
            Ok(p) => {
                let dir = p.parent().unwrap_or(Path::new("/")).to_path_buf();
                self.go(Location::Folder(dir), Some(&p));
            }
            Err(e) => self.status = Err(format!("{typed}: {}", io_error(&e))),
        }
    }

    fn confirmed(&mut self) {
        let Mode::Confirm(danger) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        match danger {
            Danger::Trash(paths) => self.work(tr("Moving to trash…"), move |_| {
                News::Done(match trash::delete_all(&paths) {
                    Ok(()) => Ok(None),
                    Err(e) => Err(trf("Could not move to trash: {error}", &[("error", &e)])),
                })
            }),
            Danger::Purge(items) => self.work(tr("Deleting…"), move |_| {
                News::Done(match trash::os_limited::purge_all(items) {
                    Ok(()) => Ok(None),
                    Err(e) => Err(trf("Could not delete: {error}", &[("error", &e)])),
                })
            }),
        }
    }

    fn restore(&mut self) {
        let items: Vec<_> = self.selected().iter().filter_map(|e| e.trashed.clone()).collect();
        if items.is_empty() {
            return;
        }
        self.work(tr("Restoring…"), move |_| {
            News::Done(match trash::os_limited::restore_all(items) {
                Ok(()) => Ok(None),
                Err(trash::Error::RestoreCollision { path, .. }) => {
                    let name = file_name(&path).into_owned();
                    Err(trf("\"{name}\" already exists", &[("name", &name)]))
                }
                Err(e) => Err(trf("Could not restore: {error}", &[("error", &e)])),
            })
        });
    }

    fn open_drive(&mut self, d: Drive) {
        if let Some(mount) = d.mount {
            return self.go(Location::Folder(mount), None);
        }
        let root = self.root.clone();
        let message = trf("Mounting {name}…", &[("name", &d.name)]);
        self.work(&message, move |_| News::Mounted(drives::mount(&root, &d.device)));
    }

    fn eject(&mut self, d: Drive) {
        let Some(mount) = d.mount else { return };
        if self.folder().is_some_and(|p| p.starts_with(&mount)) {
            self.go(Location::Folder(home()), None);
        }
        let message = trf("Ejecting {name}…", &[("name", &d.name)]);
        self.work(&message, move |_| News::Ejected(d.name, drives::eject(&d.device)));
    }

    fn properties(&mut self) {
        let one = self.selected().first().map(|e| e.path.clone());
        let Some(path) = one.or(self.folder().map(Path::to_path_buf)) else {
            return;
        };
        self.mode = Mode::Properties {
            path: path.clone(),
            inside: None,
        };
        self.spawn(move |_| {
            let inside = ops::measure(&path);
            News::Measured(path, inside)
        });
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Drives(d) => {
                if d != self.drives {
                    self.drives = d;
                    self.fill_side();
                }
            }
            News::Changed(p) => {
                if self.folder() == Some(&p) && !self.busy {
                    let status = self.status.clone();
                    self.reload();
                    if self.status.is_ok() {
                        self.status = status;
                    }
                }
            }
            News::Progress(message) => self.status = Ok(message),
            News::Done(result) => {
                self.busy = false;
                self.reload();
                match result {
                    Ok(Some(path)) if path.parent() == self.folder() => {
                        self.show(self.here.clone(), Some(&path));
                    }
                    Ok(_) => {}
                    Err(e) => self.status = Err(e),
                }
            }
            News::Mounted(result) => {
                self.busy = false;
                match result {
                    Ok(path) => self.go(Location::Folder(path), None),
                    Err(e) => self.status = Err(trf("Could not mount: {error}", &[("error", &e)])),
                }
            }
            News::Ejected(name, result) => {
                self.busy = false;
                self.status = match result {
                    Ok(()) => Ok(trf("{name} can be removed now", &[("name", &name)])),
                    Err(e) => Err(trf("Could not eject: {error}", &[("error", &e)])),
                };
            }
            News::Measured(measured, result) => {
                if let Mode::Properties { path, inside } = &mut self.mode {
                    if *path == measured {
                        *inside = Some(result);
                    }
                }
            }
        }
    }

    fn action(&mut self, id: &str) {
        let trash_view = self.here == Location::Trash;
        if let Some(n) = id.strip_prefix("crumb:") {
            let up: usize = n.parse().unwrap_or(0);
            if let Some(dir) = self.folder().and_then(|p| p.ancestors().nth(up)).map(Path::to_path_buf) {
                self.go(Location::Folder(dir), None);
            }
            return;
        }
        match id {
            "menu_file" | "menu_edit" | "menu_view" | "menu_go" => self.menu(self.bar_menu(id)),
            "back" => self.go_history(true),
            "forward" => self.go_history(false),
            "up" => self.up(),
            "refresh" => self.reload(),
            "home" => self.go(Location::Folder(home()), None),
            "trash_folder" => self.go(Location::Trash, None),
            "address" => {
                let here = self.folder().unwrap_or(Path::new("/"));
                self.mode = Mode::Address(here.to_string_lossy().into_owned());
            }
            "hidden" => {
                self.hidden = !self.hidden;
                self.reload();
            }
            "by_name" => self.sort_by(By::Name),
            "by_size" => self.sort_by(By::Size),
            "by_kind" => self.sort_by(By::Kind),
            "by_time" => self.sort_by(By::Time),
            "open" => self.open(),
            "copy" => self.grab(false),
            "cut" => self.grab(true),
            "paste" => self.paste(),
            "properties" if !trash_view => self.properties(),
            "mkdir" if !trash_view => {
                self.mode = Mode::Naming {
                    target: None,
                    value: String::new(),
                    error: String::new(),
                }
            }
            "rename" if !trash_view => {
                if let [e] = self.selected()[..] {
                    let (target, value) = (Some(e.path.clone()), e.name.clone());
                    self.mode = Mode::Naming {
                        target,
                        value,
                        error: String::new(),
                    };
                }
            }
            "delete" if trash_view => {
                let items: Vec<_> = self.selected().iter().filter_map(|e| e.trashed.clone()).collect();
                if !items.is_empty() {
                    self.mode = Mode::Confirm(Danger::Purge(items));
                }
            }
            "delete" => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.mode = Mode::Confirm(Danger::Trash(paths));
                }
            }
            "empty" => {
                let items: Vec<_> = self.entries.iter().filter_map(|e| e.trashed.clone()).collect();
                if !items.is_empty() {
                    self.mode = Mode::Confirm(Danger::Purge(items));
                }
            }
            "restore" => self.restore(),
            "eject" => {
                if let Some(d) = self.drive_here() {
                    self.eject(d);
                }
            }
            "drive_open" | "drive_eject" => {
                if let Some(d) = self.chosen.take() {
                    if id == "drive_open" {
                        self.open_drive(d);
                    } else {
                        self.eject(d);
                    }
                }
            }
            "name_ok" => self.name_done(),
            "yes" => self.confirmed(),
            "cancel" => self.mode = Mode::Browse,
            _ => {}
        }
    }

    fn menu(&self, items: Vec<MenuItem>) {
        if let Some(h) = &self.handle {
            h.menu(items);
        }
    }

    fn bar_menu(&self, id: &str) -> Vec<MenuItem> {
        let (some, folder) = (!self.marked.is_empty(), self.folder().is_some());
        let one = self.marked.len() == 1;
        let line = MenuItem::divider;
        match id {
            "menu_file" => {
                let mut all = vec![
                    MenuItem::new("mkdir", tr("New folder"), "F7").enabled(folder),
                    line(),
                    MenuItem::new("open", tr("Open"), "Enter").enabled(one && folder),
                    MenuItem::new("properties", tr("Properties"), "Alt+Enter").enabled(folder),
                ];
                if !folder {
                    all.push(line());
                    all.push(MenuItem::new("empty", tr("Empty trash"), "").enabled(!self.entries.is_empty()));
                } else if self.drive_here().is_some() {
                    all.push(line());
                    all.push(MenuItem::new("eject", tr("Eject this drive"), ""));
                }
                all
            }
            "menu_edit" => vec![
                MenuItem::new("cut", tr("Cut"), "Ctrl+X").enabled(some && folder),
                MenuItem::new("copy", tr("Copy"), "Ctrl+C").enabled(some && folder),
                MenuItem::new("paste", tr("Paste"), "Ctrl+V").enabled(self.clipboard.is_some() && folder),
                line(),
                MenuItem::new("rename", tr("Rename"), "F2").enabled(one && folder),
                self.delete_item().enabled(some),
            ],
            "menu_view" => {
                let mark = |on: bool, label: &str| format!("{} {label}", if on { "•" } else { " " });
                let by = |id: &str, by, label| MenuItem::new(id, &mark(self.sort.0 == by, label), "");
                vec![
                    MenuItem::new("hidden", &mark(self.hidden, tr("Hidden files")), "Ctrl+H"),
                    line(),
                    by("by_name", By::Name, tr("Sort by name")),
                    by("by_size", By::Size, tr("Sort by size")),
                    by("by_kind", By::Kind, tr("Sort by type")),
                    by("by_time", By::Time, tr("Sort by date")),
                    line(),
                    MenuItem::new("refresh", &mark(false, tr("Refresh")), "F5"),
                ]
            }
            _ => vec![
                MenuItem::new("back", tr("Back"), "Alt+←").enabled(!self.back.is_empty()),
                MenuItem::new("forward", tr("Forward"), "Alt+→").enabled(!self.forward.is_empty()),
                MenuItem::new("up", tr("Up"), "Backspace").enabled(self.can_go_up()),
                line(),
                MenuItem::new("home", tr("Home"), "Alt+Home"),
                MenuItem::new("trash_folder", tr("Trash"), ""),
                MenuItem::new("address", tr("Type an address…"), "Ctrl+L"),
            ],
        }
    }

    fn delete_item(&self) -> MenuItem {
        let label = match self.here {
            Location::Trash => tr("Delete forever"),
            _ => tr("Move to trash"),
        };
        MenuItem::new("delete", label, "Delete")
    }

    /// The menu of the right button, over an item or the empty space.
    fn context_menu(&self, on_item: bool) -> Vec<MenuItem> {
        let line = MenuItem::divider;
        let one = self.marked.len() == 1;
        if self.here == Location::Trash {
            return match on_item {
                true => vec![MenuItem::new("restore", tr("Restore"), ""), line(), self.delete_item()],
                false => vec![MenuItem::new("empty", tr("Empty trash"), "").enabled(!self.entries.is_empty())],
            };
        }
        let paste = MenuItem::new("paste", tr("Paste"), "Ctrl+V").enabled(self.clipboard.is_some());
        let properties = MenuItem::new("properties", tr("Properties"), "Alt+Enter");
        if !on_item {
            let new = MenuItem::new("mkdir", tr("New folder"), "F7");
            return vec![new, paste, line(), properties];
        }
        vec![
            MenuItem::new("open", tr("Open"), "Enter").enabled(one),
            line(),
            MenuItem::new("cut", tr("Cut"), "Ctrl+X"),
            MenuItem::new("copy", tr("Copy"), "Ctrl+C"),
            paste,
            line(),
            MenuItem::new("rename", tr("Rename"), "F2").enabled(one),
            self.delete_item(),
            line(),
            properties.enabled(one),
        ]
    }

    fn can_go_up(&self) -> bool {
        self.folder().is_some_and(|p| p.parent().is_some())
    }

    /// Goes to the next item starting with this letter.
    fn jump(&mut self, letter: &str) {
        let n = self.entries.len();
        let starts = |i: &usize| self.entries[*i].name.to_lowercase().starts_with(&letter.to_lowercase());
        if let Some(i) = (1..=n).map(|k| (self.current + k) % n).find(starts) {
            self.current = i;
            self.marked = vec![i];
            self.generation += 1;
        }
    }

    /// The address as buttons, one for each folder. Leaves out the first ones
    /// when they do not fit.
    fn crumbs(&self) -> Widget {
        let Some(here) = self.folder() else {
            return styled(tr("Trash"), Style::Strong);
        };
        let mut room = self.width.saturating_sub(NAVIGATION_WIDTH + 1).max(20) as i32;
        let mut shown = vec![];
        for (up, dir) in here.ancestors().enumerate() {
            let label = if dir == home() {
                format!("⌂ {}", file_name(dir))
            } else {
                file_name(dir).into_owned()
            };
            room -= label.chars().count() as i32 + 3;
            let hidden = room < 4 && up > 0;
            shown.push(Button {
                id: format!("crumb:{up}"),
                label: if hidden { "…".into() } else { label },
                disabled: false,
            });
            if hidden || dir == home() {
                break;
            }
        }
        shown.reverse();
        Widget::Buttons {
            items: shown,
            autofocus: false,
        }
    }

    fn table(&self) -> Widget {
        let trash_view = self.here == Location::Trash;
        let title = |by: By, label: &str, width, right| {
            let arrow = match self.sort {
                (b, reverse) if b == by => [" ▲", " ▼"][reverse as usize],
                _ => "",
            };
            Header {
                title: format!("{label}{arrow}"),
                width,
                right,
            }
        };
        let last = if trash_view { tr("Deleted") } else { tr("Modified") };
        let header = vec![
            title(By::Name, tr("Name"), 0, false),
            title(By::Size, tr("Size"), 10, true),
            title(By::Kind, tr("Type"), 14, false),
            title(By::Time, last, 18, false),
        ];
        let items = self.entries.iter().map(|e| Item {
            text: e.name.clone(),
            icon: e.kind.icon.into(),
            color: Some(e.kind.color),
            cells: vec![
                if e.dir { String::new() } else { ops::size_label(e.size) },
                e.kind.label.clone(),
                date(e.time),
            ],
            ..Item::default()
        });
        list("files", items)
            .header(header)
            .multi()
            .selected(self.current)
            .key(self.generation.to_string())
    }

    fn status_line(&self) -> Widget {
        match &self.status {
            Err(e) => return styled(e, Style::Error),
            Ok(s) if !s.is_empty() => return styled(s, Style::Dim),
            _ => {}
        }
        let mut parts = vec![trf("Items: {n}", &[("n", &self.entries.len())])];
        let selected = self.selected();
        if selected.len() > 1 {
            let size = ops::size_label(selected.iter().filter(|e| !e.dir).map(|e| e.size).sum());
            parts.push(trf(
                "Selected: {n} ({size})",
                &[("n", &selected.len()), ("size", &size)],
            ));
        }
        if let Some(free) = self.folder().and_then(drives::free_space) {
            parts.push(trf("Free: {size}", &[("size", &ops::size_label(free))]));
        }
        styled(parts.join("  ·  "), Style::Dim)
    }

    fn properties_view(&self, path: &Path, inside: Option<(u64, u64)>) -> Vec<Widget> {
        let mut out = vec![styled(file_name(path), Style::Strong), text("")];
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            out.push(styled(tr("file or folder not found"), Style::Error));
            return out;
        };
        let kind = if meta.is_dir() {
            kinds::folder()
        } else {
            kinds::file(&file_name(path), meta.permissions().mode() & 0o111 != 0)
        };
        let size = match inside {
            None => tr("counting…").to_string(),
            Some((files, bytes)) if meta.is_dir() => {
                let args: Args = &[("size", &ops::size_label(bytes)), ("n", &files)];
                trf("{size}, files: {n}", args)
            }
            Some((_, bytes)) => ops::size_label(bytes),
        };
        let location = path.parent().map_or("/".into(), |p| p.to_string_lossy());
        out.push(text(format!("{}: {}", tr("Type"), kind.label)));
        if let Ok(target) = std::fs::read_link(path) {
            out.push(text(format!("{}: {}", tr("Link to"), target.display())));
        }
        out.push(text(format!("{}: {size}", tr("Size"))));
        out.push(text(format!("{}: {location}", tr("Location"))));
        out.push(text(format!("{}: {}", tr("Modified"), date(meta.modified().ok()))));
        out.push(text(format!("{}: {}", tr("Owner"), user_name(meta.uid()))));
        out.push(text(format!("{}: {}", tr("Permissions"), permissions(meta.mode()))));
        out.push(text(""));
        out.push(buttons(&[("cancel", tr("Close"))]));
        out
    }
}

impl App for Files {
    fn title(&self) -> String {
        let name = match (&self.mode, &self.here) {
            (Mode::Viewing { title, .. }, _) => title.into(),
            (_, Location::Folder(p)) => file_name(p),
            (_, Location::Trash) => tr("Trash").into(),
        };
        trf("{name} - Files", &[("name", &name)])
    }

    fn size(&self) -> (u16, u16) {
        (94, 24)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle.clone());
        let (news, root, watched) = (self.news.clone(), self.root.clone(), self.watched.clone());
        std::thread::spawn(move || {
            let changed = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            let (mut disks, mut folder) = (None, (PathBuf::new(), None));
            // Only reads small files, and nothing else until one of them changes.
            loop {
                let now = drives::fingerprint(&root);
                if disks.as_ref() != Some(&now) {
                    disks = Some(now);
                    news.lock().unwrap().push(News::Drives(drives::list(&root)));
                    handle.wake("");
                }
                let path = watched.lock().unwrap().clone();
                let now = (path.clone(), changed(&path));
                if now != folder {
                    if folder.0 == path {
                        news.lock().unwrap().push(News::Changed(path));
                        handle.wake("");
                    }
                    folder = now;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    fn can_close(&mut self) -> bool {
        if self.busy {
            if let Some(h) = &self.handle {
                h.notify(tr("Work in progress. Close again to interrupt it."));
            }
        }
        !self.busy
    }

    fn update(&mut self, ev: Event) {
        let browsing = matches!(self.mode, Mode::Browse);
        let current = |key: &str| key == self.generation.to_string();
        let current_side = |key: &str| key == self.side_generation.to_string();
        match ev {
            Event::Resize { width, .. } => self.width = width,
            Event::Select {
                id, index, key, marked, ..
            } if id == "files" && current(&key) => {
                self.current = index;
                self.marked = marked;
                if browsing && !self.busy {
                    self.status = Ok(String::new());
                }
            }
            Event::Activate { id, index, key } if id == "files" && current(&key) && browsing => {
                self.current = index;
                self.open();
            }
            Event::Context {
                id, index, key, marked, ..
            } if id == "files" && current(&key) && browsing => {
                self.current = index.unwrap_or(self.current);
                self.marked = marked;
                self.menu(self.context_menu(index.is_some()));
            }
            Event::Header { column, .. } => {
                if let Some(by) = [By::Name, By::Size, By::Kind, By::Time].get(column) {
                    self.sort_by(*by);
                }
            }
            Event::Activate { id, index, key } if id == "side" && current_side(&key) => {
                // The row stays marked where we are, even if this fails.
                self.side_generation += 1;
                match self.side.get(index).map(|(_, t)| t.clone()) {
                    Some(Target::Go(to)) => self.go(to, None),
                    Some(Target::Drive(d)) => self.open_drive(d),
                    _ => {}
                }
            }
            Event::Context { id, index, key, .. } if id == "side" && current_side(&key) => {
                self.side_generation += 1;
                let target = index.and_then(|i| self.side.get(i)).map(|(_, t)| t.clone());
                if let Some(Target::Drive(d)) = target {
                    let open = if d.mount.is_some() {
                        tr("Open")
                    } else {
                        tr("Mount and open")
                    };
                    let mut menu = vec![MenuItem::new("drive_open", open, "")];
                    if d.mount.is_some() && d.removable {
                        menu.push(MenuItem::new("drive_eject", tr("Eject"), ""));
                    }
                    self.chosen = Some(d);
                    self.menu(menu);
                }
            }
            Event::Button { id } => self.action(&id),
            Event::Change { value: v, .. } => match &mut self.mode {
                Mode::Naming { value, error, .. } => {
                    *value = v;
                    error.clear();
                }
                Mode::Address(value) => *value = v,
                _ => {}
            },
            Event::Submit { id, value: v } => match &mut self.mode {
                Mode::Naming { value, .. } if id == "name" => {
                    *value = v;
                    self.name_done();
                }
                Mode::Address(value) if id == "address" => {
                    *value = v;
                    self.address_done();
                }
                _ => {}
            },
            Event::Key { key } if browsing => match key.as_str() {
                "Backspace" | "Alt+Up" => self.up(),
                "Alt+Left" => self.go_history(true),
                "Alt+Right" => self.go_history(false),
                "Alt+Home" => self.action("home"),
                "Alt+Enter" => self.action("properties"),
                "Shift+F10" => self.menu(self.context_menu(!self.marked.is_empty())),
                "Delete" => self.action("delete"),
                "F2" => self.action("rename"),
                "F5" => self.reload(),
                "F7" => self.action("mkdir"),
                "Ctrl+c" => self.grab(false),
                "Ctrl+x" => self.grab(true),
                "Ctrl+v" => self.paste(),
                "Ctrl+h" => self.action("hidden"),
                "Ctrl+l" => self.action("address"),
                k if k.chars().count() == 1 => self.jump(k),
                _ => {}
            },
            Event::Key { key } if key == "Esc" => self.mode = Mode::Browse,
            Event::Wake { .. } => {
                let news = std::mem::take(&mut *self.news.lock().unwrap());
                news.into_iter().for_each(|n| self.hear(n));
            }
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        let off = |id: &str, label: &str, on: bool| Button {
            id: id.into(),
            label: label.into(),
            disabled: !on,
        };
        let navigation = Widget::Buttons {
            items: vec![
                off("back", "←", !self.back.is_empty()),
                off("forward", "→", !self.forward.is_empty()),
                off("up", "↑", self.can_go_up()),
                off("refresh", "↻", true),
            ],
            autofocus: false,
        };
        let address = match &self.mode {
            Mode::Address(value) => input("address", value),
            _ => self.crumbs(),
        };
        let side = list("side", self.side.iter().map(|(i, _)| i.clone()))
            .selected(self.side_selected())
            .key(self.side_generation.to_string())
            .click_opens();
        let main = match &self.mode {
            Mode::Viewing { title, lines } => vec![
                row(vec![
                    (0, vec![styled(title, Style::Strong)]),
                    (12, vec![buttons(&[("cancel", tr("Close"))])]),
                ]),
                list("text", lines.iter().map(String::as_str)),
            ],
            Mode::Properties { path, inside } => self.properties_view(path, *inside),
            _ => vec![self.table()],
        };
        let mut out = vec![
            buttons(&[
                ("menu_file", tr("File")),
                ("menu_edit", tr("Edit")),
                ("menu_view", tr("View")),
                ("menu_go", tr("Go")),
            ]),
            row(vec![(NAVIGATION_WIDTH, vec![navigation]), (0, vec![address])]),
            row(vec![(SIDE_WIDTH, vec![side]), (0, main)]),
        ];
        match &self.mode {
            Mode::Naming { target, value, error } => {
                out.push(text(match target {
                    Some(p) => trf("New name for \"{name}\":", &[("name", &file_name(p))]),
                    None => tr("Name of the new folder:").into(),
                }));
                out.push(input("name", value));
                if !error.is_empty() {
                    out.push(styled(error, Style::Error));
                }
                out.push(buttons(&[("name_ok", tr("OK")), ("cancel", tr("Cancel"))]));
            }
            Mode::Confirm(danger) => {
                let (question, yes) = match danger {
                    Danger::Trash(paths) => (
                        match &paths[..] {
                            [one] => trf("Move \"{name}\" to the trash?", &[("name", &file_name(one))]),
                            all => trf("Move {n} items to the trash?", &[("n", &all.len())]),
                        },
                        tr("Move to trash"),
                    ),
                    Danger::Purge(items) => (
                        trf(
                            "Delete {n} items forever? This cannot be undone.",
                            &[("n", &items.len())],
                        ),
                        tr("Delete forever"),
                    ),
                };
                out.push(styled(question, Style::Strong));
                // Enter confirms what can be undone, and cancels what cannot.
                let (yes, no) = (("yes", yes), ("cancel", tr("Cancel")));
                let undoable = matches!(danger, Danger::Trash(_));
                let order = if undoable { [yes, no] } else { [no, yes] };
                out.push(buttons(&order).autofocus());
            }
            _ => out.push(self.status_line()),
        }
        out
    }
}

fn main() {
    tiriva_kit::i18n::init("files", LOCALES);
    let dir = std::env::args_os().nth(1).map_or_else(home, PathBuf::from);
    tiriva_kit::run(Files::new(std::fs::canonicalize(&dir).unwrap_or(dir)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_are_complete() {
        let sources = [
            include_str!("main.rs"),
            include_str!("drives.rs"),
            include_str!("kinds.rs"),
            include_str!("ops.rs"),
        ];
        assert_eq!(tiriva_kit::i18n::audit(&sources, LOCALES), Vec::<String>::new());
    }

    #[test]
    fn permission_letters() {
        assert_eq!(permissions(0o100750), "rwxr-x---");
        assert_eq!(permissions(0o644), "rw-r--r--");
    }

    #[test]
    fn history_and_changes_from_outside() {
        let dir = std::env::temp_dir().join(format!("tiriva-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/deep")).unwrap();
        std::fs::write(dir.join("b.txt"), "x").unwrap();
        let mut f = Files::new(dir.clone());
        f.open(); // "a" comes first
        f.open();
        assert_eq!(f.folder(), Some(dir.join("a/deep").as_path()));
        f.go_history(true);
        f.go_history(true);
        assert_eq!(f.folder(), Some(dir.as_path()));
        f.go_history(false);
        assert_eq!(f.folder(), Some(dir.join("a").as_path()));
        f.up();
        assert!(f.forward.is_empty() && f.entries[f.current].name == "a");

        // A change elsewhere in the folder keeps the selection of several.
        f.marked = vec![0, 1];
        std::fs::write(dir.join("b.txt"), "xyz").unwrap();
        f.reload();
        assert_eq!((f.marked.len(), f.entries[1].size), (2, 3));
        // The folder going away takes us to the closest one still there.
        f.open();
        f.open();
        std::fs::remove_dir_all(dir.join("a")).unwrap();
        f.reload();
        assert_eq!(f.folder(), Some(dir.as_path()));
        assert!(f.status.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
