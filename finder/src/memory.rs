//! Preferences, favorites, and which programs were opened.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tiriva_kit::paths;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Close the window after opening a program.
    pub close: bool,
    /// Count how many times programs are opened, to show those first.
    pub remember: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            close: true,
            remember: true,
        }
    }
}

fn preferences_file() -> PathBuf {
    paths::config().join("tiriva/finder.json")
}

fn used_file() -> PathBuf {
    paths::state().join("tiriva/finder.json")
}

fn load<T: Default + for<'a> Deserialize<'a>>(file: PathBuf) -> T {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn save(file: PathBuf, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Whole or not at all, even if interrupted.
    let new = file.with_extension("new");
    std::fs::write(&new, serde_json::to_string_pretty(value)?)?;
    std::fs::rename(new, file)
}

pub fn preferences() -> Preferences {
    load(preferences_file())
}

pub fn save_preferences(p: Preferences) -> std::io::Result<()> {
    save(preferences_file(), &p)
}

/// How many times each program was opened.
pub fn used() -> HashMap<String, u32> {
    load(used_file())
}

fn recent_file() -> PathBuf {
    paths::state().join("tiriva/recent.json")
}

/// The last programs opened, the newest first.
pub fn recent() -> Vec<String> {
    load(recent_file())
}

/// Remembers that a program was opened.
pub fn opened(id: &str) -> std::io::Result<()> {
    const LAST: usize = 12;
    let mut used = used();
    *used.entry(id.into()).or_default() += 1;
    save(used_file(), &used)?;
    let mut recent = recent();
    recent.retain(|r| r != id);
    recent.insert(0, id.into());
    recent.truncate(LAST);
    save(recent_file(), &recent)
}

pub fn forget() -> std::io::Result<()> {
    save(used_file(), &HashMap::<String, u32>::new())?;
    save(recent_file(), &Vec::<String>::new())
}

fn favorites_file() -> PathBuf {
    paths::config().join("tiriva/favorites.json")
}

/// `None` until the user chooses some.
pub fn favorites() -> Option<Vec<String>> {
    load(favorites_file())
}

pub fn save_favorites(ids: &[String]) -> std::io::Result<()> {
    save(favorites_file(), &ids)
}
