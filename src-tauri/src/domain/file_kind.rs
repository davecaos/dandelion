use std::path::Path;

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Folder,
    Video,
    Audio,
    Image,
    Document,
    Archive,
    DiskImage,
    Other,
}

impl FileKind {
    pub fn from_file_name(name: &Path) -> Self {
        let extension = name
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase());
        match extension.as_deref().unwrap_or_default() {
            "mkv" | "mp4" | "m4v" | "avi" | "mov" | "webm" | "wmv" | "flv" | "mpg" | "mpeg"
            | "ts" | "m2ts" | "ogv" => Self::Video,
            "mp3" | "flac" | "m4a" | "m4b" | "aac" | "ogg" | "opus" | "wav" | "wma" | "aiff" => {
                Self::Audio
            }
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic" => {
                Self::Image
            }
            "pdf" | "epub" | "mobi" | "azw3" | "djvu" | "txt" | "md" | "rtf" | "doc" | "docx"
            | "odt" => Self::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cbr" | "cbz" => {
                Self::Archive
            }
            "iso" | "img" | "dmg" => Self::DiskImage,
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_files_by_their_extension() {
        let cases = [
            ("movie.mkv", FileKind::Video),
            ("MOVIE.MP4", FileKind::Video),
            ("song.flac", FileKind::Audio),
            ("photo.jpeg", FileKind::Image),
            ("book.epub", FileKind::Document),
            ("source.tar.gz", FileKind::Archive),
            ("debian-13.1.0-arm64.iso", FileKind::DiskImage),
            ("data.bin", FileKind::Other),
            ("README", FileKind::Other),
        ];
        for (name, expected) in cases {
            assert_eq!(
                FileKind::from_file_name(Path::new(name)),
                expected,
                "{name}"
            );
        }
    }
}
