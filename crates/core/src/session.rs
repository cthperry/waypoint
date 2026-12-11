//! 工作階段：把分頁與左右窗格路徑存成 JSON，重開程式時還原。

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Left,
    Right,
}

/// 清單依哪一欄排序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortColumn {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SortSpec {
    pub column: SortColumn,
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    pub left: String,
    pub right: String,
    #[serde(default)]
    pub active: Side,
    /// 各窗格的排序；舊版的工作階段沒有這兩個欄位，用預設的名稱遞增。
    #[serde(default)]
    pub left_sort: SortSpec,
    #[serde(default)]
    pub right_sort: SortSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub tabs: Vec<TabSnapshot>,
    #[serde(default)]
    pub selected: usize,
}

impl SessionSnapshot {
    /// 已不存在的資料夾改成 fallback，選取的分頁限制在範圍內。
    pub fn sanitized(mut self, fallback: &str) -> Self {
        let usable = |p: &str| {
            if !p.trim().is_empty() && Path::new(p).is_dir() {
                p.to_string()
            } else {
                fallback.to_string()
            }
        };
        for tab in &mut self.tabs {
            tab.left = usable(&tab.left);
            tab.right = usable(&tab.right);
        }
        self.selected = self.selected.min(self.tabs.len().saturating_sub(1));
        self
    }
}

pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 先寫到暫存檔再換名，寫到一半當機也不會毀掉舊的工作階段。
    pub fn save(&self, snapshot: &SessionSnapshot) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = self.path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(snapshot).map_err(io::Error::other)?;
        fs::write(&temp, json)?;
        fs::rename(&temp, &self.path)
    }

    /// 讀取上次的工作階段；沒有檔案、內容損壞或沒有分頁時回傳 None。
    pub fn load(&self) -> Option<SessionSnapshot> {
        let text = fs::read_to_string(&self.path).ok()?;
        let mut snapshot: SessionSnapshot = serde_json::from_str(&text).ok()?;
        if snapshot.tabs.is_empty() {
            return None;
        }
        snapshot.selected = snapshot.selected.min(snapshot.tabs.len() - 1);
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(l: &str, r: &str) -> TabSnapshot {
        TabSnapshot { left: l.into(), right: r.into(), active: Side::Right, left_sort: SortSpec::default(), right_sort: SortSpec { column: SortColumn::Size, descending: true } }
    }

    #[test]
    fn round_trips_through_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SessionStore::new(tmp.path().join("sub").join("session.json"));
        let snap = SessionSnapshot { tabs: vec![tab("a", "b"), tab("c", "d")], selected: 1 };
        store.save(&snap).unwrap();
        assert_eq!(store.load(), Some(snap));
    }

    #[test]
    fn missing_corrupt_or_empty_sessions_load_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SessionStore::new(tmp.path().join("session.json"));
        assert_eq!(store.load(), None);
        fs::write(store.path(), "{ not json").unwrap();
        assert_eq!(store.load(), None);
        fs::write(store.path(), r#"{"tabs":[],"selected":0}"#).unwrap();
        assert_eq!(store.load(), None);
    }

    #[test]
    fn selected_index_is_clamped() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SessionStore::new(tmp.path().join("session.json"));
        fs::write(store.path(), r#"{"tabs":[{"left":"a","right":"b"}],"selected":9}"#).unwrap();
        let snap = store.load().unwrap();
        assert_eq!(snap.selected, 0);
        assert_eq!(snap.tabs[0].active, Side::Left);
        assert_eq!(snap.tabs[0].left_sort, SortSpec { column: SortColumn::Name, descending: false }, "舊版工作階段沒有排序欄位");
    }

    #[test]
    fn sort_settings_are_saved() {
        let json = r#"{"tabs":[{"left":"a","right":"b","leftSort":{"column":"modified","descending":true},"rightSort":{"column":"type"}}]}"#;
        let snap: SessionSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snap.tabs[0].left_sort, SortSpec { column: SortColumn::Modified, descending: true });
        assert_eq!(snap.tabs[0].right_sort, SortSpec { column: SortColumn::Type, descending: false });
        let back = serde_json::to_string(&snap).unwrap();
        assert!(back.contains(r#""leftSort":{"column":"modified","descending":true}"#), "{back}");
    }

    #[test]
    fn missing_folders_fall_back() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().to_string_lossy().into_owned();
        let gone = tmp.path().join("gone").to_string_lossy().into_owned();
        let snap = SessionSnapshot { tabs: vec![tab(&real, &gone)], selected: 0 }.sanitized("FALLBACK");
        assert_eq!(snap.tabs[0].left, real);
        assert_eq!(snap.tabs[0].right, "FALLBACK");
    }
}
