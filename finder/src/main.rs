//! Application finder: type to find a program, Enter to open it.

mod entries;
mod memory;
mod search;

use entries::{Entry, Run};
use memory::Preferences;
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use tiriva_kit::i18n::{self, tr, trf};
use tiriva_kit::{buttons, input, io_error, list, paths, row, styled};
use tiriva_kit::{App, Color, Event, Handle, Item, Style, Widget};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];

struct Finder {
    handle: Option<Handle>,
    entries: Vec<Entry>,
    typed: String,
    /// Positions in `entries` of what is on the list.
    found: Vec<usize>,
    /// What was typed is itself a command that can be run.
    command: bool,
    current: usize,
    /// Changes with every new list.
    generation: u32,
    used: HashMap<String, u32>,
    preferences: Preferences,
    /// Showing the preferences instead of the programs.
    choosing: bool,
    error: String,
}

/// Starts a graphical program on its own, so it outlives us and Tiriva.
fn start(args: &[String], folder: Option<&std::path::Path>) -> std::io::Result<()> {
    let home = paths::home();
    let mut child = Command::new(&args[0])
        .args(&args[1..])
        .current_dir(folder.unwrap_or(&home))
        .env_remove("TIRIVA_PROTOCOL")
        .env_remove("TIRIVA_LANG")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

impl Finder {
    fn new() -> Self {
        let mut f = Finder {
            handle: None,
            entries: entries::all(i18n::language()),
            typed: String::new(),
            found: vec![],
            command: false,
            current: 0,
            generation: 0,
            used: memory::used(),
            preferences: memory::preferences(),
            choosing: false,
            error: String::new(),
        };
        f.search();
        f
    }

    fn search(&mut self) {
        let nothing = HashMap::new();
        let used = if self.preferences.remember {
            &self.used
        } else {
            &nothing
        };
        self.found = search::find(&self.entries, &self.typed, used);
        let program = self.typed.split_whitespace().next();
        self.command = self.found.is_empty() && program.is_some_and(entries::installed);
        self.current = 0;
        self.generation += 1;
        self.error.clear();
    }

    fn launch(&mut self) {
        let Some(handle) = self.handle.clone() else { return };
        if self.command {
            let typed = self.typed.trim();
            let args = ["tiriva-terminal", "sh", "-c", typed].map(String::from);
            handle.launch(typed, &args);
        } else {
            let Some(e) = self.found.get(self.current).map(|i| &self.entries[*i]) else {
                return;
            };
            let done = match &e.run {
                Run::App(args) => {
                    handle.launch(&e.name, args);
                    Ok(())
                }
                Run::Terminal(args) => {
                    let args: Vec<String> = std::iter::once("tiriva-terminal".into()).chain(args.clone()).collect();
                    handle.launch(&e.name, &args);
                    Ok(())
                }
                Run::Graphical(args, folder) => {
                    let screen = |v: &str| std::env::var_os(v).is_some_and(|v| !v.is_empty());
                    if screen("WAYLAND_DISPLAY") || screen("DISPLAY") {
                        start(args, folder.as_deref()).map_err(|e| io_error(&e))
                    } else {
                        Err(tr("there is no graphical screen here").into())
                    }
                }
            };
            if let Err(error) = done {
                let args: i18n::Args = &[("name", &e.name), ("error", &error)];
                self.error = trf("Could not open {name}: {error}", args);
                return;
            }
            if self.preferences.remember {
                *self.used.entry(e.id.clone()).or_default() += 1;
                if let Err(e) = memory::save_used(&self.used) {
                    eprintln!("{e}");
                }
            }
        }
        if self.preferences.close {
            handle.quit();
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Preferences)) {
        change(&mut self.preferences);
        self.error.clear();
        if let Err(e) = memory::save_preferences(self.preferences) {
            self.error = trf("Could not save: {error}", &[("error", &io_error(&e))]);
        }
    }

    fn button(&mut self, id: &str) {
        match id {
            "launch" => self.launch(),
            "preferences" => {
                self.choosing = true;
                self.error.clear();
            }
            "done" => {
                self.choosing = false;
                self.search();
            }
            "close" => self.change(|p| p.close = !p.close),
            "remember" => self.change(|p| p.remember = !p.remember),
            "forget" => {
                self.used.clear();
                self.error.clear();
                if let Err(e) = memory::save_used(&self.used) {
                    self.error = trf("Could not save: {error}", &[("error", &io_error(&e))]);
                }
            }
            _ => {}
        }
    }

    fn preferences_view(&self) -> Vec<Widget> {
        let mark = |on: bool, label: &str| format!("[{}] {label}", if on { "x" } else { " " });
        let p = self.preferences;
        let forget = Widget::Buttons {
            items: vec![tiriva_kit::Button {
                id: "forget".into(),
                label: tr("Forget the programs used").into(),
                disabled: self.used.is_empty(),
            }],
            autofocus: false,
        };
        vec![
            styled(tr("Preferences"), Style::Strong),
            styled("", Style::Normal),
            buttons(&[("close", &mark(p.close, tr("Close after opening a program")))]).autofocus(),
            buttons(&[("remember", &mark(p.remember, tr("Show the most used first")))]),
            styled("", Style::Normal),
            forget,
            styled(&self.error, Style::Error),
            buttons(&[("done", tr("Back"))]),
        ]
    }
}

impl App for Finder {
    fn title(&self) -> String {
        tr("Application Finder").into()
    }

    fn size(&self) -> (u16, u16) {
        (60, 24)
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    fn update(&mut self, ev: Event) {
        let current = |key: &str| key == self.generation.to_string();
        match ev {
            Event::Change { value, .. } => {
                self.typed = value;
                self.search();
            }
            Event::Submit { value, .. } => {
                // Typing and pressing Enter may arrive together.
                if value != self.typed {
                    self.typed = value;
                    self.search();
                }
                self.launch();
            }
            Event::Select { index, key, .. } if current(&key) => {
                self.current = index;
                self.error.clear();
            }
            Event::Activate { index, key, .. } if current(&key) => {
                self.current = index;
                self.launch();
            }
            Event::Button { id } => self.button(&id),
            Event::Key { key } if key == "Esc" => {
                if self.choosing {
                    self.button("done");
                } else if let Some(h) = &self.handle {
                    h.quit();
                }
            }
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        if self.choosing {
            return self.preferences_view();
        }
        let items: Vec<Item> = if self.command {
            vec![Item {
                text: trf("Run \"{command}\"", &[("command", &self.typed.trim())]),
                note: tr("In a terminal window").into(),
                icon: "$".into(),
                color: Some(Color::Index(0)),
                ..Item::default()
            }]
        } else {
            let entries = self.found.iter().map(|i| &self.entries[*i]);
            entries
                .map(|e| Item {
                    text: e.name.clone(),
                    // Keeps the height of the list the same for every search.
                    note: if e.note.is_empty() { " ".into() } else { e.note.clone() },
                    icon: e.icon.clone(),
                    color: Some(e.color),
                    ..Item::default()
                })
                .collect()
        };
        let status = if !self.error.is_empty() {
            styled(&self.error, Style::Error)
        } else if items.is_empty() {
            styled(tr("Nothing found"), Style::Dim)
        } else {
            styled(trf("Programs: {n}", &[("n", &self.found.len())]), Style::Dim)
        };
        let (preferences, launch) = (tr("Preferences"), tr("Launch"));
        let width = |label: &str| label.chars().count() as u16 + 2;
        vec![
            input("search", &self.typed).moves("programs"),
            styled("", Style::Normal),
            list("programs", items).key(self.generation.to_string()),
            status,
            row(vec![
                (width(preferences), vec![buttons(&[("preferences", preferences)])]),
                (0, vec![]),
                (width(launch), vec![buttons(&[("launch", launch)])]),
            ]),
        ]
    }
}

fn main() {
    i18n::init("finder", LOCALES);
    tiriva_kit::run(Finder::new());
}

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        assert_eq!(
            super::i18n::audit(&[include_str!("main.rs")], super::LOCALES),
            Vec::<String>::new()
        );
    }
}
