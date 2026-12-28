//! The contents of a folder or of the trash, and their order.

use crate::kinds::{self, Kind};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use trash::os_limited;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    /// When it changed or, in the trash, when it was deleted.
    pub time: Option<SystemTime>,
    pub kind: Kind,
    pub trashed: Option<trash::TrashItem>,
}

/// The columns, which are also the ways to sort.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum By {
    Name,
    Size,
    Kind,
    Time,
}

pub fn folder(dir: &Path, hidden: bool) -> std::io::Result<Vec<Entry>> {
    let entries = std::fs::read_dir(dir)?.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            return None;
        }
        let path = e.path();
        // Follows links, except broken ones.
        let meta = std::fs::metadata(&path).or_else(|_| e.metadata()).ok();
        let dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let executable = meta.as_ref().is_some_and(|m| m.permissions().mode() & 0o111 != 0);
        let kind = if dir {
            kinds::folder()
        } else {
            kinds::file(&name, executable)
        };
        Some(Entry {
            name,
            path,
            dir,
            size: meta.as_ref().map_or(0, |m| m.len()),
            time: meta.and_then(|m| m.modified().ok()),
            kind,
            trashed: None,
        })
    });
    Ok(entries.collect())
}

pub fn trash() -> Result<Vec<Entry>, trash::Error> {
    let entries = os_limited::list()?.into_iter().map(|item| {
        let name = item.name.to_string_lossy().into_owned();
        let size = os_limited::metadata(&item).map(|m| m.size);
        let dir = matches!(size, Ok(trash::TrashItemSize::Entries(_)));
        Entry {
            path: item.original_path(),
            dir,
            size: size.ok().and_then(|s| s.size()).unwrap_or(0),
            time: Some(UNIX_EPOCH + Duration::from_secs(item.time_deleted.max(0) as u64)),
            kind: if dir {
                kinds::folder()
            } else {
                kinds::file(&name, false)
            },
            name,
            trashed: Some(item),
        }
    });
    Ok(entries.collect())
}

/// Splits "photo10" into text and number, so that it comes after "photo9".
fn natural(name: &str) -> Vec<(String, u64)> {
    let name = name.to_lowercase();
    let (mut parts, mut rest) = (vec![], name.as_str());
    while !rest.is_empty() {
        let digits = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
        let (text, tail) = rest.split_at(digits);
        let end = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
        let (number, tail) = tail.split_at(end);
        parts.push((text.to_string(), number.parse().unwrap_or(0)));
        rest = tail;
    }
    parts
}

/// Folders always come first, and equal items go by name.
pub fn sort(entries: &mut [Entry], by: By, reverse: bool) {
    entries.sort_by_cached_key(|e| (natural(&e.name), e.name.clone()));
    match by {
        By::Name => {}
        By::Size => entries.sort_by_key(|e| e.size),
        By::Kind => entries.sort_by_key(|e| e.kind.label.to_lowercase()),
        By::Time => entries.sort_by_key(|e| e.time),
    }
    if reverse {
        entries.reverse();
    }
    entries.sort_by_key(|e| !e.dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, dir: bool, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            dir,
            size,
            time: None,
            kind: kinds::file(name, false),
            trashed: None,
        }
    }

    #[test]
    fn order() {
        let mut all = vec![
            entry("photo10", false, 1),
            entry("Photo9", false, 3),
            entry("a", false, 2),
            entry("z", true, 0),
            entry("b2 1", true, 0),
        ];
        let names = |all: &[Entry]| all.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(",");
        sort(&mut all, By::Name, false);
        assert_eq!(names(&all), "b2 1,z,a,Photo9,photo10");
        sort(&mut all, By::Size, true);
        assert_eq!(names(&all), "z,b2 1,Photo9,a,photo10");
    }
}
