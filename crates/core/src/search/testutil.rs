//! 測試與效能量測共用的合成索引。

use super::index::{BuildMethod, IndexBuilder, NewEntry, RootIndex, NONE};

const JAN_2026: i64 = 1_767_225_600_000;

/// 合成 `n` 筆的索引（約十二分之一是資料夾，名稱含中英文）。
/// `mft` 為 true 時像 MFT 建立的索引：每筆都有檔案參照編號，沒有大小與日期。
pub(crate) fn synthetic_with(n: u32, mft: bool) -> RootIndex {
    let words = [
        "report",
        "photo",
        "invoice",
        "readme",
        "config",
        "data",
        "backup",
        "project",
        "notes",
        "summary",
        "報告",
        "會議紀錄",
        "照片",
        "合約",
        "src",
        "lib",
        "index",
        "test",
        "draft",
        "final",
    ];
    let exts = ["pdf", "docx", "jpg", "png", "txt", "rs", "ts", "json", "xlsx", "md"];
    let mut b = IndexBuilder::new("C:\\", '\\');
    b.reserve(n as usize, n as usize * 20);
    let mut dirs = vec![NONE];
    let mut seed: u64 = 42;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for i in 0..n {
        let r = rnd();
        let parent = dirs[(r % dirs.len() as u64) as usize];
        let w1 = words[(r >> 8) as usize % words.len()];
        let w2 = words[(r >> 16) as usize % words.len()];
        let is_dir = i % 12 == 0;
        let name = if is_dir {
            format!("{w1}_{w2}_{i}")
        } else {
            format!("{w1} {w2} {i}.{}", exts[(r >> 24) as usize % exts.len()])
        };
        let entry = NewEntry {
            name: &name,
            is_dir,
            meta_known: !mft,
            size: (!mft && !is_dir).then_some(r % 50_000_000),
            modified: (!mft).then_some(JAN_2026 - (r % 1000) as i64 * 86_400_000),
            ..Default::default()
        };
        let id = if mft { b.push_frn(parent, &entry, (1u64 << 48) | (i as u64 + 16)) } else { b.push(parent, &entry) };
        if is_dir {
            dirs.push(id);
        }
    }
    b.finish(if mft { BuildMethod::Mft } else { BuildMethod::Walk })
}

pub(crate) fn synthetic(n: u32) -> RootIndex {
    synthetic_with(n, false)
}
