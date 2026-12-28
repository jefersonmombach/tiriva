//! The programs installed: graphical and terminal ones, from the `.desktop`
//! files every Linux desktop shares, and the apps made for Tiriva.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tiriva_kit::i18n::tr;
use tiriva_kit::{manifest, paths, Color};

#[derive(Debug, Clone, PartialEq)]
pub enum Run {
    /// A graphical program, and the folder it wants to start in.
    Graphical(Vec<String>, Option<PathBuf>),
    /// A program that needs a terminal.
    Terminal(Vec<String>),
    /// An app made for Tiriva.
    App(Vec<String>),
}

/// The categories of the menu, as in other Linux desktops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Group {
    Accessories,
    Development,
    Education,
    Games,
    Graphics,
    Internet,
    Multimedia,
    Office,
    Science,
    Settings,
    System,
    Tiriva,
    Other,
}

impl Group {
    pub const ALL: [Group; 13] = [
        Group::Accessories,
        Group::Development,
        Group::Education,
        Group::Games,
        Group::Graphics,
        Group::Internet,
        Group::Multimedia,
        Group::Office,
        Group::Science,
        Group::Settings,
        Group::System,
        Group::Tiriva,
        Group::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Accessories => tr("Accessories"),
            Group::Development => tr("Development"),
            Group::Education => tr("Education"),
            Group::Games => tr("Games"),
            Group::Graphics => tr("Graphics"),
            Group::Internet => tr("Internet"),
            Group::Multimedia => tr("Multimedia"),
            Group::Office => tr("Office"),
            Group::Science => tr("Science"),
            Group::Settings => tr("Settings"),
            Group::System => tr("System"),
            Group::Tiriva => "Tiriva",
            Group::Other => tr("Other"),
        }
    }

    pub fn icon(self) -> (&'static str, Color) {
        let (icon, color) = match self {
            Group::Accessories => ("◆", 6),
            Group::Development => ("λ", 2),
            Group::Education => ("✦", 4),
            Group::Games => ("♠", 1),
            Group::Graphics => ("▨", 5),
            Group::Internet => ("◎", 4),
            Group::Multimedia => ("♪", 6),
            Group::Office => ("▤", 3),
            Group::Science => ("∑", 4),
            Group::Settings => ("⚙", 8),
            Group::System => ("▣", 2),
            Group::Tiriva => ("■", 4),
            Group::Other => ("●", 8),
        };
        (icon, Color::Index(color))
    }
}

/// The groups of a program, from the main categories of the freedesktop.org
/// menu standard. The same ones Xfce and the others go by.
fn groups(categories: &str) -> Vec<Group> {
    let mut out = vec![];
    for c in categories.split(';') {
        let group = match c {
            "Utility" | "Accessibility" => Group::Accessories,
            "Development" => Group::Development,
            "Education" => Group::Education,
            "Game" => Group::Games,
            "Graphics" => Group::Graphics,
            "Network" => Group::Internet,
            "AudioVideo" | "Audio" | "Video" => Group::Multimedia,
            "Office" => Group::Office,
            "Science" => Group::Science,
            "Settings" => Group::Settings,
            "System" | "Emulator" => Group::System,
            _ => continue,
        };
        if !out.contains(&group) {
            out.push(group);
        }
    }
    if out.is_empty() {
        out.push(Group::Other);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Remembers it from one time to the next.
    pub id: String,
    pub name: String,
    pub note: String,
    /// Other words that should find it.
    pub words: String,
    pub icon: String,
    pub color: Color,
    /// Where it is in the menu. A program may be in several places.
    pub groups: Vec<Group>,
    /// Opens web pages.
    pub browser: bool,
    pub run: Run,
}

/// The `[Desktop Entry]` part of a file, as keys and values.
fn section(text: &str) -> HashMap<&str, &str> {
    let lines = text.lines().map(str::trim);
    let lines = lines.skip_while(|l| *l != "[Desktop Entry]").skip(1);
    let lines = lines.take_while(|l| !l.starts_with('['));
    lines
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim_end(), v.trim_start()))
        .collect()
}

/// Undoes `\s`, `\n` and the like.
fn unescape(s: &str) -> String {
    let (mut out, mut chars) = (String::new(), s.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(c) => out.extend(['\\', c]),
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

/// Splits a command into arguments, without the codes that stand for files.
fn arguments(exec: &str, name: &str, file: &Path) -> Vec<String> {
    let (mut out, mut arg) = (vec![], String::new());
    let (mut started, mut quoted) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => arg.extend(chars.next()),
            ' ' if !quoted => {
                if started {
                    out.push(std::mem::take(&mut arg));
                }
                started = false;
            }
            '%' => match chars.next() {
                Some('%') => {
                    arg.push('%');
                    started = true;
                }
                Some('c') => {
                    arg.push_str(name);
                    started = true;
                }
                Some('k') => {
                    arg.push_str(&file.to_string_lossy());
                    started = true;
                }
                _ => {} // files to open, or an icon
            },
            c => {
                arg.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(arg);
    }
    out
}

pub fn installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// A picture for the kind of program. The first category that says something wins.
fn look(categories: &str) -> (&'static str, Color) {
    let looks = categories.split(';').filter_map(|c| {
        Some(match c {
            "WebBrowser" | "Email" | "Network" | "Chat" | "InstantMessaging" => ("◎", 4),
            "Audio" | "AudioVideo" | "Music" => ("♪", 6),
            "Video" | "Player" => ("►", 5),
            "Graphics" | "Photography" | "2DGraphics" => ("▨", 5),
            "Office" | "TextEditor" | "WordProcessor" => ("▤", 3),
            "Development" | "IDE" => ("λ", 2),
            "Game" => ("♠", 1),
            "Settings" | "HardwareSettings" | "DesktopSettings" => ("⚙", 8),
            "FileManager" | "FileTools" => ("■", 3),
            "TerminalEmulator" => ("$", 0),
            "Education" | "Science" => ("✦", 4),
            "System" | "Monitor" => ("▣", 2),
            "Utility" => ("◆", 6),
            _ => return None,
        })
    });
    // A more exact category often comes after a general one.
    let general = |l: &(&str, u8)| matches!(l.0, "◆" | "▣");
    let all: Vec<_> = looks.collect();
    let (icon, color) = all
        .iter()
        .find(|l| !general(l))
        .or(all.first())
        .copied()
        .unwrap_or(("●", 8));
    (icon, Color::Index(color))
}

/// Reads a `.desktop` file. `None` if it is not meant to be shown here.
/// `desktops` are the names this desktop goes by.
fn parse(text: &str, id: &str, file: &Path, language: &str, desktops: &[String]) -> Option<Entry> {
    let keys = section(text);
    let get = |k: &str| keys.get(k).map(|v| unescape(v)).unwrap_or_default();
    // "Name[pt_BR]", then "Name[pt]", then "Name".
    let translated = |k: &str| {
        let full = language.replace('-', "_");
        let short = full.split('_').next().unwrap_or("").to_string();
        let find = |l: &str| keys.get(format!("{k}[{l}]").as_str()).map(|v| unescape(v));
        find(&full).or_else(|| find(&short)).unwrap_or_else(|| get(k))
    };
    let yes = |k: &str| get(k) == "true";
    let listed = |k: &str| get(k).split(';').any(|d| desktops.iter().any(|mine| mine == d));
    let shown = keys.get("Type") == Some(&"Application")
        && !yes("NoDisplay")
        && !yes("Hidden")
        && (!keys.contains_key("OnlyShowIn") || listed("OnlyShowIn"))
        && !listed("NotShowIn");
    if !shown || keys.get("TryExec").is_some_and(|p| !installed(&unescape(p))) {
        return None;
    }
    let name = translated("Name");
    let args = arguments(&get("Exec"), &name, file);
    if name.is_empty() || args.is_empty() {
        return None;
    }
    let (generic, comment) = (translated("GenericName"), translated("Comment"));
    let program = args[0].rsplit('/').next().unwrap_or("").to_string();
    let categories = get("Categories");
    let (icon, color) = look(&categories);
    let folder = Some(PathBuf::from(get("Path"))).filter(|p| p.is_dir());
    Some(Entry {
        id: id.into(),
        words: format!("{generic} {} {program}", translated("Keywords").replace(';', " ")),
        note: if comment.is_empty() { generic } else { comment },
        name,
        icon: icon.into(),
        color,
        groups: groups(&categories),
        browser: categories.split(';').any(|c| c == "WebBrowser"),
        run: if yes("Terminal") {
            Run::Terminal(args)
        } else {
            Run::Graphical(args, folder)
        },
    })
}

/// Files in a folder and the ones inside it, with the name each goes by:
/// `kde/foo.desktop` is `kde-foo.desktop`.
fn desktop_files(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<(String, PathBuf)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if path.is_dir() {
            if depth < 4 {
                desktop_files(&path, &format!("{prefix}{name}-"), depth + 1, out);
            }
        } else if name.ends_with(".desktop") {
            out.push((format!("{prefix}{name}"), path));
        }
    }
}

/// Every program, by name.
pub fn all(language: &str) -> Vec<Entry> {
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let desktops: Vec<String> = desktops
        .split(':')
        .filter(|d| !d.is_empty())
        .map(String::from)
        .collect();
    let mut dirs = paths::data();
    // Flatpak and Snap keep theirs apart, and not every session knows of it.
    dirs.push(paths::home().join(".local/share/flatpak/exports/share"));
    dirs.push("/var/lib/flatpak/exports/share".into());
    let mut files = vec![];
    for dir in dirs {
        desktop_files(&dir.join("applications"), "", 0, &mut files);
    }
    desktop_files(Path::new("/var/lib/snapd/desktop/applications"), "", 0, &mut files);
    // The first file with a name replaces the others, even to hide them.
    let mut seen = HashSet::new();
    files.retain(|(id, _)| seen.insert(id.clone()));
    let mut out: Vec<Entry> = files
        .iter()
        .filter_map(|(id, path)| parse(&std::fs::read_to_string(path).ok()?, id, path, language, &desktops))
        .collect();

    for m in manifest::discover().0 {
        if m.hidden || m.menu {
            continue;
        }
        out.push(Entry {
            id: format!("tiriva:{}", m.exec.join(" ")),
            name: m.name,
            note: m.comment,
            words: format!("tiriva {}", m.exec[0]),
            icon: if m.icon.is_empty() { "■".into() } else { m.icon },
            color: Color::Index(4),
            groups: vec![Group::Tiriva],
            browser: false,
            run: Run::App(m.exec),
        });
    }
    out.sort_by_cached_key(|e| crate::search::fold(&e.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIREFOX: &str = "\
# comment
[Desktop Entry]
Type=Application
Name=Firefox
Name[pt]=Raposa
Name[pt_BR]=Raposa de Fogo
GenericName=Web Browser
Comment=Browse the web
Keywords=Internet;WWW;
Exec=env X=\"a \\\\\"b\" firefox --name=%c %u 100%%
Categories=Utility;Network;WebBrowser;
[Desktop Action new]
Name=New window
Exec=firefox --new
";

    fn read(text: &str, language: &str) -> Option<Entry> {
        parse(text, "x", Path::new("/x.desktop"), language, &["GNOME".into()])
    }

    #[test]
    fn a_program() {
        let e = read(FIREFOX, "pt-BR").unwrap();
        assert_eq!(
            (e.name.as_str(), e.note.as_str(), e.icon.as_str()),
            ("Raposa de Fogo", "Browse the web", "◎")
        );
        let args = ["env", "X=a \"b", "firefox", "--name=Raposa de Fogo", "100%"];
        assert_eq!(e.run, Run::Graphical(args.map(String::from).into(), None));
        assert!(e.words.contains("Internet WWW"));
        assert_eq!(read(FIREFOX, "pt-PT").unwrap().name, "Raposa");
        assert_eq!(read(FIREFOX, "es").unwrap().name, "Firefox");
        let e = read(&FIREFOX.replace("Name=Firefox", "Name=F\nTerminal=true"), "en").unwrap();
        assert!(matches!(e.run, Run::Terminal(_)));
    }

    #[test]
    fn categories() {
        assert_eq!(
            read(FIREFOX, "en").unwrap().groups,
            [Group::Accessories, Group::Internet]
        );
        assert_eq!(groups("GTK;Audio;AudioVideo;Player;"), [Group::Multimedia]);
        assert_eq!(groups("X-Something;"), [Group::Other]);
        assert_eq!(groups(""), [Group::Other]);
    }

    #[test]
    fn programs_left_out() {
        for line in [
            "NoDisplay=true",
            "Hidden=true",
            "OnlyShowIn=KDE;XFCE;",
            "NotShowIn=GNOME;",
            "TryExec=/no/such/program",
        ] {
            let text = FIREFOX.replace("Name=Firefox", &format!("Name=Firefox\n{line}"));
            assert_eq!(read(&text, "en"), None, "{line}");
        }
        let text = FIREFOX.replace("Name=Firefox", "Name=Firefox\nOnlyShowIn=GNOME;");
        assert!(read(&text, "en").is_some());
        // Nothing to compare with, as in a remote terminal: only the general ones.
        let alone = |text: &str| parse(text, "x", Path::new("/x"), "en", &[]);
        assert!(alone(FIREFOX).is_some() && alone(&text).is_none());
        assert_eq!(read(&FIREFOX.replace("=Application", "=Link"), "en"), None);
    }
}
