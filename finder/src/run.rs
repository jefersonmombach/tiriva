//! Opening programs, and how they look on a list.

use crate::entries::{Entry, Run};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use tiriva_kit::i18n::{tr, trf, Args};
use tiriva_kit::{io_error, paths, Color, Handle, Item};

/// Starts a graphical program on its own, so it outlives us and Tiriva.
fn start(args: &[String], folder: Option<&Path>) -> std::io::Result<()> {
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

/// Opens a program, or says why it could not.
pub fn open(e: &Entry, handle: &Handle) -> Result<(), String> {
    let screen = |v: &str| std::env::var_os(v).is_some_and(|v| !v.is_empty());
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
        Run::Graphical(..) if !screen("WAYLAND_DISPLAY") && !screen("DISPLAY") => {
            Err(tr("there is no graphical screen here").to_string())
        }
        Run::Graphical(args, folder) => start(args, folder.as_deref()).map_err(|e| io_error(&e)),
    };
    done.map_err(|error| {
        let args: Args = &[("name", &e.name), ("error", &error)];
        trf("Could not open {name}: {error}", args)
    })
}

/// Runs what was typed, in a terminal window.
pub fn command(typed: &str, handle: &Handle) {
    let typed = typed.trim();
    let args = ["tiriva-terminal", "sh", "-c", typed].map(String::from);
    handle.launch(typed, &args);
}

pub fn item(e: &Entry) -> Item {
    Item {
        text: e.name.clone(),
        // Keeps the height of the list the same for every search.
        note: if e.note.is_empty() { " ".into() } else { e.note.clone() },
        icon: e.icon.clone(),
        color: Some(e.color),
        ..Item::default()
    }
}

/// The offer to run what was typed as a command.
pub fn command_item(typed: &str) -> Item {
    Item {
        text: trf("Run \"{command}\"", &[("command", &typed.trim())]),
        note: tr("In a terminal window").into(),
        icon: "$".into(),
        color: Some(Color::Index(0)),
        ..Item::default()
    }
}
