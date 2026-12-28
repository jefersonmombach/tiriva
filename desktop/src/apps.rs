//! Talks to the processes of the apps.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender, SyncSender};
use tiriva_kit::manifest::Manifest;
use tiriva_kit::{i18n, paths, Command as FromApp, Event, PROTOCOL};

use crate::Msg;

/// Whatever apps write to stderr goes here.
fn log_file() -> Option<File> {
    let dir = paths::state().join("tiriva");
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
