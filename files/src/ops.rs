//! File operations, with no interface code. They never overwrite.

use std::fs;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use tiriva_kit::i18n::{tr, trf};

pub fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok() // also sees broken links
}

/// If "photo.png" is taken, gives "photo (2).png".
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let plain = dir.join(name);
    if !exists(&plain) {
        return plain;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !exists(p))
        .unwrap()
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if kind.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        fs::set_permissions(to, fs::metadata(from)?.permissions())
    } else if kind.is_file() {
        fs::copy(from, to).map(|_| ())
    } else {
        let msg = trf("{path} is not a regular file", &[("path", &from.display())]);
        Err(Error::new(ErrorKind::InvalidInput, msg))
    }
}

fn remove_tree(p: &Path) -> Result<()> {
    if fs::symlink_metadata(p)?.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}

/// Copies or moves `from` into the folder `dir`. Returns the final path.
pub fn paste(from: &Path, dir: &Path, cut: bool) -> Result<PathBuf> {
    let name = from
        .file_name()
        .ok_or(ErrorKind::InvalidInput)?
        .to_string_lossy()
        .into_owned();
    let (real, real_dir) = (fs::canonicalize(from), fs::canonicalize(dir)?);
    if fs::symlink_metadata(from)?.is_dir() && real_dir.starts_with(real?) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            tr("a folder cannot go inside itself"),
        ));
    }
    if cut && from.parent().and_then(|p| fs::canonicalize(p).ok()) == Some(real_dir) {
        return Ok(from.into()); // already here
    }
    if cut {
        let to = free_name(dir, &name);
        match fs::rename(from, &to) {
            Ok(()) => return Ok(to),
            // Another disk: copy, and only then delete the source.
            Err(e) if e.kind() == ErrorKind::CrossesDevices => {}
            Err(e) => return Err(e),
        }
    }
    // The final name only shows up once the copy is complete.
    let partial = free_name(dir, &format!(".{name}.partial"));
    if let Err(e) = copy_tree(from, &partial) {
        let _ = remove_tree(&partial);
        return Err(e);
    }
    let to = free_name(dir, &name);
    fs::rename(&partial, &to)?;
    if cut {
        remove_tree(from)?;
    }
    Ok(to)
}

/// Files and bytes inside a file or folder, without following links.
pub fn measure(p: &Path) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(p) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (1, meta.len());
    }
    let inside = fs::read_dir(p).into_iter().flatten().flatten();
    inside
        .map(|e| measure(&e.path()))
        .fold((0, 0), |(n, size), (n2, size2)| (n + n2, size + size2))
}

/// A name typed by the user, free to use in `dir`.
pub fn check_name(dir: &Path, name: &str) -> std::result::Result<PathBuf, String> {
    if name.trim().is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(tr("Invalid name").into());
    }
    let p = dir.join(name);
    if exists(&p) {
        return Err(trf("\"{name}\" already exists", &[("name", &name)]));
    }
    Ok(p)
}

/// Size without decimals, for tight spaces: "120 GB".
pub fn short_size(n: u64) -> String {
    let label = size_label(n);
    match (label.split_once(['.', ',']), label.split_once(' ')) {
        (Some((whole, _)), Some((_, unit))) if whole.len() > 1 => format!("{whole} {unit}"),
        _ => label,
    }
}

pub fn size_label(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, 0);
    while v >= 1000.0 && unit < 4 {
        v /= 1000.0;
        unit += 1;
    }
    let u = ["B", "kB", "MB", "GB", "TB"][unit];
    if unit == 0 {
        format!("{n} B")
    } else {
        let v = format!("{v:.1}");
        let (whole, tenths) = v.split_once('.').unwrap_or((&v, "0"));
        // Translated because many languages write "1,5".
        trf(
            "{whole}.{tenths} {unit}",
            &[("whole", &whole), ("tenths", &tenths), ("unit", &u)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tiriva-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("a/sub")).unwrap();
        fs::create_dir(d.join("b")).unwrap();
        fs::write(d.join("a/x.txt"), "one").unwrap();
        fs::write(d.join("a/sub/y"), "two").unwrap();
        d
    }

    #[test]
    fn copying_never_overwrites() {
        let d = temp("copy");
        fs::write(d.join("b/x.txt"), "old").unwrap();
        let to = paste(&d.join("a/x.txt"), &d.join("b"), false).unwrap();
        assert_eq!(to, d.join("b/x (2).txt"));
        assert_eq!(fs::read_to_string(d.join("b/x.txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(to).unwrap(), "one");
        paste(&d.join("a"), &d.join("b"), false).unwrap();
        assert_eq!(fs::read_to_string(d.join("b/a/sub/y")).unwrap(), "two");
        assert_eq!(fs::read_dir(d.join("b")).unwrap().count(), 3); // no leftovers .partial
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_folder_does_not_go_inside_itself() {
        let d = temp("cycle");
        assert!(paste(&d.join("a"), &d.join("a/sub"), false).is_err());
        assert!(paste(&d.join("a"), &d.join("a/sub"), true).is_err());
        assert!(d.join("a/sub/y").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn moving_empties_the_source_and_is_a_no_op_in_place() {
        let d = temp("move");
        assert_eq!(
            paste(&d.join("a/x.txt"), &d.join("a"), true).unwrap(),
            d.join("a/x.txt")
        );
        paste(&d.join("a/x.txt"), &d.join("b"), true).unwrap();
        assert!(!d.join("a/x.txt").exists() && d.join("b/x.txt").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn names_and_sizes() {
        let d = temp("names");
        for bad in ["", " ", "..", "a/b", "a"] {
            assert!(check_name(&d, bad).is_err(), "{bad}");
        }
        assert!(check_name(&d, "new").is_ok());
        assert_eq!(size_label(999), "999 B");
        assert_eq!(size_label(1_500_000), "1.5 MB");
        fs::remove_dir_all(d).unwrap();
    }
}
