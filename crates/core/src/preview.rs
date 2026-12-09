//! 快速預覽：判斷檔案類型、讀取文字（有大小上限並自動判斷編碼）、資料夾統計、壓縮檔清單。
//!
//! 圖片、PDF、影音不在這裡讀內容，只回傳檔案路徑，由介面透過 asset 協定交給 WebView 顯示；
//! 位於壓縮檔內的這類檔案會先解到暫存資料夾。所有讀取都有上限，大檔案不會拖慢畫面。

use crate::archive::{self, Location};
use crate::paths;
use serde::Serialize;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 文字預覽最多讀取的位元組數。
pub const TEXT_LIMIT: usize = 256 * 1024;
/// 判斷未知類型是否為文字時讀取的位元組數。
const SNIFF_LIMIT: usize = 8 * 1024;
/// 壓縮檔清單最多列出的項目數。
pub const ARCHIVE_LIST_LIMIT: usize = 2000;
/// 資料夾統計最多計算的項目數。
pub const FOLDER_LIMIT: usize = 100_000;
/// 壓縮檔內的圖片、PDF、影音最多解出多大來預覽。
pub const ARCHIVE_EXTRACT_LIMIT: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Pdf,
    Audio,
    Video,
    Text,
    Archive,
    Unknown,
}

const IMAGE: &[&str] = &["png", "jpg", "jpeg", "jfif", "gif", "webp", "bmp", "svg", "ico", "avif"];
const AUDIO: &[&str] = &["mp3", "wav", "ogg", "oga", "m4a", "aac", "flac", "opus", "weba"];
const VIDEO: &[&str] = &["mp4", "m4v", "webm", "ogv", "mov"];
const TEXT: &[&str] = &[
    "txt", "text", "md", "markdown", "log", "json", "jsonc", "json5", "xml", "yaml", "yml", "toml", "csv", "tsv", "ini",
    "cfg", "conf", "config", "properties", "env", "gitignore", "gitattributes", "editorconfig", "html", "htm", "css",
    "scss", "sass", "less", "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "vue", "svelte", "rs", "c", "h", "cc",
    "cpp", "cxx", "hpp", "hh", "cs", "java", "kt", "kts", "go", "py", "pyw", "rb", "php", "pl", "lua", "swift", "m",
    "mm", "scala", "dart", "r", "sql", "sh", "bash", "zsh", "fish", "ps1", "psm1", "psd1", "bat", "cmd", "vbs", "reg",
    "inf", "nfo", "srt", "vtt", "ass", "tex", "bib", "rst", "adoc", "gradle", "cmake", "mk", "makefile", "dockerfile",
    "lock", "sln", "csproj", "vcxproj", "props", "targets", "xaml", "resx", "manifest", "plist", "gql", "graphql",
    "proto", "diff", "patch", "asm", "s", "f90", "hs", "ex", "exs", "erl", "clj", "lisp", "el", "vim", "nim", "zig",
];

fn extension(name: &str) -> String {
    let (stem, ext) = paths::split_extension(name);
    if ext.is_empty() {
        // 沒有副檔名的常見文字檔，例如 Makefile、Dockerfile、.gitignore。
        stem.trim_start_matches('.').to_ascii_lowercase()
    } else {
        ext[1..].to_ascii_lowercase()
    }
}

/// 依副檔名判斷類型。
pub fn kind_of(name: &str) -> FileKind {
    let ext = extension(name);
    let ext = ext.as_str();
    if archive::is_archive_name(name) {
        FileKind::Archive
    } else if IMAGE.contains(&ext) {
        FileKind::Image
    } else if ext == "pdf" {
        FileKind::Pdf
    } else if AUDIO.contains(&ext) {
        FileKind::Audio
    } else if VIDEO.contains(&ext) {
        FileKind::Video
    } else if TEXT.contains(&ext) {
        FileKind::Text
    } else {
        FileKind::Unknown
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub created: Option<i64>,
    /// 位於壓縮檔內。
    pub in_archive: bool,
    pub content: Content,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Content {
    /// src 是可交給 asset 協定的實體檔案路徑。
    Image { src: String },
    Pdf { src: String },
    Audio { src: String },
    Video { src: String },
    Text { text: String, encoding: String, truncated: bool },
    Archive(archive::Summary),
    Folder { folders: usize, files: usize, total_size: u64, truncated: bool },
    /// 無法預覽內容，只顯示基本資料；reason 說明原因。
    None { reason: Option<String> },
}

fn millis(time: io::Result<SystemTime>) -> Option<i64> {
    time.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64)
}

/// 產生預覽。temp_dir 用來放從壓縮檔解出的暫存檔。
pub fn preview(path: &Path, temp_dir: &Path) -> io::Result<Preview> {
    let full = paths::normalize(path);
    if let Some(location) = archive::locate_inside(&full) {
        return preview_in_archive(&full, &location, temp_dir);
    }
    let meta = fs::metadata(&full)?;
    let name = paths::display_name(&full);
    let mut out = Preview {
        name: name.clone(),
        path: paths::to_string(&full),
        is_dir: meta.is_dir(),
        size: (!meta.is_dir()).then_some(meta.len()),
        modified: millis(meta.modified()),
        created: millis(meta.created()),
        in_archive: false,
        content: Content::None { reason: None },
    };
    out.content = if meta.is_dir() {
        folder_stats(&full)?
    } else {
        file_content(&full, &name, meta.len())
    };
    Ok(out)
}

fn file_content(path: &Path, name: &str, size: u64) -> Content {
    let src = paths::to_string(path);
    match kind_of(name) {
        FileKind::Image => Content::Image { src },
        FileKind::Pdf => Content::Pdf { src },
        FileKind::Audio => Content::Audio { src },
        FileKind::Video => Content::Video { src },
        FileKind::Archive => match archive::summary(path, ARCHIVE_LIST_LIMIT) {
            Ok(summary) => Content::Archive(summary),
            Err(e) => none(e.to_string()),
        },
        FileKind::Text => match read_head(path, TEXT_LIMIT) {
            Ok(bytes) => text_content(&bytes, size > TEXT_LIMIT as u64, true),
            Err(e) => none(e.to_string()),
        },
        FileKind::Unknown => match read_head(path, SNIFF_LIMIT) {
            Ok(head) if looks_like_text(&head) => match read_head(path, TEXT_LIMIT) {
                Ok(bytes) => text_content(&bytes, size > TEXT_LIMIT as u64, false),
                Err(e) => none(e.to_string()),
            },
            Ok(_) => Content::None { reason: None },
            Err(e) => none(e.to_string()),
        },
    }
}

fn none(reason: String) -> Content {
    Content::None { reason: Some(reason) }
}

fn read_head(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)?.take(limit as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn preview_in_archive(full: &Path, location: &Location, temp_dir: &Path) -> io::Result<Preview> {
    let info = archive::entry_info(location)?;
    let name = location.inner.last().cloned().unwrap_or_default();
    let mut out = Preview {
        name: name.clone(),
        path: paths::to_string(full),
        is_dir: info.is_dir,
        size: (!info.is_dir).then_some(info.size),
        modified: info.modified,
        created: None,
        in_archive: true,
        content: Content::None { reason: None },
    };
    out.content = if info.is_dir {
        let listing = archive::list(location)?;
        let files: Vec<_> = listing.entries.iter().filter(|e| !e.is_dir).collect();
        Content::Folder {
            folders: listing.entries.len() - files.len(),
            files: files.len(),
            total_size: files.iter().filter_map(|e| e.size).sum(),
            truncated: false,
        }
    } else {
        match kind_of(&name) {
            FileKind::Text | FileKind::Unknown => {
                let (bytes, size) = archive::read_prefix(location, TEXT_LIMIT)?;
                let sniff = &bytes[..bytes.len().min(SNIFF_LIMIT)];
                if kind_of(&name) == FileKind::Text || looks_like_text(sniff) {
                    text_content(&bytes, size > TEXT_LIMIT as u64, kind_of(&name) == FileKind::Text)
                } else {
                    Content::None { reason: None }
                }
            }
            FileKind::Archive => none("壓縮檔內的壓縮檔請先解壓縮再預覽".into()),
            kind => {
                let dir = temp_dir.join(uuid::Uuid::new_v4().simple().to_string());
                match archive::extract_file_to(location, &dir, ARCHIVE_EXTRACT_LIMIT) {
                    Ok(extracted) => {
                        let src = paths::to_string(&extracted);
                        match kind {
                            FileKind::Image => Content::Image { src },
                            FileKind::Pdf => Content::Pdf { src },
                            FileKind::Audio => Content::Audio { src },
                            _ => Content::Video { src },
                        }
                    }
                    Err(e) => none(e.to_string()),
                }
            }
        }
    };
    Ok(out)
}

/// 直接子項目的數量與檔案總大小（不往下層計算）。
fn folder_stats(dir: &Path) -> io::Result<Content> {
    let (mut folders, mut files, mut total_size, mut truncated) = (0, 0, 0u64, false);
    for (i, item) in fs::read_dir(dir)?.enumerate() {
        if i >= FOLDER_LIMIT {
            truncated = true;
            break;
        }
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue };
        let is_dir = meta.is_dir() || (meta.file_type().is_symlink() && item.path().is_dir());
        if is_dir {
            folders += 1;
        } else {
            files += 1;
            total_size += meta.len();
        }
    }
    Ok(Content::Folder { folders, files, total_size, truncated })
}

/// 沒有 NUL（或像是 UTF-16）且多半是可列印字元，就當成文字。
pub fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() {
        return true;
    }
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) || utf16_without_bom(head).is_some() {
        return true;
    }
    if head.contains(&0) {
        return false;
    }
    let control = head.iter().filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0C | 0x1B)).count();
    control * 100 / head.len() < 2
}

/// 沒有 BOM 的 UTF-16：英數字多時，偶數或奇數位置幾乎都是 0。
fn utf16_without_bom(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let sample = &bytes[..bytes.len().min(SNIFF_LIMIT)];
    if sample.len() < 4 {
        return None;
    }
    let pairs = sample.len() / 2;
    let even_zero = sample.iter().step_by(2).filter(|&&b| b == 0).count();
    let odd_zero = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    if odd_zero * 10 >= pairs * 7 && even_zero * 10 <= pairs {
        Some(encoding_rs::UTF_16LE)
    } else if even_zero * 10 >= pairs * 7 && odd_zero * 10 <= pairs {
        Some(encoding_rs::UTF_16BE)
    } else {
        None
    }
}

/// 解碼文字：BOM（UTF-8／UTF-16）優先，其次是 UTF-8，都不是就當成 Big5（CP950）。
/// truncated 表示 bytes 只是檔案開頭，結尾可能切在字元中間。
pub fn decode_text(bytes: &[u8], truncated: bool) -> (String, &'static str) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(trim_partial_utf8(rest, truncated)).into_owned(), "UTF-8（BOM）");
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (encoding_rs::UTF_16LE.decode_without_bom_handling(even(rest)).0.into_owned(), "UTF-16 LE");
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (encoding_rs::UTF_16BE.decode_without_bom_handling(even(rest)).0.into_owned(), "UTF-16 BE");
    }
    if let Some(encoding) = utf16_without_bom(bytes) {
        let label = if encoding == encoding_rs::UTF_16LE { "UTF-16 LE" } else { "UTF-16 BE" };
        return (encoding.decode_without_bom_handling(even(bytes)).0.into_owned(), label);
    }
    let trimmed = trim_partial_utf8(bytes, truncated);
    if let Ok(text) = std::str::from_utf8(trimmed) {
        return (text.to_string(), "UTF-8");
    }
    (encoding_rs::BIG5.decode_without_bom_handling(trim_partial_big5(bytes, truncated)).0.into_owned(), "Big5（CP950）")
}

fn even(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.len() & !1]
}

/// 被截斷時去掉結尾不完整的 UTF-8 字元。
fn trim_partial_utf8(bytes: &[u8], truncated: bool) -> &[u8] {
    if !truncated {
        return bytes;
    }
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => &bytes[..e.valid_up_to()],
        _ => bytes,
    }
}

/// 被截斷時，結尾若是落單的 Big5 前導位元組就去掉。
fn trim_partial_big5(bytes: &[u8], truncated: bool) -> &[u8] {
    if !truncated {
        return bytes;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] >= 0x81 {
            if i + 1 >= bytes.len() {
                return &bytes[..i];
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    bytes
}

fn text_content(bytes: &[u8], truncated: bool, known_text: bool) -> Content {
    if !looks_like_text(&bytes[..bytes.len().min(SNIFF_LIMIT)]) {
        return if known_text { none("內容看起來不是文字".into()) } else { Content::None { reason: None } };
    }
    let (text, encoding) = decode_text(bytes, truncated);
    Content::Text { text, encoding: encoding.into(), truncated }
}

/// 從壓縮檔內開啟檔案時用的暫存位置。
pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join("perry-file-manager-preview")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn kinds_follow_extensions() {
        assert_eq!(kind_of("a.PNG"), FileKind::Image);
        assert_eq!(kind_of("doc.pdf"), FileKind::Pdf);
        assert_eq!(kind_of("song.mp3"), FileKind::Audio);
        assert_eq!(kind_of("clip.webm"), FileKind::Video);
        assert_eq!(kind_of("main.rs"), FileKind::Text);
        assert_eq!(kind_of("Makefile"), FileKind::Text);
        assert_eq!(kind_of(".gitignore"), FileKind::Text);
        assert_eq!(kind_of("a.zip"), FileKind::Archive);
        assert_eq!(kind_of("setup.exe"), FileKind::Unknown);
    }

    #[test]
    fn decodes_utf8_utf16_and_big5() {
        assert_eq!(decode_text("中文 abc".as_bytes(), false), ("中文 abc".into(), "UTF-8"));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice("嗨".as_bytes());
        assert_eq!(decode_text(&bom, false).0, "嗨");

        let mut le = vec![0xFF, 0xFE];
        le.extend("台灣".encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode_text(&le, false), ("台灣".into(), "UTF-16 LE"));
        let mut be = vec![0xFE, 0xFF];
        be.extend("台灣".encode_utf16().flat_map(|u| u.to_be_bytes()));
        assert_eq!(decode_text(&be, false), ("台灣".into(), "UTF-16 BE"));
        let no_bom: Vec<u8> = "hello world".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_text(&no_bom, false), ("hello world".into(), "UTF-16 LE"));

        let (big5, _, _) = encoding_rs::BIG5.encode("繁體中文測試");
        assert_eq!(decode_text(&big5, false), ("繁體中文測試".into(), "Big5（CP950）"));
    }

    #[test]
    fn truncated_text_drops_partial_characters() {
        let bytes = "中文".as_bytes();
        assert_eq!(decode_text(&bytes[..4], true), ("中".into(), "UTF-8"));
        let (big5, _, _) = encoding_rs::BIG5.encode("測試測");
        let cut = &big5[..big5.len() - 1];
        assert_eq!(decode_text(cut, true).0, "測試");
    }

    #[test]
    fn binary_is_not_text() {
        assert!(!looks_like_text(&[0x4D, 0x5A, 0x90, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, 0x00]));
        assert!(looks_like_text(b"plain\r\ntext\t"));
        assert!(looks_like_text(b""));
    }

    #[test]
    fn previews_text_files_with_limit() {
        let tmp = temp();
        let small = tmp.path().join("note.txt");
        fs::write(&small, "第一行\n第二行").unwrap();
        let p = preview(&small, tmp.path()).unwrap();
        assert_eq!(p.name, "note.txt");
        assert_eq!(p.size, Some(19));
        match p.content {
            Content::Text { text, truncated, .. } => {
                assert_eq!(text, "第一行\n第二行");
                assert!(!truncated);
            }
            other => panic!("{other:?}"),
        }

        let big = tmp.path().join("big.log");
        fs::write(&big, "a".repeat(TEXT_LIMIT + 10)).unwrap();
        match preview(&big, tmp.path()).unwrap().content {
            Content::Text { text, truncated, .. } => {
                assert_eq!(text.len(), TEXT_LIMIT);
                assert!(truncated);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unknown_files_are_sniffed() {
        let tmp = temp();
        let text = tmp.path().join("data.xyz");
        fs::write(&text, "key = value").unwrap();
        assert!(matches!(preview(&text, tmp.path()).unwrap().content, Content::Text { .. }));
        let bin = tmp.path().join("app.bin");
        fs::write(&bin, [0u8, 1, 2, 3, 0, 0, 7, 8]).unwrap();
        assert!(matches!(preview(&bin, tmp.path()).unwrap().content, Content::None { reason: None }));
    }

    #[test]
    fn media_returns_file_path() {
        let tmp = temp();
        let img = tmp.path().join("pic.png");
        fs::write(&img, [0x89, b'P', b'N', b'G']).unwrap();
        match preview(&img, tmp.path()).unwrap().content {
            Content::Image { src } => assert_eq!(src, paths::to_string(&paths::normalize(&img))),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn folder_counts_direct_children() {
        let tmp = temp();
        fs::write(tmp.path().join("a.txt"), "12345").unwrap();
        fs::write(tmp.path().join("b.txt"), "123").unwrap();
        fs::create_dir(tmp.path().join("sub")).unwrap();
        fs::write(tmp.path().join("sub").join("deep.txt"), "not counted").unwrap();
        let p = preview(tmp.path(), tmp.path()).unwrap();
        assert!(p.is_dir);
        match p.content {
            Content::Folder { folders, files, total_size, truncated } => {
                assert_eq!((folders, files, total_size, truncated), (1, 2, 8, false));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn previews_archives_and_their_entries() {
        let tmp = temp();
        let zip = tmp.path().join("pack.zip");
        archive::tests::make_zip(&zip, &[("notes/readme.md", b"# Title"), ("img/a.png", b"\x89PNG")]);

        match preview(&zip, tmp.path()).unwrap().content {
            Content::Archive(summary) => {
                assert_eq!(summary.total_entries, 2);
                assert_eq!(summary.entries[0].name, "notes/readme.md");
            }
            other => panic!("{other:?}"),
        }

        let inner = preview(&zip.join("notes").join("readme.md"), tmp.path()).unwrap();
        assert!(inner.in_archive);
        assert!(matches!(inner.content, Content::Text { ref text, .. } if text == "# Title"));

        let cache = tmp.path().join("cache");
        match preview(&zip.join("img").join("a.png"), &cache).unwrap().content {
            Content::Image { src } => {
                assert!(Path::new(&src).starts_with(&cache));
                assert_eq!(fs::read(&src).unwrap(), b"\x89PNG");
            }
            other => panic!("{other:?}"),
        }

        match preview(&zip.join("notes"), tmp.path()).unwrap().content {
            Content::Folder { files, .. } => assert_eq!(files, 1),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn serializes_with_kind_tag() {
        let json = serde_json::to_value(Content::Folder { folders: 1, files: 2, total_size: 3, truncated: false }).unwrap();
        assert_eq!(json["kind"], "folder");
        assert_eq!(json["totalSize"], 3);
        let json = serde_json::to_value(Content::None { reason: None }).unwrap();
        assert_eq!(json["kind"], "none");
    }
}
