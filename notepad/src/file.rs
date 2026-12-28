//! Reading and writing files, without losing anything of what was there.

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Result, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tiriva_kit::i18n::tr;

const BIGGEST: u64 = 64 * 1024 * 1024;

/// How the file was written, to save it in the same way.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Format {
    /// Lines end as in Windows.
    pub crlf: bool,
    /// One byte for each character, as in old files. Otherwise, UTF-8.
    pub latin1: bool,
}

/// Tells whether a file is still the one we read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamp(u64, u64, Option<SystemTime>);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some(Stamp(m.ino(), m.len(), m.modified().ok()))
}

pub fn load(path: &Path) -> Result<(String, Format)> {
    let refuse = |why: &str| Err(Error::new(ErrorKind::InvalidData, why));
    let m = fs::metadata(path)?;
    if !m.is_file() {
        return refuse(tr("it is not a file"));
    }
    if m.len() > BIGGEST {
        return refuse(tr("the file is too big"));
    }
    let bytes = fs::read(path)?;
    if bytes.contains(&0) {
        return refuse(tr("it is not a text file"));
    }
    let (mut text, latin1) = match String::from_utf8(bytes) {
        Ok(s) => (s, false),
        Err(e) => (e.as_bytes().iter().map(|b| *b as char).collect(), true),
    };
    // With mixed line ends, the odd ones stay as they are.
    let count = |s: &str| text.matches(s).count();
    let pairs = count("\r\n");
    let crlf = pairs > 0 && pairs == count("\n") && pairs == count("\r");
    if crlf {
        text = text.replace("\r\n", "\n");
    }
    Ok((text, Format { crlf, latin1 }))
}

/// Writes the file. Gives the format used: what does not fit in the old one is
/// saved as UTF-8.
pub fn save(path: &Path, text: &str, mut format: Format) -> Result<Format> {
    let text = if format.crlf {
        text.replace('\n', "\r\n")
    } else {
        text.into()
    };
    let old: Option<Vec<u8>> = text.chars().map(|c| u8::try_from(c as u32).ok()).collect();
    format.latin1 &= old.is_some();
    let bytes = match old {
        Some(b) if format.latin1 => b,
        _ => text.into_bytes(),
    };
    write(path, &bytes)?;
    Ok(format)
}

/// Some file systems have no way to wait for the disk. That is not a failure.
fn sync(f: &File) -> Result<()> {
    match f.sync_all() {
        Err(e) if matches!(e.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported) => Ok(()),
        done => done,
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let Ok(real) = fs::canonicalize(path) else {
        let mut f = File::create_new(path)?;
        let done = f.write_all(bytes).and_then(|_| sync(&f));
        if done.is_err() {
            let _ = fs::remove_file(path);
        }
        return done;
    };
    // Replacing a file does not need permission to write on it. We do.
    File::options().write(true).open(&real)?;
    if let Some(done) = replace(&real, bytes) {
        return done;
    }
    let mut f = File::create(&real)?;
    f.write_all(bytes)?;
    sync(&f)
}

/// Writes on the side and only then takes the place of the file, so that a full
/// disk or a power cut never leaves half of it. `None` if that would change more
/// than its contents, or cannot be done in this folder.
fn replace(real: &Path, bytes: &[u8]) -> Option<Result<()>> {
    let m = fs::metadata(real).ok()?;
    if m.nlink() > 1 {
        return None;
    }
    let name = real.file_name()?.to_string_lossy();
    let aside: PathBuf = real.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let mut options = File::options();
    let mut f = options.write(true).create_new(true).mode(0o600).open(&aside).ok()?;
    let same_owner = f.metadata().is_ok_and(|n| (n.uid(), n.gid()) == (m.uid(), m.gid()));
    if !same_owner {
        let _ = fs::remove_file(&aside);
        return None;
    }
    let done = f
        .write_all(bytes)
        .and_then(|_| f.set_permissions(m.permissions()))
        .and_then(|_| sync(&f))
        .and_then(|_| fs::rename(&aside, real));
    if done.is_err() {
        let _ = fs::remove_file(&aside);
    }
    Some(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tiriva-notepad-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn opening_and_saving_changes_nothing() {
        let dir = folder("same");
        let file = dir.join("a.txt");
        for bytes in [
            &b""[..],
            b"a\nb",
            b"a\r\nb\r\n",
            b"a\r\nb\nc\r",
            b"a\xe7\xe3o\r\n\x80",
            "\u{feff}ação\n".as_bytes(),
            b"\n\n",
        ] {
            fs::write(&file, bytes).unwrap();
            let (text, format) = load(&file).unwrap();
            assert_eq!(save(&file, &text, format).unwrap(), format);
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
        fs::write(&file, b"\xe7").unwrap();
        let (text, format) = load(&file).unwrap();
        assert_eq!((text.as_str(), format.latin1), ("ç", true));
        assert!(!save(&file, "ç €", format).unwrap().latin1);
        assert_eq!(fs::read_to_string(&file).unwrap(), "ç €");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_keeps_permissions_and_links() {
        let dir = folder("links");
        let (file, link) = (dir.join("run.sh"), dir.join("link"));
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o750)).unwrap();
        symlink("run.sh", &link).unwrap();
        fs::hard_link(&file, dir.join("twin")).unwrap();
        save(&link, "new", Format::default()).unwrap();
        assert_eq!(fs::read_to_string(dir.join("twin")).unwrap(), "new");
        fs::remove_file(dir.join("twin")).unwrap();
        save(&link, "newer", Format::default()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "newer");
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o750);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        // Nothing left behind.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_what_is_not_text() {
        let dir = folder("binary");
        fs::write(dir.join("x"), b"a\0b").unwrap();
        assert!(load(&dir.join("x")).is_err());
        assert!(load(&dir).is_err());
        assert!(load(&dir.join("missing")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn notices_changes_from_outside() {
        let dir = folder("stamp");
        let file = dir.join("a");
        assert_eq!(stamp(&file), None);
        fs::write(&file, "1").unwrap();
        let before = stamp(&file);
        assert_eq!(stamp(&file), before);
        fs::write(&file, "22").unwrap();
        assert_ne!(stamp(&file), before);
        fs::remove_dir_all(dir).unwrap();
    }
}
