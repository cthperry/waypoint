//! 常用項目：記下從搜尋結果或程式裡開啟過的檔案（次數與最後開啟時間），
//! 搜尋排序時在同一比對等級（完全相同／開頭相符／包含）裡排在前面。
//!
//! 分數 = 次數 × 依最後開啟時間遞減的權重；最多記 [`CAPACITY`] 筆，滿了丟掉分數最低的。
//! 存成小小的 JSON（先寫暫存檔再改名）。

use super::engine::NO_BOOST;
use super::index::lowercase;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

/// 最多記幾筆。
pub const CAPACITY: usize = 500;

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrecencyEntry {
    pub path: String,
    pub count: u32,
    /// 最後開啟時間（Unix 毫秒）。
    pub last: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Frecency {
    entries: Vec<FrecencyEntry>,
}

/// 依最後開啟到現在的時間給權重：越近越重。
fn recency_weight(age_ms: i64) -> f64 {
    match age_ms / DAY_MS {
        d if d < 4 => 1.0,
        d if d < 14 => 0.7,
        d if d < 31 => 0.5,
        d if d < 90 => 0.3,
        _ => 0.1,
    }
}

impl Frecency {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self).map_err(io::Error::other)?)?;
        std::fs::rename(&tmp, path)
    }

    pub fn entries(&self) -> &[FrecencyEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 記下一次開啟。路徑不分大小寫、斜線方向。
    pub fn record(&mut self, path: &str, now_ms: i64) {
        let key = key(path);
        match self.entries.iter_mut().find(|e| key_eq(&e.path, &key)) {
            Some(e) => {
                e.count = e.count.saturating_add(1);
                e.last = now_ms;
                e.path = path.to_string();
            }
            None => {
                if self.entries.len() >= CAPACITY {
                    // 丟掉分數最低的（同分丟比較舊的）。
                    if let Some(worst) = (0..self.entries.len()).min_by(|&a, &b| {
                        let (ea, eb) = (&self.entries[a], &self.entries[b]);
                        score(ea, now_ms).total_cmp(&score(eb, now_ms)).then(ea.last.cmp(&eb.last))
                    }) {
                        self.entries.swap_remove(worst);
                    }
                }
                self.entries.push(FrecencyEntry { path: path.to_string(), count: 1, last: now_ms });
            }
        }
    }

    /// 給搜尋用的加權：完整路徑與等級（0 最常用，越大越不常用，最大 [`NO_BOOST`] - 1）。
    pub fn boosts(&self, now_ms: i64) -> Vec<(String, u8)> {
        self.entries.iter().map(|e| (e.path.clone(), rank(score(e, now_ms)))).collect()
    }
}

/// 分數：開啟次數 × 時間權重。
pub fn score(e: &FrecencyEntry, now_ms: i64) -> f64 {
    e.count as f64 * recency_weight(now_ms.saturating_sub(e.last).max(0))
}

/// 分數換成等級：分數每加倍進一級。開啟一次（近期）約是 12，幾十次是個位數。
pub fn rank(score: f64) -> u8 {
    let steps = (score * 4.0).max(1.0).log2().floor() as i64;
    ((NO_BOOST as i64 - 1) - steps.clamp(0, NO_BOOST as i64 - 1)) as u8
}

fn key(path: &str) -> String {
    lowercase(path.trim_end_matches(['/', '\\'])).replace('/', "\\")
}

fn key_eq(stored: &str, key_: &str) -> bool {
    key(stored) == key_
}

#[cfg(test)]
mod tests {
    use super::super::engine::{search, SearchOptions};
    use super::super::index::{BuildMethod, IndexBuilder, NewEntry, NONE};
    use super::super::query::{parse, Clock};
    use super::*;
    use std::sync::Arc;

    const NOW: i64 = 1_780_000_000_000;

    #[test]
    fn record_counts_and_ignores_case() {
        let mut f = Frecency::default();
        f.record("C:\\Docs\\a.txt", NOW - 1000);
        f.record("c:/docs/A.TXT", NOW);
        assert_eq!(f.len(), 1);
        assert_eq!(f.entries()[0].count, 2);
        assert_eq!(f.entries()[0].last, NOW);
    }

    #[test]
    fn ranks_follow_count_and_recency() {
        let e = |count, days: i64| FrecencyEntry { path: String::new(), count, last: NOW - days * DAY_MS };
        let r = |count, days| rank(score(&e(count, days), NOW));
        assert!(r(1, 0) < NO_BOOST);
        assert!(r(10, 0) < r(1, 0), "開越多次越前面");
        assert!(r(10, 0) < r(10, 100), "越久沒開越後面");
        assert!(r(100_000, 0) <= r(10_000, 0));
        assert_eq!(r(1_000_000, 0), 0);
        assert!(r(1, 365) < NO_BOOST, "開過就有一點加權");
    }

    #[test]
    fn capacity_drops_lowest_score() {
        let mut f = Frecency::default();
        for i in 0..CAPACITY {
            f.record(&format!("/f{i}"), NOW);
            if i != 7 {
                f.record(&format!("/f{i}"), NOW);
            }
        }
        f.record("/new", NOW);
        assert_eq!(f.len(), CAPACITY);
        assert!(f.entries().iter().all(|e| e.path != "/f7"), "只開過一次的被丟掉");
        assert!(f.entries().iter().any(|e| e.path == "/new"));
    }

    #[test]
    fn save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("search/frecency.json");
        let mut f = Frecency::default();
        f.record("C:\\報告.docx", NOW);
        f.save(&path).unwrap();
        assert_eq!(Frecency::load(&path), f);
        std::fs::write(&path, "not json").unwrap();
        assert!(Frecency::load(&path).is_empty(), "壞掉的檔案當作空的");
    }

    #[test]
    fn frequently_opened_ranks_higher_within_same_class() {
        let file = |name| NewEntry { name, meta_known: true, size: Some(1), ..Default::default() };
        let mut b = IndexBuilder::new("D:\\", '\\');
        b.push(NONE, &file("report.txt"));
        let deep = b.push(NONE, &NewEntry { name: "work", is_dir: true, ..Default::default() });
        let deeper = b.push(deep, &NewEntry { name: "2026", is_dir: true, ..Default::default() });
        b.push(deeper, &file("report-q1.txt"));
        b.push(deeper, &file("report.txt"));
        b.push(NONE, &file("my report.txt"));
        let roots = [Arc::new(b.finish(BuildMethod::Walk))];
        let clock = Clock { now_ms: NOW, utc_offset_minutes: 480 };
        let run = |f: &Frecency| {
            let opts = SearchOptions { boost: f.boosts(NOW), ..Default::default() };
            search(&roots, &parse("report", clock).unwrap(), &opts).hits.into_iter().map(|h| h.path).collect::<Vec<_>>()
        };
        let mut f = Frecency::default();
        assert_eq!(
            run(&f),
            vec!["D:\\report.txt", "D:\\work\\2026\\report.txt", "D:\\work\\2026\\report-q1.txt", "D:\\my report.txt"]
        );
        // 常開的深層檔案在同一等級（名稱完全相同）裡排到最前面。
        f.record("d:/work/2026/report.txt", NOW);
        f.record("D:\\work\\2026\\report.txt", NOW);
        // 「包含」等級的檔案再常開也排在「完全相同」「開頭相符」之後。
        for _ in 0..50 {
            f.record("D:\\my report.txt", NOW);
        }
        assert_eq!(
            run(&f),
            vec!["D:\\work\\2026\\report.txt", "D:\\report.txt", "D:\\work\\2026\\report-q1.txt", "D:\\my report.txt"]
        );
    }
}
