//! 新增資料夾：取「新增資料夾」、「新增資料夾 (2)」…這類不重複的名稱。

use crate::paths;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const NEW_FOLDER: &str = "新增資料夾";

/// 第 n 個候選名稱：1 是「新增資料夾」，之後是「新增資料夾 (n)」（和 Windows 檔案總管相同）。
pub fn candidate(n: usize) -> String {
    if n <= 1 {
        NEW_FOLDER.to_string()
    } else {
        format!("{NEW_FOLDER} ({n})")
    }
}

/// 在 `dir` 建立新資料夾並回傳路徑。直接嘗試建立，已存在就換下一個名稱，
/// 不會因為「先檢查再建立」之間被別的程式搶先而失敗。
pub fn new_folder(dir: &Path) -> io::Result<PathBuf> {
    let dir = paths::normalize(dir);
    if !dir.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "目前的資料夾已不存在。"));
    }
    for n in 1..10_000 {
        let path = dir.join(candidate(n));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("找不到可用的資料夾名稱。"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_explorer() {
        assert_eq!(candidate(1), "新增資料夾");
        assert_eq!(candidate(2), "新增資料夾 (2)");
        assert_eq!(candidate(10), "新增資料夾 (10)");
    }

    #[test]
    fn creates_unique_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let first = new_folder(tmp.path()).unwrap();
        let second = new_folder(tmp.path()).unwrap();
        // 同名檔案也要跳過
        fs::write(tmp.path().join("新增資料夾 (3)"), "").unwrap();
        let fourth = new_folder(tmp.path()).unwrap();
        assert_eq!(first.file_name().unwrap(), "新增資料夾");
        assert_eq!(second.file_name().unwrap(), "新增資料夾 (2)");
        assert_eq!(fourth.file_name().unwrap(), "新增資料夾 (4)");
        assert!(first.is_dir() && second.is_dir() && fourth.is_dir());
        // 刪掉中間的，下一個會補上空位
        fs::remove_dir(&second).unwrap();
        assert_eq!(new_folder(tmp.path()).unwrap().file_name().unwrap(), "新增資料夾 (2)");
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(new_folder(&tmp.path().join("gone")).is_err());
    }
}
