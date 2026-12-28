//! Choosing a file, to open or to save.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use tiriva_kit::i18n::tr;
use tiriva_kit::{buttons, input, io_error, list, paths, row, styled, text, Color, Item, Style, Widget};

pub struct Picker {
    pub saving: bool,
    dir: PathBuf,
    /// Names, and whether each one is a folder.
    entries: Vec<(String, bool)>,
    typed: String,
    /// Changes to put another text in the field.
    field: u32,
    /// Changes with every new list.
    generation: u32,
    current: usize,
    pub error: String,
}

impl Picker {
    pub fn new(saving: bool, dir: PathBuf, name: &str) -> Self {
        let mut p = Picker {
            saving,
            dir: PathBuf::from("/"),
            entries: vec![],
            typed: name.into(),
            field: 0,
            generation: 0,
            current: 0,
            error: String::new(),
        };
        if !p.enter(&dir) {
            p.enter(&paths::home());
        }
        p.typed = name.into();
        p
    }

    /// Shows another folder. `false` if it cannot be read.
    fn enter(&mut self, dir: &Path) -> bool {
        let dir = fs::canonicalize(dir).unwrap_or(dir.into());
        let found = match fs::read_dir(&dir) {
            Ok(found) => found,
            Err(e) => {
                self.error = io_error(&e);
                return false;
            }
        };
        let entry = |e: fs::DirEntry| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir());
        self.entries = found.flatten().map(entry).collect();
        self.entries
            .sort_by_cached_key(|(name, dir)| (!dir, name.to_lowercase()));
        if dir.parent().is_some() {
            self.entries.insert(0, ("..".into(), true));
        }
        self.dir = dir;
        if !self.saving {
            self.typed.clear();
            self.field += 1;
        }
        self.renew();
        true
    }

    fn renew(&mut self) {
        (self.current, self.generation) = (0, self.generation + 1);
        self.error.clear();
    }

    /// What is on the list: hidden files only for those who ask for them, and
    /// when opening, only what matches what was typed.
    fn shown(&self) -> Vec<&(String, bool)> {
        let typed = if self.saving { "" } else { self.typed.trim() }.to_lowercase();
        let matches = |name: &str| {
            let hidden = name.starts_with('.') && name != "..";
            (!hidden || typed.starts_with('.')) && name.to_lowercase().contains(&typed)
        };
        self.entries.iter().filter(|(name, _)| matches(name)).collect()
    }

    pub fn value(&self) -> &str {
        &self.typed
    }

    pub fn typed(&mut self, value: String) {
        self.typed = value;
        if self.saving {
            self.error.clear();
        } else {
            self.renew();
        }
    }

    pub fn select(&mut self, index: usize, key: &str) {
        if key == self.generation.to_string() {
            self.current = index;
        }
    }

    /// Opens what is on the list. Gives the file, if one was chosen.
    pub fn activate(&mut self, index: usize, key: &str) -> Option<PathBuf> {
        if key != self.generation.to_string() {
            return None;
        }
        let (name, folder) = self.shown().get(index).copied()?.clone();
        let path = self.dir.join(&name);
        if folder {
            self.enter(&path);
            None
        } else if self.saving {
            (self.typed, self.field) = (name, self.field + 1);
            None
        } else {
            Some(path)
        }
    }

    /// Enter on the field, or the button to confirm.
    pub fn submit(&mut self) -> Option<PathBuf> {
        let typed = self.typed.trim().to_string();
        if !self.saving && !typed.contains('/') && typed != "~" {
            let chosen = self.activate(self.current, &self.generation.to_string());
            if self.shown().is_empty() {
                self.error = io_error(&ErrorKind::NotFound.into());
            }
            return chosen;
        }
        if typed.is_empty() {
            return None;
        }
        let path = match typed.strip_prefix('~') {
            Some("") => paths::home(),
            Some(rest) if rest.starts_with('/') => paths::home().join(rest.trim_start_matches('/')),
            _ => self.dir.join(&typed),
        };
        if path.is_dir() {
            self.typed.clear();
            self.field += 1;
            self.enter(&path);
            return None;
        }
        let there = if self.saving {
            path.parent().is_some_and(Path::is_dir)
        } else {
            path.exists()
        };
        if !there {
            self.error = io_error(&ErrorKind::NotFound.into());
            return None;
        }
        Some(path)
    }

    pub fn view(&self) -> Vec<Widget> {
        let item = |(name, folder): &(String, bool)| Item {
            text: name.clone(),
            icon: if *folder { "■" } else { "≡" }.into(),
            color: Some(if *folder {
                Color::Rgb(200, 140, 20)
            } else {
                Color::Index(8)
            }),
            ..Item::default()
        };
        let (title, yes) = if self.saving {
            (tr("Save as"), tr("Save"))
        } else {
            (tr("Open a file"), tr("Open"))
        };
        let label = tr("Name:");
        let field = input("name", &self.typed).key(self.field.to_string());
        let field = if self.saving { field } else { field.moves("entries") };
        let mut out = vec![
            styled(title, Style::Strong),
            text(self.dir.to_string_lossy()),
            row(vec![
                (label.chars().count() as u16, vec![text(label)]),
                (0, vec![field]),
            ]),
            list("entries", self.shown().into_iter().map(item))
                .selected(self.current)
                .key(self.generation.to_string()),
        ];
        if !self.error.is_empty() {
            out.push(styled(&self.error, Style::Error));
        }
        out.push(buttons(&[("pick", yes), ("cancel", tr("Cancel"))]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_and_saving() {
        let dir = std::env::temp_dir().join(format!("tiriva-picker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["Beta.txt", "alpha.txt", ".hidden", "sub/deep.txt"] {
            fs::write(dir.join(name), "").unwrap();
        }
        let dir = fs::canonicalize(dir).unwrap();
        let names = |p: &Picker| p.shown().iter().map(|e| e.0.clone()).collect::<Vec<_>>();
        let mut p = Picker::new(false, dir.clone(), "");
        assert_eq!(names(&p), ["..", "sub", "alpha.txt", "Beta.txt"]);
        p.typed("BETA".into());
        assert_eq!(p.submit(), Some(dir.join("Beta.txt")));
        p.typed(".hid".into());
        assert_eq!(names(&p), [".hidden"]);
        p.typed("nothing".into());
        assert_eq!(p.submit(), None);
        assert!(!p.error.is_empty());
        p.typed("sub/".into());
        assert_eq!(p.submit(), None);
        assert_eq!(names(&p), ["..", "deep.txt"]);
        // A click on a list that is already gone does nothing.
        assert_eq!(p.activate(1, "0"), None);

        let mut p = Picker::new(true, dir.clone(), "new.txt");
        assert_eq!(p.submit(), Some(dir.join("new.txt")));
        p.typed("missing/new.txt".into());
        assert_eq!(p.submit(), None);
        let key = p.generation.to_string();
        assert_eq!(p.activate(2, &key), None);
        assert_eq!(p.submit(), Some(dir.join("alpha.txt")));
        fs::remove_dir_all(dir).unwrap();
    }
}
