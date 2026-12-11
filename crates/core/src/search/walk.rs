//! 可攜式的平行資料夾列舉：每個資料夾一個工作，讀完把子項目一次加進索引，
//! 再為子資料夾排新的工作。不進入連結／重新分析點（避免繞圈），讀不到的資料夾直接略過。
//!
//! Windows 上用 `FindFirstFileExW`（基本資訊 + 大量擷取），一次拿到名稱、屬性、大小與修改時間；
//! 其他系統用 `std::fs::read_dir`。

use super::index::{BuildMethod, IndexBuilder, NewEntry, RootIndex, NONE};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// 資料夾裡的一個項目。
#[derive(Debug, Clone)]
pub(crate) struct Child {
    pub name: String,
    pub is_dir: bool,
    pub hidden: bool,
    /// 是否要往下列舉（資料夾且不是連結）。
    pub descend: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

/// 平行列舉 `root` 並建立索引。`progress` 會隨時加上已列舉的項目數，`cancel` 設為 true 會盡快停下。
pub fn walk(root: &Path, progress: &AtomicU64, cancel: &AtomicBool) -> RootIndex {
    let root_text = root.to_string_lossy().into_owned();
    let builder = Mutex::new(IndexBuilder::new(&root_text, std::path::MAIN_SEPARATOR));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 8) * 2;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("perry-index-{i}"))
        .build();
    let builder_ref = &builder;
    match pool {
        Ok(pool) => pool.scope(|s| visit(s, root.to_path_buf(), NONE, builder_ref, progress, cancel)),
        Err(_) => rayon::scope(|s| visit(s, root.to_path_buf(), NONE, builder_ref, progress, cancel)),
    }
    builder.into_inner().unwrap_or_else(|e| e.into_inner()).finish(BuildMethod::Walk)
}

fn visit<'s>(
    s: &rayon::Scope<'s>,
    dir: PathBuf,
    id: u32,
    builder: &'s Mutex<IndexBuilder>,
    progress: &'s AtomicU64,
    cancel: &'s AtomicBool,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let Ok(children) = read_children(&dir) else { return };
    if children.is_empty() {
        return;
    }
    let mut subdirs = Vec::new();
    {
        let mut b = builder.lock().unwrap_or_else(|e| e.into_inner());
        for c in &children {
            let child = b.push(
                id,
                &NewEntry {
                    name: &c.name,
                    is_dir: c.is_dir,
                    hidden: c.hidden,
                    meta_known: true,
                    size: c.size,
                    modified: c.modified,
                },
            );
            if child == NONE {
                break;
            }
            if c.descend {
                subdirs.push((child, &c.name));
            }
        }
    }
    progress.fetch_add(children.len() as u64, Ordering::Relaxed);
    for (child, name) in subdirs {
        let path = dir.join(name);
        s.spawn(move |s| visit(s, path, child, builder, progress, cancel));
    }
}

/// 單一路徑目前的狀態（不跟隨連結）。名稱取自路徑的最後一段。
pub(crate) fn describe(path: &Path) -> io::Result<Child> {
    let meta = std::fs::symlink_metadata(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let modified =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
    #[cfg(windows)]
    let (is_dir, hidden, descend) = {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        const DIRECTORY: u32 = 0x10;
        const REPARSE: u32 = 0x400;
        let attrs = meta.file_attributes();
        let is_dir = attrs & DIRECTORY != 0;
        (is_dir, attrs & (HIDDEN | SYSTEM) != 0, is_dir && attrs & REPARSE == 0)
    };
    #[cfg(not(windows))]
    let (is_dir, hidden, descend) = {
        let is_dir = meta.is_dir();
        (is_dir, name.starts_with('.'), is_dir && !meta.file_type().is_symlink())
    };
    Ok(Child { size: (!is_dir).then_some(meta.len()), modified, is_dir, hidden, descend, name })
}

#[cfg(not(windows))]
pub(crate) fn read_children(dir: &Path) -> io::Result<Vec<Child>> {
    use std::time::UNIX_EPOCH;
    let mut out = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let Ok(meta) = item.metadata() else { continue };
        let ft = meta.file_type();
        let is_dir = ft.is_dir();
        out.push(Child {
            hidden: name.starts_with('.'),
            descend: is_dir && !ft.is_symlink(),
            size: (!is_dir).then_some(meta.len()),
            modified: meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64),
            is_dir,
            name,
        });
    }
    Ok(out)
}

#[cfg(windows)]
pub(crate) fn read_children(dir: &Path) -> io::Result<Vec<Child>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
    };

    let pattern = long_path(dir).join("*");
    let wide: Vec<u16> = pattern.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    // SAFETY: wide 以 0 結尾，data 是正確大小的輸出緩衝區。
    let handle = unsafe {
        FindFirstFileExW(
            wide.as_ptr(),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut out = Vec::new();
    loop {
        let len = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
        let name = String::from_utf16_lossy(&data.cFileName[..len]);
        if name != "." && name != ".." {
            let attrs = data.dwFileAttributes;
            let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
            let size = ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64;
            let ft = ((data.ftLastWriteTime.dwHighDateTime as u64) << 32) | data.ftLastWriteTime.dwLowDateTime as u64;
            out.push(Child {
                name,
                is_dir,
                // 與清單一致：隱藏或系統屬性都算隱藏
                hidden: attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0,
                descend: is_dir && attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                size: (!is_dir).then_some(size),
                modified: filetime_to_unix_ms(ft),
            });
        }
        // SAFETY: handle 是有效的搜尋代碼。
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            break;
        }
    }
    // SAFETY: 同上，只關一次。
    unsafe { FindClose(handle) };
    Ok(out)
}

/// FILETIME（1601 起的 100 奈秒）→ Unix 毫秒；0 表示沒有。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn filetime_to_unix_ms(ft: u64) -> Option<i64> {
    (ft != 0).then(|| (ft as i64 - 116_444_736_000_000_000) / 10_000)
}

/// 加上 `\\?\` 前綴以支援超過 260 字元的路徑。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn long_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\") {
        path.to_path_buf()
    } else if let Some(unc) = s.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{unc}"))
    } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
        PathBuf::from(format!(r"\\?\{s}"))
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn walks_tree_and_records_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::create_dir_all(root.join("報告")).unwrap();
        fs::write(root.join("a/b/c/deep.txt"), "12345").unwrap();
        fs::write(root.join("報告/期末.docx"), "x").unwrap();
        fs::write(root.join(".hidden"), "").unwrap();
        mark_hidden(&root.join(".hidden"));
        for i in 0..50 {
            fs::write(root.join(format!("a/f{i}.log")), "").unwrap();
        }

        let progress = AtomicU64::new(0);
        let idx = walk(root, &progress, &AtomicBool::new(false));
        assert_eq!(idx.len(), 4 + 1 + 1 + 1 + 50);
        assert_eq!(progress.load(Ordering::Relaxed), idx.len() as u64);
        assert_eq!(idx.method(), BuildMethod::Walk);

        let deep = (0..idx.len() as u32).find(|&i| idx.name(i) == "deep.txt").unwrap();
        assert_eq!(std::path::PathBuf::from(idx.path(deep)), root.join("a/b/c/deep.txt"));
        assert_eq!(idx.known_meta(deep).unwrap().0, Some(5));
        let hidden = (0..idx.len() as u32).find(|&i| idx.name(i) == ".hidden").unwrap();
        assert!(idx.is_hidden(hidden));
        let docx = (0..idx.len() as u32).find(|&i| idx.name(i) == "期末.docx").unwrap();
        assert!(idx.pinyin_key(docx).is_some());
    }

    /// Windows 看檔案屬性（點開頭不算隱藏），其他平台看點開頭。
    #[cfg(windows)]
    fn mark_hidden(path: &Path) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        assert_ne!(unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN) }, 0);
    }

    #[cfg(not(windows))]
    fn mark_hidden(_path: &Path) {}

    #[test]
    fn missing_root_gives_empty_index() {
        let idx = walk(Path::new("/definitely/not/here"), &AtomicU64::new(0), &AtomicBool::new(false));
        assert!(idx.is_empty());
    }

    #[test]
    fn cancel_stops_early() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("x/y")).unwrap();
        let idx = walk(dir.path(), &AtomicU64::new(0), &AtomicBool::new(true));
        assert!(idx.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_loops_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a")).unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("a/loop")).unwrap();
        let idx = walk(dir.path(), &AtomicU64::new(0), &AtomicBool::new(false));
        assert_eq!(idx.len(), 2);
        let link = (0..2).find(|&i| idx.name(i) == "loop").unwrap();
        assert!(!idx.is_dir(link));
    }

    #[test]
    fn long_path_prefixes() {
        assert_eq!(long_path(Path::new(r"C:\Users")), PathBuf::from(r"\\?\C:\Users"));
        assert_eq!(long_path(Path::new(r"\\server\share")), PathBuf::from(r"\\?\UNC\server\share"));
        assert_eq!(long_path(Path::new(r"\\?\C:\x")), PathBuf::from(r"\\?\C:\x"));
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), Some(0));
        assert_eq!(filetime_to_unix_ms(0), None);
    }
}
