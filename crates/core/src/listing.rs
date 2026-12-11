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

    // 項目路徑直接用字串接起來，省掉每列建立 PathBuf 再轉字串的兩次配置。
    let mut prefix = paths::to_string(&full);
    if !prefix.ends_with(std::path::is_separator) {
        prefix.push(std::path::MAIN_SEPARATOR);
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
        let mut path = String::with_capacity(prefix.len() + name.len());
        path.push_str(&prefix);
        path.push_str(&name);
        entries.push(FileEntry {
            name,
            path,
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
///
/// 每個名稱先轉成排序鍵再平行排序：十萬個項目時，逐次比較都重新拆字元的寫法要三百多毫秒，
/// 預先算好排序鍵後只要幾十毫秒。
pub fn sort(entries: &mut Vec<FileEntry>) {
    use rayon::prelude::*;
    let mut keyed: Vec<(bool, natural::Key, FileEntry)> =
        std::mem::take(entries).into_par_iter().map(|e| (!e.is_dir, natural::Key::new(&e.name), e)).collect();
    keyed.par_sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    *entries = keyed.into_iter().map(|(_, _, e)| e).collect();
}

/// 傳給介面的精簡格式：各欄位分開成陣列，項目路徑由資料夾路徑加名稱組成，不必每列重複。
/// 十萬個項目時資料量約為逐列物件的三分之一，介面解析也快很多。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactListing {
    pub path: String,
    pub parent: Option<String>,
    pub crumbs: Vec<paths::Crumb>,
    pub archive: Option<String>,
    /// 組合項目路徑用的分隔符號（資料夾路徑已以分隔符號結尾時不加）。
    pub sep: &'static str,
    pub names: Vec<String>,
    /// 位元旗標：1 資料夾、2 連結、4 隱藏。
    pub flags: Vec<u8>,
    /// 位元組；資料夾為 null。
    pub sizes: Vec<Option<u64>>,
    /// 修改時間（Unix 毫秒）。
    pub modified: Vec<Option<i64>>,
    /// 只有在某些項目的路徑不是「資料夾路徑 + 名稱」時才附上完整路徑。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

pub const FLAG_DIR: u8 = 1;
pub const FLAG_LINK: u8 = 2;
pub const FLAG_HIDDEN: u8 = 4;

impl From<Listing> for CompactListing {
    fn from(listing: Listing) -> Self {
        let sep = std::path::MAIN_SEPARATOR_STR;
        let prefix = if listing.path.ends_with(std::path::is_separator) { listing.path.clone() } else { format!("{}{sep}", listing.path) };
        let simple = listing.entries.iter().all(|e| e.path.len() == prefix.len() + e.name.len() && e.path.starts_with(&prefix) && e.path.ends_with(&e.name));
        let n = listing.entries.len();
        let mut out = CompactListing {
            path: listing.path,
            parent: listing.parent,
            crumbs: listing.crumbs,
            archive: listing.archive,
            sep,
            names: Vec::with_capacity(n),
            flags: Vec::with_capacity(n),
            sizes: Vec::with_capacity(n),
            modified: Vec::with_capacity(n),
            paths: (!simple).then(|| Vec::with_capacity(n)),
        };
        for e in listing.entries {
            out.flags.push((u8::from(e.is_dir) * FLAG_DIR) | (u8::from(e.is_link) * FLAG_LINK) | (u8::from(e.hidden) * FLAG_HIDDEN));
            out.sizes.push(e.size);
            out.modified.push(e.modified);
            if let Some(paths) = &mut out.paths {
                paths.push(e.path);
            }
            out.names.push(e.name);
        }
        out
    }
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
    fn compact_form_keeps_every_field() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "12345").unwrap();
        fs::create_dir(tmp.path().join("sub")).unwrap();
        let listing = list(tmp.path(), false).unwrap();
        let expected = listing.entries.clone();
        let compact = CompactListing::from(listing);
        assert!(compact.paths.is_none(), "一般資料夾的路徑可由名稱組出");
        assert_eq!(compact.names, ["sub", "a.txt"]);
        assert_eq!(compact.flags, [FLAG_DIR, 0]);
        assert_eq!(compact.sizes, [None, Some(5)]);
        for (i, e) in expected.iter().enumerate() {
            let joined = if compact.path.ends_with(compact.sep) { format!("{}{}", compact.path, compact.names[i]) } else { format!("{}{}{}", compact.path, compact.sep, compact.names[i]) };
            assert_eq!(joined, e.path);
            assert_eq!(compact.modified[i], e.modified);
        }
        let json = serde_json::to_string(&compact).unwrap();
        assert!(!json.contains("\"paths\""));
    }

    #[test]
    fn compact_form_falls_back_to_full_paths() {
        let entry = |name: &str, path: &str| FileEntry { name: name.into(), path: path.into(), is_dir: false, is_link: true, hidden: true, size: Some(1), modified: None };
        let listing = Listing {
            path: "/x".into(),
            parent: None,
            crumbs: vec![],
            entries: vec![entry("a", "/x/a"), entry("b", "/elsewhere/b")],
            archive: None,
        };
        let compact = CompactListing::from(listing);
        assert_eq!(compact.paths.as_deref(), Some(&["/x/a".to_string(), "/elsewhere/b".to_string()][..]));
        assert_eq!(compact.flags, [FLAG_LINK | FLAG_HIDDEN; 2]);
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
