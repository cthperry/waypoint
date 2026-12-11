//! 側邊欄的「常用位置」：桌面、文件、下載、圖片。
//! 只列出實際存在的資料夾；被 OneDrive 接管（資料夾移到 OneDrive 底下）時改用 OneDrive 裡的那一個。

use crate::paths;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// 固定代號：desktop、documents、downloads、pictures。
    pub id: &'static str,
    /// 顯示名稱。
    pub label: &'static str,
    pub path: String,
}

const KNOWN: [(&str, &str, &str); 4] = [
    ("desktop", "桌面", "Desktop"),
    ("documents", "文件", "Documents"),
    ("downloads", "下載", "Downloads"),
    ("pictures", "圖片", "Pictures"),
];

/// 依序在家目錄、OneDrive 資料夾找每個常用位置；都沒有就略過。
pub fn user_places(home: &Path, onedrive: Option<&Path>) -> Vec<Place> {
    let mut roots: Vec<PathBuf> = vec![home.to_path_buf()];
    if let Some(od) = onedrive {
        roots.push(od.to_path_buf());
    }
    roots.push(home.join("OneDrive"));
    KNOWN
        .iter()
        .filter_map(|&(id, label, folder)| {
            roots
                .iter()
                .map(|root| root.join(folder))
                .find(|p| p.is_dir())
                .map(|p| Place { id, label, path: paths::to_string(&p) })
        })
        .collect()
}

/// 目前使用者的常用位置（OneDrive 位置讀環境變數 `OneDrive`）。
pub fn current_user_places() -> Vec<Place> {
    let Some(home) = paths::home_dir() else { return Vec::new() };
    let onedrive = std::env::var_os("OneDrive").map(PathBuf::from);
    user_places(&home, onedrive.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn lists_existing_folders_in_fixed_order() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fs::create_dir(home.join("Pictures")).unwrap();
        fs::create_dir(home.join("Desktop")).unwrap();
        let places = user_places(home, None);
        let ids: Vec<_> = places.iter().map(|p| p.id).collect();
        assert_eq!(ids, ["desktop", "pictures"]);
        assert_eq!(places[0].label, "桌面");
        assert_eq!(places[0].path, paths::to_string(&home.join("Desktop")));
    }

    #[test]
    fn falls_back_to_onedrive_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let od = tmp.path().join("OneDrive - 公司");
        fs::create_dir_all(home.join("Downloads")).unwrap();
        fs::create_dir_all(od.join("Desktop")).unwrap();
        fs::create_dir_all(home.join("OneDrive").join("Documents")).unwrap();
        // 家目錄底下也有桌面時優先用家目錄的
        let places = user_places(&home, Some(&od));
        let found: Vec<_> = places.iter().map(|p| (p.id, p.path.clone())).collect();
        assert_eq!(
            found,
            [
                ("desktop", paths::to_string(&od.join("Desktop"))),
                ("documents", paths::to_string(&home.join("OneDrive").join("Documents"))),
                ("downloads", paths::to_string(&home.join("Downloads"))),
            ]
        );
        fs::create_dir_all(home.join("Desktop")).unwrap();
        assert_eq!(user_places(&home, Some(&od))[0].path, paths::to_string(&home.join("Desktop")));
    }

    #[test]
    fn missing_home_gives_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(user_places(&tmp.path().join("nope"), None).is_empty());
    }
}
