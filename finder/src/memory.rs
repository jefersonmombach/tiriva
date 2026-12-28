//! Preferences, and how many times each program was opened.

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

pub fn used() -> HashMap<String, u32> {
    load(used_file())
}

pub fn save_used(used: &HashMap<String, u32>) -> std::io::Result<()> {
    save(used_file(), used)
}
