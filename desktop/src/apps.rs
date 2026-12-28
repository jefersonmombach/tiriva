//! Finds installed apps and talks to their processes.

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender, SyncSender};
use tiriva_kit::i18n::{self, tr};
use tiriva_kit::{Command as FromApp, Event, PROTOCOL};

use crate::Msg;

/// A `.json` file in the apps folder.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub name: String,
    /// Translated names, by language: `{"pt": "Arquivos"}`.
    #[serde(default)]
    names: HashMap<String, String>,
    /// Parts starting with "./" are relative to the manifest's folder.
    pub exec: Vec<String>,
    #[serde(default)]
    pub icon: String,
    /// Starts with the desktop.
    #[serde(default)]
    pub autostart: bool,
    /// Left out of the menu and the desktop icons.
    #[serde(default)]
    pub hidden: bool,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if Path::new(&v).is_absolute() => v.into(),
        _ => home().join(fallback),
    }
}

/// Where apps are looked for. When two have the same file name, the first wins,
/// so a user can replace an app that came with the system.
fn folders() -> Vec<PathBuf> {
    let own = std::env::var_os("TIRIVA_APPS").map(PathBuf::from);
    let user = xdg("XDG_DATA_HOME", ".local/share");
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let data = std::iter::once(user).chain(std::env::split_paths(&system));
    own.into_iter().chain(data.map(|d| d.join("tiriva/apps"))).collect()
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

/// Whatever apps write to stderr goes here.
fn log_file() -> Option<File> {
    let dir = xdg("XDG_STATE_HOME", ".local/state").join("tiriva");
    std::fs::create_dir_all(&dir).ok()?;
    File::options()
        .create(true)
        .append(true)
        .open(dir.join("tiriva.log"))
        .ok()
}

pub struct Proc {
    child: Child,
    events: Sender<Event>,
}

impl Proc {
    pub fn spawn(m: &Manifest, id: usize, tx: SyncSender<Msg>) -> std::io::Result<Proc> {
        let mut child = Command::new(&m.exec[0])
            .args(&m.exec[1..])
            .env("TIRIVA_PROTOCOL", PROTOCOL.to_string())
            .env("TIRIVA_LANG", i18n::language())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log_file().map_or_else(Stdio::null, Stdio::from))
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");

        // A thread just for writing: a stuck app must not freeze the desktop.
        let (events, rx) = channel::<Event>();
        std::thread::spawn(move || {
            for ev in rx {
                let mut line = serde_json::to_string(&ev).expect("serializable event");
                line.push('\n');
                if stdin.write_all(line.as_bytes()).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let msg = match serde_json::from_str::<FromApp>(&line) {
                    Ok(cmd) => Msg::App(id, cmd),
                    Err(e) => Msg::BadApp(id, e.to_string()),
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Gone(id));
        });
        Ok(Proc { child, events })
    }

    pub fn send(&self, ev: Event) {
        let _ = self.events.send(ev);
    }

    /// Ends and reaps the process. `true` if it failed on its own.
    pub fn finish(self) -> bool {
        let Proc { mut child, events } = self;
        drop(events); // closes the app's stdin
        for _ in 0..20 {
            match child.try_wait() {
                Ok(Some(st)) => return !st.success(),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(_) => return false,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        false
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
