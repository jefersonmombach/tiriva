//! What each file is: its icon, color and description.

use tiriva_kit::i18n::{tr, trf};
use tiriva_kit::Color;

#[derive(Debug, Clone, PartialEq)]
pub struct Kind {
    pub icon: &'static str,
    pub color: Color,
    pub label: String,
}

fn kind(icon: &'static str, color: u8, label: &str) -> Kind {
    Kind {
        icon,
        color: Color::Index(color),
        label: label.into(),
    }
}

pub const FOLDER: Color = Color::Rgb(200, 140, 20);

pub fn folder() -> Kind {
    Kind {
        icon: "■",
        color: FOLDER,
        label: tr("Folder").into(),
    }
}

pub fn file(name: &str, executable: bool) -> Kind {
    let ext = match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    };
    match ext.as_str() {
        "txt" | "md" | "log" | "ini" | "conf" | "cfg" => kind("≡", 8, tr("Text")),
        "pdf" => kind("▤", 1, tr("PDF document")),
        "doc" | "docx" | "odt" | "rtf" => kind("▤", 4, tr("Document")),
        "xls" | "xlsx" | "ods" | "csv" => kind("▦", 2, tr("Spreadsheet")),
        "ppt" | "pptx" | "odp" => kind("▣", 1, tr("Presentation")),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "avif" => {
            kind("▨", 5, tr("Image"))
        }
        "mp3" | "ogg" | "opus" | "flac" | "wav" | "m4a" | "aac" => kind("♪", 6, tr("Audio")),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "mpg" | "mpeg" => kind("►", 5, tr("Video")),
        "zip" | "tar" | "gz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "deb" | "rpm" | "iso" => {
            kind("▒", 3, tr("Archive"))
        }
        "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "java" | "sh" | "html" | "css" | "json" | "toml"
        | "yaml" | "yml" | "xml" => kind("≡", 6, tr("Code")),
        _ if executable => kind("●", 2, tr("Program")),
        "" => kind("·", 8, tr("File")),
        ext => kind("·", 8, &trf("{ext} file", &[("ext", &ext.to_uppercase())])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_name() {
        assert_eq!(file("Photo.JPG", false).label, "Image");
        assert_eq!(file("run", true).label, "Program");
        assert_eq!(file(".bashrc", false).label, "File");
        assert_eq!(file("x.abc", false).label, "ABC file");
    }
}
