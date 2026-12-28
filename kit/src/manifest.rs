//! The apps installed for Tiriva, each described by a `.json` file.

use crate::i18n::{self, tr};
use crate::paths;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// A `.json` file in the apps folder.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Manifest {
    pub name: String,
    /// Translated names, by language: `{"pt": "Arquivos"}`.
    #[serde(default)]
    names: HashMap<String, String>,
    /// What the app is for, in a few words.
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    comments: HashMap<String, String>,
    /// Parts starting with "./" are relative to the manifest's folder.
    pub exec: Vec<String>,
    #[serde(default)]
    pub icon: String,
    /// Keys that open the app from anywhere, such as "Alt+F2".
    #[serde(default)]
    pub shortcut: String,
    /// Opening it again brings the open window forward.
    #[serde(default)]
    pub single: bool,
    /// Opens with the menu button, in place of the plain menu of the desktop.
    #[serde(default)]
    pub menu: bool,
    /// Starts with the desktop.
    #[serde(default)]
    pub autostart: bool,
    /// Left out of the menu and the desktop icons.
    #[serde(default)]
    pub hidden: bool,
}

impl Manifest {
    /// Something to run that has no manifest of its own.
    pub fn new(name: String, exec: Vec<String>) -> Self {
        Manifest {
            name,
            exec,
            ..Manifest::default()
        }
    }
}

/// Where apps are looked for. When two have the same file name, the first wins,
/// so a user can replace an app that came with the system.
fn folders() -> Vec<PathBuf> {
    let own = std::env::var_os("TIRIVA_APPS").map(PathBuf::from);
    let data = paths::data().into_iter().map(|d| d.join("tiriva/apps"));
    own.into_iter().chain(data).collect()
}

/// Reads the manifests of every app. Also returns the problems it found.
pub fn discover() -> (Vec<Manifest>, Vec<String>) {
    let (mut apps, mut errors) = (Vec::<Manifest>::new(), Vec::new());
    let mut seen = HashSet::new();
    for dir in folders() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for path in rd.flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !seen.insert(name.clone()) {
                continue;
            }
            let parsed = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_str::<Manifest>(&s).map_err(|e| e.to_string()));
            match parsed {
                Ok(m) if m.exec.is_empty() => errors.push(format!("{name}: {}", tr("\"exec\" is empty"))),
                Ok(mut m) => {
                    if let Some(n) = i18n::pick(i18n::language(), &m.names) {
                        m.name = n.clone();
                    }
                    if let Some(c) = i18n::pick(i18n::language(), &m.comments) {
                        m.comment = c.clone();
                    }
                    for part in &mut m.exec {
                        if let Some(rel) = part.strip_prefix("./") {
                            *part = dir.join(rel).to_string_lossy().into_owned();
                        }
                    }
                    apps.push(m);
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    (apps, errors)
}
