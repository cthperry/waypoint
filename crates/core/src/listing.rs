//! 列出資料夾內容：資料夾在前、自然排序，略過讀不到的項目。

use crate::{natural, paths};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub hidden: bool,
    /// 位元組；資料夾為 None。
    pub size: Option<u64>,
    /// 修改時間（Unix 毫秒）。
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: String,
    pub parent: Option<String>,
    pub crumbs: Vec<paths::Crumb>,
    pub entries: Vec<FileEntry>,
    /// 位於壓縮檔內時為壓縮檔路徑（唯讀）。
    pub archive: Option<String>,
}

pub fn list(path: &Path, show_hidden: bool) -> io::Result<Listing> {
    let full = paths::normalize(path);
    if let Some(location) = crate::archive::locate(&full) {
        return crate::archive::list(&location);
    }
    let meta = fs::metadata(&full)?;
    if !meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotADirectory, "這不是資料夾"));
    }

    let mut entries = Vec::new();
    for item in fs::read_dir(&full)? {
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let hidden = is_hidden(&name, &meta);
        if hidden && !show_hidden {
            continue;
        }
        let is_link = meta.file_type().is_symlink();
        let is_dir = if is_link {
            fs::metadata(item.path()).map(|m| m.is_dir()).unwrap_or(false)
        } else {
            meta.is_dir()
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        entries.push(FileEntry {
            name,
            path: paths::to_string(&item.path()),
            is_dir,
            is_link,
            hidden,
            size: if is_dir { None } else { Some(meta.len()) },
            modified,
        });
    }
    sort(&mut entries);

    Ok(Listing {
        path: paths::to_string(&full),
        parent: paths::parent(&full).map(|p| paths::to_string(&p)),
        crumbs: paths::breadcrumbs(&full),
        entries,
        archive: None,
    })
}

/// 資料夾在前，同類型依自然排序。
pub fn sort(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural::compare(&a.name, &b.name)));
}

#[cfg(windows)]
fn is_hidden(_name: &str, meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &fs::Metadata) -> bool {
    name.starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_in_natural_order() {
        let tmp = tempfile::tempdir().unwrap();
        for f in ["b10.txt", "b2.txt", "a.txt"] {
            fs::write(tmp.path().join(f), "12345").unwrap();
        }
        fs::create_dir(tmp.path().join("zeta")).unwrap();
        let listing = list(tmp.path(), false).unwrap();
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["zeta", "a.txt", "b2.txt", "b10.txt"]);
        assert_eq!(listing.entries[1].size, Some(5));
        assert_eq!(listing.entries[0].size, None);
        assert!(listing.entries[1].modified.is_some());
        assert_eq!(listing.crumbs.last().unwrap().path, listing.path);
    }

    #[cfg(not(windows))]
    #[test]
    fn hidden_items_are_skipped_unless_asked() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(".secret"), "").unwrap();
        fs::write(tmp.path().join("open.txt"), "").unwrap();
        assert_eq!(list(tmp.path(), false).unwrap().entries.len(), 1);
        assert_eq!(list(tmp.path(), true).unwrap().entries.len(), 2);
    }

    #[test]
    fn listing_a_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        fs::write(&file, "").unwrap();
        assert!(list(&file, false).is_err());
        assert!(list(&tmp.path().join("missing"), false).is_err());
    }
}
