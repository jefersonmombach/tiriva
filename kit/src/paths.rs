//! Where a user's files go, following the XDG rules.

use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn base(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if Path::new(&v).is_absolute() => v.into(),
        _ => home().join(fallback),
    }
}

/// `~/.config`
pub fn config() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config")
}

/// `~/.local/state`
pub fn state() -> PathBuf {
    base("XDG_STATE_HOME", ".local/state")
}

/// `~/.local/share`, and then the folders shared by every user.
pub fn data() -> Vec<PathBuf> {
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let own = base("XDG_DATA_HOME", ".local/share");
    std::iter::once(own).chain(std::env::split_paths(&system)).collect()
}
