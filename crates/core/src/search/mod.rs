//! 整台電腦的檔名搜尋。
//!
//! - [`index`]：精簡的記憶體索引（名稱池 + 父項目編號），400 萬筆約數百 MB。
//! - [`walk`]：平行列舉資料夾建立索引（各平台通用）。
//! - [`mft`]：Windows NTFS 快速路徑，直接列舉主檔案表（需要系統管理員權限）。
//! - [`query`]：搜尋語法解析。
//! - [`engine`]：執行查詢與排序。
//! - [`pinyin_key`]：中文名稱的拼音與注音比對。
//! - [`store`]：索引存檔與載入（自訂二進位格式，含版本與檢查碼）。
//! - [`usn`]：NTFS 變更日誌增量更新；[`watch`]：其他索引用資料夾監看增量更新。
//! - [`frecency`]：常用項目（開啟次數與最近開啟時間）加權。
//! - [`service`]：整合以上：啟動時載入存檔、背景更新、即時套用變更、定時存檔。

pub mod engine;
pub mod frecency;
pub mod index;
pub mod mft;
pub mod pinyin_key;
pub mod query;
pub mod service;
pub mod store;
pub mod usn;
pub mod walk;
pub mod watch;

#[cfg(test)]
pub(crate) mod testutil;

pub use engine::{search, Hit, SearchOptions, SearchResult};
pub use index::{BuildMethod, RootIndex};
pub use query::{parse, Clock, Query};
pub use service::{Service, SearchStatus};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Instant;

/// 建立一個根目錄的索引：Windows 的 NTFS 磁碟根目錄先試 MFT，不行（權限不足等）再逐一列舉。
pub fn build(root: &Path, progress: &AtomicU64, cancel: &AtomicBool) -> RootIndex {
    let started = Instant::now();
    #[cfg(windows)]
    let mut idx = match mft::build(root, progress, cancel) {
        Ok(idx) if !idx.is_empty() => idx,
        _ => walk::walk(root, progress, cancel),
    };
    #[cfg(not(windows))]
    let mut idx = walk::walk(root, progress, cancel);
    idx.set_build_ms(started.elapsed().as_millis() as u64);
    idx
}

/// 預設要索引的位置：Windows 是所有本機固定磁碟，其他系統是家目錄。
pub fn default_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
        // SAFETY: 沒有參數。
        let mask = unsafe { GetLogicalDrives() };
        let roots: Vec<PathBuf> = (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| format!("{}:\\", (b'A' + i) as char))
            .filter(|root| {
                let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: wide 以 0 結尾。
                unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
            })
            .map(PathBuf::from)
            .collect();
        if !roots.is_empty() {
            return roots;
        }
    }
    vec![crate::paths::home_dir().unwrap_or_else(|| PathBuf::from("/"))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_search_a_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("文件/2026")).unwrap();
        std::fs::write(dir.path().join("文件/2026/期末報告.pdf"), vec![0u8; 2048]).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "hi").unwrap();
        let idx = build(dir.path(), &AtomicU64::new(0), &AtomicBool::new(false));
        let roots = [std::sync::Arc::new(idx)];
        let clock = Clock { now_ms: 0, utc_offset_minutes: 480 };
        let result = search(&roots, &parse("bg ext:pdf size:>1kb", clock).unwrap(), &SearchOptions::default());
        assert_eq!(result.total, 1);
        let hit = &result.hits[0];
        assert_eq!(PathBuf::from(&hit.path), dir.path().join("文件/2026/期末報告.pdf"));
        assert_eq!(PathBuf::from(&hit.folder), dir.path().join("文件/2026"));
        assert_eq!(hit.size, Some(2048));

        let scope = dir.path().join("文件").to_string_lossy().into_owned();
        let scoped = SearchOptions { scope: Some(scope), ..Default::default() };
        assert_eq!(search(&roots, &parse("wj", clock).unwrap(), &scoped).total, 0, "範圍資料夾本身不算");
        assert_eq!(search(&roots, &parse("2026", clock).unwrap(), &scoped).total, 1);
    }

    /// 量測實際資料夾的建立時間：
    /// `PERRY_INDEX_ROOT=/usr cargo test --release -p perry-core bench_real_walk -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_real_walk() {
        let root = std::env::var("PERRY_INDEX_ROOT").unwrap_or_else(|_| "/usr".into());
        let progress = AtomicU64::new(0);
        let idx = build(Path::new(&root), &progress, &AtomicBool::new(false));
        println!("{root}: {} 筆，{} ms，約 {} MB", idx.len(), idx.build_ms(), idx.memory_bytes() / 1_048_576);
    }
}
