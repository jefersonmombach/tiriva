//! Application finder: type to find a program, Enter to open it. With `--menu`
//! it is the main menu instead, with favorites and categories.

mod entries;
mod memory;
mod menu;
mod run;
mod search;

use entries::{Entry, Run};
use memory::Preferences;
use std::collections::HashMap;
use tiriva_kit::i18n::{self, tr, trf};
use tiriva_kit::{buttons, input, io_error, list, row, styled};
use tiriva_kit::{App, Event, Handle, Item, Style, Widget};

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

/// The finder has no use for finding itself.
fn own_left_out(mut all: Vec<Entry>) -> Vec<Entry> {
    all.retain(|e| !matches!(&e.run, Run::App(args) if args[0] == "tiriva-finder"));
    all
}

impl Finder {
    fn new() -> Self {
        let mut f = Finder {
            handle: None,
            entries: own_left_out(entries::all(i18n::language())),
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
            run::command(&self.typed, &handle);
        } else {
            let Some(e) = self.found.get(self.current).map(|i| &self.entries[*i]) else {
                return;
            };
            if let Err(error) = run::open(e, &handle) {
                self.error = error;
                return;
            }
            if self.preferences.remember {
                *self.used.entry(e.id.clone()).or_default() += 1;
                if let Err(e) = memory::opened(&e.id) {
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
                if let Err(e) = memory::forget() {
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
            vec![run::command_item(&self.typed)]
        } else {
            let entries = self.found.iter().map(|i| &self.entries[*i]);
            entries.map(run::item).collect()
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
    // Two faces of the same list of programs.
    if std::env::args().nth(1).is_some_and(|a| a == "--menu") {
        tiriva_kit::run(menu::Menu::new());
    } else {
        tiriva_kit::run(Finder::new());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        let sources = [
            include_str!("main.rs"),
            include_str!("menu.rs"),
            include_str!("run.rs"),
            include_str!("entries.rs"),
        ];
        assert_eq!(super::i18n::audit(&sources, super::LOCALES), Vec::<String>::new());
    }
}
