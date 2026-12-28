//! The main menu: favorites, recent programs, all of them, and categories. In
//! the style of the Whisker menu of Xfce.

use crate::entries::{self, Entry, Group, Run};
use crate::{memory, run, search};
use tiriva_kit::i18n::{self, tr, trf};
use tiriva_kit::{buttons, input, io_error, list, row, styled};
use tiriva_kit::{App, Color, Event, Frame, Handle, Item, MenuItem, Style, Widget};

const SIDE_WIDTH: u16 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Section {
    Favorites,
    Recent,
    All,
    Group(Group),
}

pub struct Menu {
    handle: Option<Handle>,
    entries: Vec<Entry>,
    /// The sections on the side. `None` is the line between them.
    sections: Vec<Option<Section>>,
    section: Section,
    typed: String,
    /// Changes to empty the search field.
    search_key: u32,
    /// Positions in `entries` of what is on the list.
    shown: Vec<usize>,
    /// What was typed is itself a command that can be run.
    command: bool,
    current: usize,
    /// Changes with every new list.
    generation: u32,
    favorites: Vec<String>,
    recent: Vec<String>,
    error: String,
}

/// Favorites for someone who has not chosen any: files, terminal and browser.
fn first_favorites(all: &[Entry]) -> Vec<String> {
    let app = |name: &str| {
        let mine = |e: &&Entry| matches!(&e.run, Run::App(args) if args[0] == name);
        all.iter().find(mine)
    };
    let browser = all.iter().find(|e| e.browser);
    let chosen = [app("tiriva-files"), app("tiriva-terminal"), browser];
    chosen.into_iter().flatten().map(|e| e.id.clone()).collect()
}

impl Menu {
    pub fn new() -> Self {
        let entries = entries::all(i18n::language());
        let used = |g: &Group| entries.iter().any(|e| e.groups.contains(g));
        let main = [Section::Favorites, Section::Recent, Section::All].map(Some);
        let groups = Group::ALL.into_iter().filter(used).map(|g| Some(Section::Group(g)));
        let sections = main.into_iter().chain([None]).chain(groups).collect();
        let favorites = memory::favorites().unwrap_or_else(|| first_favorites(&entries));
        let mut m = Menu {
            handle: None,
            sections,
            section: if favorites.is_empty() {
                Section::All
            } else {
                Section::Favorites
            },
            typed: String::new(),
            search_key: 0,
            shown: vec![],
            command: false,
            current: 0,
            generation: 0,
            favorites,
            recent: memory::recent(),
            error: String::new(),
            entries,
        };
        m.list();
        m
    }

    /// Fills the list with what was searched or with the chosen section.
    fn list(&mut self) {
        let position = |id: &String| self.entries.iter().position(|e| e.id == *id);
        let all = || 0..self.entries.len();
        self.shown = if !self.typed.trim().is_empty() {
            search::find(&self.entries, &self.typed, &memory::used())
        } else {
            match self.section {
                Section::Favorites => self.favorites.iter().filter_map(position).collect(),
                Section::Recent => self.recent.iter().filter_map(position).collect(),
                Section::All => all().collect(),
                Section::Group(g) => all().filter(|i| self.entries[*i].groups.contains(&g)).collect(),
            }
        };
        let program = self.typed.split_whitespace().next();
        self.command = self.shown.is_empty() && program.is_some_and(entries::installed);
        self.current = 0;
        self.generation += 1;
        self.error.clear();
    }

    fn choose(&mut self, index: usize) {
        let Some(Some(section)) = self.sections.get(index) else {
            return;
        };
        self.section = *section;
        if !self.typed.is_empty() {
            self.typed.clear();
            self.search_key += 1;
        }
        self.list();
    }

    fn selected(&self) -> Option<&Entry> {
        self.shown.get(self.current).map(|i| &self.entries[*i])
    }

    fn launch(&mut self) {
        let Some(handle) = self.handle.clone() else { return };
        if self.command {
            run::command(&self.typed, &handle);
        } else {
            let Some(e) = self.selected() else { return };
            if let Err(error) = run::open(e, &handle) {
                self.error = error;
                return;
            }
            if memory::preferences().remember {
                if let Err(e) = memory::opened(&e.id) {
                    eprintln!("{e}");
                }
            }
        }
        handle.quit();
    }

    /// Changes the favorites, and stays on the same program if it is still there.
    fn change_favorites(&mut self, change: impl FnOnce(&mut Vec<String>, String)) {
        let Some(id) = self.selected().map(|e| e.id.clone()) else {
            return;
        };
        change(&mut self.favorites, id.clone());
        let saved = memory::save_favorites(&self.favorites);
        let at = self.current;
        self.list();
        let still = self.shown.iter().position(|i| self.entries[*i].id == id);
        self.current = still.unwrap_or(at.min(self.shown.len().saturating_sub(1)));
        if let Err(e) = saved {
            self.error = trf("Could not save: {error}", &[("error", &io_error(&e))]);
        }
    }

    fn button(&mut self, id: &str) {
        match id {
            "quit" => {
                if let Some(h) = &self.handle {
                    h.exit();
                }
            }
            "open" => self.launch(),
            "add" => self.change_favorites(|f, id| {
                if !f.contains(&id) {
                    f.push(id);
                }
            }),
            "remove" => self.change_favorites(|f, id| f.retain(|x| *x != id)),
            "up" => self.change_favorites(|f, id| {
                if let Some(i) = f.iter().position(|x| *x == id).filter(|i| *i > 0) {
                    f.swap(i, i - 1);
                }
            }),
            "down" => self.change_favorites(|f, id| {
                if let Some(i) = f.iter().position(|x| *x == id).filter(|i| i + 1 < f.len()) {
                    f.swap(i, i + 1);
                }
            }),
            _ => {}
        }
    }

    fn context(&self) {
        let (Some(handle), Some(e)) = (&self.handle, self.selected()) else {
            return;
        };
        let mut menu = vec![MenuItem::new("open", tr("Open"), "Enter"), MenuItem::divider()];
        let place = self.favorites.iter().position(|f| *f == e.id);
        menu.push(match place {
            None => MenuItem::new("add", tr("Add to favorites"), ""),
            Some(_) => MenuItem::new("remove", tr("Remove from favorites"), ""),
        });
        if let (Some(i), Section::Favorites, true) = (place, self.section, self.typed.is_empty()) {
            menu.push(MenuItem::new("up", tr("Move up"), "").enabled(i > 0));
            menu.push(MenuItem::new("down", tr("Move down"), "").enabled(i + 1 < self.favorites.len()));
        }
        handle.menu(menu);
    }

    fn side(&self) -> Widget {
        let item = |s: &Option<Section>| {
            let (label, (icon, color)) = match s {
                None => {
                    return Item {
                        text: "─".repeat(SIDE_WIDTH as usize - 2),
                        heading: true,
                        ..Item::default()
                    }
                }
                Some(Section::Favorites) => (tr("Favorites"), ("★", Color::Index(3))),
                Some(Section::Recent) => (tr("Recent"), ("↺", Color::Index(4))),
                Some(Section::All) => (tr("All programs"), ("▦", Color::Index(8))),
                Some(Section::Group(g)) => (g.label(), g.icon()),
            };
            Item {
                text: label.into(),
                icon: icon.into(),
                color: Some(color),
                ..Item::default()
            }
        };
        let selected = self.sections.iter().position(|s| *s == Some(self.section));
        list("sections", self.sections.iter().map(item))
            .selected(selected.unwrap_or(0))
            .click_opens()
    }
}

impl App for Menu {
    fn title(&self) -> String {
        tr("Menu").into()
    }

    fn size(&self) -> (u16, u16) {
        // Every section fits without scrolling, when the screen is tall enough.
        (66, (self.sections.len() as u16 + 6).max(24))
    }

    fn frame(&self) -> Frame {
        Frame::Menu
    }

    fn start(&mut self, handle: Handle) {
        self.handle = Some(handle);
    }

    fn update(&mut self, ev: Event) {
        let current = |key: &str| key == self.generation.to_string();
        match ev {
            Event::Change { value, .. } => {
                self.typed = value;
                self.list();
            }
            Event::Submit { value, .. } => {
                // Typing and pressing Enter may arrive together.
                if value != self.typed {
                    self.typed = value;
                    self.list();
                }
                self.launch();
            }
            // With the arrows, the list follows without having to press Enter.
            Event::Select { id, index, .. } | Event::Activate { id, index, .. } if id == "sections" => {
                self.choose(index);
            }
            Event::Select { index, key, .. } if current(&key) => {
                self.current = index;
                self.error.clear();
            }
            Event::Activate { index, key, .. } if current(&key) => {
                self.current = index;
                self.launch();
            }
            Event::Context {
                id,
                index: Some(index),
                key,
                ..
            } if id == "programs" && current(&key) && !self.command => {
                self.current = index;
                self.context();
            }
            Event::Button { id } => self.button(&id),
            Event::Key { key } => match (key.as_str(), &self.handle) {
                ("Esc", Some(h)) => h.quit(),
                ("Shift+F10", _) if !self.command => self.context(),
                _ => {}
            },
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        let items: Vec<Item> = if self.command {
            vec![run::command_item(&self.typed)]
        } else {
            self.shown.iter().map(|i| run::item(&self.entries[*i])).collect()
        };
        let status = if !self.error.is_empty() {
            styled(&self.error, Style::Error)
        } else if !items.is_empty() {
            styled(tr("Right click on a program to change the favorites"), Style::Dim)
        } else if self.typed.is_empty() {
            styled(tr("Nothing here yet"), Style::Dim)
        } else {
            styled(tr("Nothing found"), Style::Dim)
        };
        let programs = list("programs", items)
            .selected(self.current)
            .key(self.generation.to_string());
        let quit = tr("Quit");
        let search = tr("Search:");
        let field = input("search", &self.typed)
            .moves("programs")
            .key(self.search_key.to_string());
        let user = std::env::var("USER").unwrap_or_default();
        vec![
            row(vec![
                (0, vec![styled(user, Style::Strong)]),
                (quit.chars().count() as u16 + 2, vec![buttons(&[("quit", quit)])]),
            ]),
            row(vec![
                (search.chars().count() as u16, vec![styled(search, Style::Dim)]),
                (0, vec![field]),
            ]),
            styled("", Style::Normal),
            row(vec![(SIDE_WIDTH, vec![self.side()]), (0, vec![programs])]),
            status,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, groups: &[Group], browser: bool, run: Run) -> Entry {
        Entry {
            id: id.into(),
            name: id.into(),
            note: String::new(),
            words: String::new(),
            icon: String::new(),
            color: Color::Index(0),
            groups: groups.into(),
            browser,
            run,
        }
    }

    #[test]
    fn favorites_to_begin_with() {
        let app = |name: &str| Run::App(vec![name.into()]);
        let graphical = || Run::Graphical(vec!["x".into()], None);
        let all = [
            entry("web", &[Group::Internet], true, graphical()),
            entry("mail", &[Group::Internet], false, graphical()),
            entry("terminal", &[Group::Tiriva], false, app("tiriva-terminal")),
            entry("files", &[Group::Tiriva], false, app("tiriva-files")),
        ];
        assert_eq!(first_favorites(&all), ["files", "terminal", "web"]);
        assert_eq!(first_favorites(&all[1..2]), Vec::<String>::new());
    }
}
