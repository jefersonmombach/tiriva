//! The folders on the side panel: the user's own and their bookmarks.

use std::path::{Path, PathBuf};

/// Decodes the `%20` of a `file://` address.
fn decode(s: &str) -> String {
    let (mut out, mut rest) = (vec![], s.as_bytes());
    while let Some((&c, tail)) = rest.split_first() {
        let code = tail.get(..2).and_then(|d| std::str::from_utf8(d).ok());
        match code.and_then(|d| u8::from_str_radix(d, 16).ok()).filter(|_| c == b'%') {
            Some(byte) => {
                out.push(byte);
                rest = &tail[2..];
            }
            None => {
                out.push(c);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn config(home: &Path, file: &str) -> String {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let base = base.filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(base.join(file)).unwrap_or_default()
}

/// `XDG_MUSIC_DIR="$HOME/Music"`, in the order people expect.
fn parse_user_dirs(text: &str, home: &Path) -> Vec<PathBuf> {
    const ORDER: [&str; 6] = ["DESKTOP", "DOCUMENTS", "DOWNLOAD", "MUSIC", "PICTURES", "VIDEOS"];
    let find = |name: &str| {
        let value = text
            .lines()
            .find_map(|l| l.trim().strip_prefix(&format!("XDG_{name}_DIR=")))?;
        let value = value.trim_matches('"');
        Some(match value.strip_prefix("$HOME") {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(value),
        })
    };
    // A folder set to the home folder itself means it is not wanted.
    ORDER.into_iter().filter_map(find).filter(|p| p != home).collect()
}

/// `file:///srv/My%20Files Optional name`
fn parse_bookmarks(text: &str) -> Vec<(String, PathBuf)> {
    let parse = |line: &str| {
        let (address, name) = line.split_once(' ').unwrap_or((line, ""));
        let path = PathBuf::from(decode(address.strip_prefix("file://")?));
        let name = match name.trim() {
            "" => path.file_name()?.to_string_lossy().into_owned(),
            name => name.into(),
        };
        Some((name, path))
    };
    text.lines().filter_map(parse).collect()
}

/// Name and path of each folder that exists.
pub fn folders(home: &Path) -> Vec<(String, PathBuf)> {
    let mut own = parse_user_dirs(&config(home, "user-dirs.dirs"), home);
    if own.is_empty() {
        let usual = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"];
        own = usual.iter().map(|d| home.join(d)).collect();
    }
    let named = own
        .into_iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p)));
    // The bookmarks shared by Thunar, Nautilus and others.
    let all = named.chain(parse_bookmarks(&config(home, "gtk-3.0/bookmarks")));
    let mut out: Vec<(String, PathBuf)> = vec![];
    for (name, path) in all.filter(|(_, p)| p.is_dir()) {
        if !out.iter().any(|(_, p)| *p == path) {
            out.push((name, path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_folders() {
        let text =
            "# comment\nXDG_MUSIC_DIR=\"$HOME/Música\"\nXDG_DESKTOP_DIR=\"$HOME/\"\nXDG_DOCUMENTS_DIR=\"/data/docs\"\n";
        let got = parse_user_dirs(text, Path::new("/home/ana"));
        assert_eq!(got, [PathBuf::from("/data/docs"), "/home/ana/Música".into()]);
    }

    #[test]
    fn bookmarks() {
        let got = parse_bookmarks("file:///srv/My%20Files\nfile:///a/b%C3%A7 Work\nsftp://host/x\n");
        let want = [("My Files", "/srv/My Files"), ("Work", "/a/bç")];
        assert_eq!(got, want.map(|(n, p)| (n.to_string(), PathBuf::from(p))));
        assert_eq!(decode("100%"), "100%");
    }
}
