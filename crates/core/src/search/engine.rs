//! 執行查詢：先用最長的字面片段在整條名稱池裡 memmem 找候選，再逐一確認其他條件，
//! 沒有可用的片段時（只有篩選條件）就平行掃過全部項目。
//!
//! 排序：名稱完全相同 → 名稱開頭相符 → 其他；同一級再依路徑深度、名稱長度。

use super::index::{strip_root, RootIndex};
use super::pinyin_key::{self, KeyMatch};
use super::query::{glob, Kind, Query, Term};
use memchr::memmem::Finder;
use rayon::prelude::*;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SearchOptions {
    /// 最多回傳幾筆（總數仍會完整計算）。
    pub limit: usize,
    /// 接受注音首字（ㄅㄍ，或大千鍵盤位置的英數鍵）。
    pub zhuyin: bool,
    /// 只搜尋這個資料夾底下。
    pub scope: Option<String>,
    /// 大小／日期條件需要、但索引裡沒有（MFT 建立的索引）時，一次查詢最多讀幾個項目的檔案系統資訊。
    /// 讀過的會記在索引裡，之後的查詢不必再讀。
    pub stat_budget: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self { limit: 500, zhuyin: false, scope: None, stat_budget: 20_000 }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub name: String,
    pub path: String,
    pub folder: String,
    pub is_dir: bool,
    pub hidden: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// 符合的總數。
    pub total: usize,
    /// 排序後的前 `limit` 筆。
    pub hits: Vec<Hit>,
    /// 指定的資料夾範圍是否在索引裡。
    pub scope_indexed: bool,
    /// 有項目因為超過 `stat_budget` 沒讀到大小／日期而被略過，結果可能不完整。
    pub incomplete: bool,
}

struct Prepared {
    term: Term,
    finder: Finder<'static>,
    /// 用來比對拼音鍵的字串與各自的字元遮罩（空的表示不比對拼音）。
    pinyin: Vec<(String, u64)>,
}

fn prepare(term: &Term, zhuyin: bool) -> Prepared {
    let mut pinyin = Vec::new();
    if !term.wildcard {
        let t = &term.text;
        // 只有英文字母可能對到拼音；數字與其他字元只能對到名稱裡原本的字，名稱比對已經涵蓋。
        if t.chars().any(|c| c.is_ascii_alphabetic()) || (zhuyin && t.chars().any(pinyin_key::is_bopomofo)) {
            pinyin.push(t.clone());
        }
        if zhuyin {
            if let Some(z) = pinyin_key::dachen_to_zhuyin(t) {
                if !pinyin.contains(&z) {
                    pinyin.push(z);
                }
            }
        }
    }
    let pinyin = pinyin.into_iter().map(|p| {
        let mask = pinyin_key::term_mask(&p);
        (p, mask)
    });
    Prepared { term: term.clone(), finder: Finder::new(term.text.as_bytes()).into_owned(), pinyin: pinyin.collect() }
}

/// 名稱比對等級：0 完全相同、1 開頭相符、2 包含。
fn term_class(idx: &RootIndex, id: u32, p: &Prepared, zhuyin: bool) -> Option<u8> {
    let name = idx.lower_name(id);
    let t = p.term.text.as_bytes();
    if p.term.wildcard {
        return glob(&p.term.text, idx.lower_str(id)).then_some(if name == t { 0 } else { 2 });
    }
    if name == t {
        return Some(0);
    }
    if name.starts_with(t) {
        return Some(1);
    }
    if p.finder.find(name).is_some() {
        return Some(2);
    }
    if p.pinyin.is_empty() {
        return None;
    }
    let (key, mask) = idx.pinyin_entry(id)?;
    p.pinyin
        .iter()
        .filter(|(_, m)| m & !mask == 0)
        .filter_map(|(alt, _)| match pinyin_key::matches(key, alt, zhuyin) {
            KeyMatch::Prefix => Some(1),
            KeyMatch::Contains => Some(2),
            KeyMatch::None => None,
        })
        .min()
}

fn extension(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b'.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => b"",
    }
}

struct Plan<'a> {
    idx: &'a RootIndex,
    q: &'a Query,
    terms: Vec<Prepared>,
    zhuyin: bool,
    scope: Option<u32>,
    budget: &'a AtomicIsize,
    incomplete: &'a AtomicBool,
}

impl Plan<'_> {
    /// 符合時回傳排序鍵（越小越前面），鍵的最低 32 位元是項目編號。
    fn check(&self, id: u32) -> Option<u64> {
        let idx = self.idx;
        let is_dir = idx.is_dir(id);
        match self.q.kind {
            Some(Kind::Dir) if !is_dir => return None,
            Some(Kind::File) if is_dir => return None,
            _ => {}
        }
        if !self.q.exts.is_empty() {
            if is_dir {
                return None;
            }
            let ext = extension(idx.lower_name(id));
            if !self.q.exts.iter().any(|e| e.as_bytes() == ext) {
                return None;
            }
        }
        if let Some(scope) = self.scope {
            if id == scope || !idx.is_under(id, scope) {
                return None;
            }
        }
        let mut class = None;
        for p in &self.terms {
            let c = term_class(idx, id, p, self.zhuyin);
            if p.term.negate {
                if c.is_some() {
                    return None;
                }
            } else {
                let c = c?;
                class.get_or_insert(c);
            }
        }
        if let Some(bounds) = self.q.size {
            if is_dir || !self.meta(id)?.0.is_some_and(|s| bounds.contains(s)) {
                return None;
            }
        }
        if let Some(bounds) = self.q.modified {
            if !self.meta(id)?.1.is_some_and(|t| bounds.contains(t)) {
                return None;
            }
        }
        let class = class.unwrap_or(2) as u64;
        let depth = (idx.depth(id) as u64).min(0xFFF);
        let len = (idx.lower_name(id).len() as u64).min(0xFFFF);
        Some(class << 62 | depth << 50 | len << 34 | id as u64)
    }

    /// 大小與修改時間；需要讀檔案系統但額度用完時回傳 None 並標記結果不完整。
    fn meta(&self, id: u32) -> Option<(Option<u64>, Option<i64>)> {
        if let Some(meta) = self.idx.known_meta(id) {
            return Some(meta);
        }
        if self.budget.fetch_sub(1, Ordering::Relaxed) > 0 {
            Some(self.idx.meta(id))
        } else {
            self.incomplete.store(true, Ordering::Relaxed);
            None
        }
    }

    fn run(&self) -> Vec<u64> {
        let driver = self
            .terms
            .iter()
            .filter(|p| !p.term.negate)
            .max_by_key(|p| p.term.required_literal().len())
            .filter(|p| !p.term.required_literal().is_empty());
        let Some(driver) = driver else {
            return (0..self.idx.len() as u32).into_par_iter().filter_map(|id| self.check(id)).collect();
        };
        let literal = driver.term.required_literal();
        let mut ids = scan_names(self.idx, literal.as_bytes());
        if !driver.pinyin.is_empty() {
            let more = scan_pinyin(self.idx, &driver.pinyin, self.zhuyin);
            ids = merge_sorted(&ids, &more);
        }
        ids.into_par_iter().filter_map(|id| self.check(id)).collect()
    }
}

/// 在名稱池裡找含 `needle` 的項目（平行），回傳排序好的編號。
fn scan_names(idx: &RootIndex, needle: &[u8]) -> Vec<u32> {
    let arena = &idx.lower;
    if idx.is_empty() || needle.is_empty() {
        return Vec::new();
    }
    let finder = Finder::new(needle);
    let pieces = (rayon::current_num_threads() * 4).max(1);
    let step = arena.len() / pieces + 1;
    // 切點對齊到名稱開頭，名稱不會被切成兩半。
    let mut cuts = vec![1usize];
    for k in 1..pieces {
        let at = k * step;
        if at >= arena.len() {
            break;
        }
        let next = memchr::memchr(0, &arena[at..]).map_or(arena.len(), |i| at + i + 1);
        if next > *cuts.last().unwrap() && next < arena.len() {
            cuts.push(next);
        }
    }
    cuts.push(arena.len());
    let parts: Vec<Vec<u32>> = cuts
        .par_windows(2)
        .map(|w| {
            let (mut pos, end) = (w[0], w[1]);
            let mut out = Vec::new();
            let mut id = idx.entry_at(pos);
            while pos < end {
                let Some(hit) = finder.find(&arena[pos..end]) else { break };
                id = advance(&idx.lower_off, id, pos + hit);
                out.push(id);
                pos = idx.lower_off[id as usize + 1] as usize;
            }
            out
        })
        .collect();
    parts.concat()
}

/// 從 `from` 往後找包含位置 `pos` 的項目（指數搜尋；命中很密時幾乎是循序前進）。
fn advance(off: &[u32], from: u32, pos: usize) -> u32 {
    let n = off.len() - 1;
    let (mut lo, mut step) = (from as usize, 1);
    let mut hi = lo + 1;
    while hi < n && off[hi] as usize <= pos {
        lo = hi;
        hi += step;
        step *= 2;
    }
    let hi = hi.min(n);
    (lo + off[lo..hi].partition_point(|&o| o as usize <= pos) - 1) as u32
}

/// 拼音鍵符合任一寫法的項目，回傳排序好的編號。
fn scan_pinyin(idx: &RootIndex, alts: &[(String, u64)], zhuyin: bool) -> Vec<u32> {
    (0..idx.cjk_ids.len())
        .into_par_iter()
        .filter(|&k| {
            let mask = idx.cjk_mask[k];
            alts.iter().any(|(a, m)| m & !mask == 0 && pinyin_key::matches(idx.cjk_key_at(k), a, zhuyin) != KeyMatch::None)
        })
        .map(|k| idx.cjk_ids[k])
        .collect()
}

fn merge_sorted(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => {
                out.push(a[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(b[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

/// 保留最小的 `limit` 個並排序。
fn top(mut keys: Vec<u64>, limit: usize) -> Vec<u64> {
    if keys.len() > limit && limit > 0 {
        keys.select_nth_unstable(limit - 1);
        keys.truncate(limit);
    } else if limit == 0 {
        keys.clear();
    }
    keys.sort_unstable();
    keys
}

/// 範圍設定對這個索引的意義：不相干、整個索引、或某個資料夾底下。
enum Scope {
    Skip,
    All,
    Folder(u32),
}

fn resolve_scope(idx: &RootIndex, scope: Option<&str>) -> Scope {
    let Some(scope) = scope else { return Scope::All };
    match idx.locate(scope) {
        Some(None) => Scope::All,
        Some(Some(id)) => Scope::Folder(id),
        None if strip_root(scope, idx.root()).is_some() => Scope::All,
        None => Scope::Skip,
    }
}

/// 在多個索引裡搜尋。
pub fn search(roots: &[Arc<RootIndex>], query: &Query, opts: &SearchOptions) -> SearchResult {
    let mut result = SearchResult { scope_indexed: opts.scope.is_none(), ..Default::default() };
    let mut ranked: Vec<(u64, usize)> = Vec::new();
    let budget = AtomicIsize::new(opts.stat_budget.min(isize::MAX as usize) as isize);
    let incomplete = AtomicBool::new(false);
    for (r, idx) in roots.iter().enumerate() {
        let scope = match resolve_scope(idx, opts.scope.as_deref()) {
            Scope::Skip => continue,
            Scope::All => None,
            Scope::Folder(id) => Some(id),
        };
        result.scope_indexed = true;
        if query.is_empty() {
            continue;
        }
        let plan = Plan {
            idx,
            q: query,
            terms: query.terms.iter().map(|t| prepare(t, opts.zhuyin)).collect(),
            zhuyin: opts.zhuyin,
            scope,
            budget: &budget,
            incomplete: &incomplete,
        };
        let keys = plan.run();
        result.total += keys.len();
        ranked.extend(top(keys, opts.limit).into_iter().map(|k| (k, r)));
    }
    result.incomplete = incomplete.load(Ordering::Relaxed);
    ranked.sort_unstable();
    ranked.truncate(opts.limit);
    result.hits = ranked
        .into_iter()
        .map(|(key, r)| {
            let idx = &roots[r];
            let id = key as u32;
            let (size, modified) = idx.meta(id);
            Hit {
                name: idx.name(id).to_string(),
                path: idx.path(id),
                folder: idx.folder(id),
                is_dir: idx.is_dir(id),
                hidden: idx.is_hidden(id),
                size,
                modified,
            }
        })
        .collect();
    result
}

#[cfg(test)]
mod tests {
    use super::super::index::{BuildMethod, IndexBuilder, NewEntry, NONE};
    use super::super::query::{parse, Clock};
    use super::*;

    const CLOCK: Clock = Clock { now_ms: 1_780_000_000_000, utc_offset_minutes: 480 };
    const JAN_2026: i64 = 1_767_225_600_000; // 2026-01-01 00:00 UTC

    fn file<'a>(name: &'a str, size: u64, modified: i64) -> NewEntry<'a> {
        NewEntry { name, meta_known: true, size: Some(size), modified: Some(modified), ..Default::default() }
    }

    fn dir(name: &str) -> NewEntry<'_> {
        NewEntry { name, is_dir: true, meta_known: true, modified: Some(JAN_2026), ..Default::default() }
    }

    fn sample() -> Arc<RootIndex> {
        let mut b = IndexBuilder::new("D:\\", '\\');
        let docs = b.push(NONE, &dir("Documents"));
        let work = b.push(docs, &dir("工作"));
        b.push(work, &file("期末報告.docx", 30_000, JAN_2026 + 86_400_000 * 10));
        b.push(work, &file("報告.pdf", 12 << 20, JAN_2026 - 86_400_000));
        b.push(work, &file("report-final.PDF", 3 << 20, JAN_2026 + 1));
        b.push(docs, &file("report", 10, JAN_2026));
        b.push(docs, &file("Reporting notes.txt", 100, JAN_2026));
        let photos = b.push(NONE, &dir("Photos"));
        b.push(photos, &file("IMG_0001.JPG", 2 << 20, JAN_2026));
        b.push(photos, &file("IMG_0002.jpg", 2 << 20, JAN_2026));
        b.push(photos, &file("bigdata.bin", 5 << 30, JAN_2026));
        let nested = b.push(photos, &dir("report"));
        b.push(nested, &file("readme.md", 1, JAN_2026));
        Arc::new(b.finish(BuildMethod::Walk))
    }

    fn run(roots: &[Arc<RootIndex>], q: &str, opts: &SearchOptions) -> SearchResult {
        search(roots, &parse(q, CLOCK).unwrap(), opts)
    }

    fn names(q: &str) -> Vec<String> {
        run(&[sample()], q, &SearchOptions::default()).hits.into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn pinyin_initials_find_chinese_names() {
        assert_eq!(names("bg"), vec!["報告.pdf", "期末報告.docx"]);
        assert_eq!(names("baogao"), vec!["報告.pdf", "期末報告.docx"]);
        assert_eq!(names("gz"), vec!["工作"]);
        assert_eq!(names("報告"), vec!["報告.pdf", "期末報告.docx"]);
    }

    #[test]
    fn exact_then_prefix_then_shallow() {
        // report（完全相同）在前，同級時路徑淺的在前。
        assert_eq!(names("report"), vec!["report", "report", "Reporting notes.txt", "report-final.PDF"]);
        let hits = run(&[sample()], "report", &SearchOptions::default()).hits;
        assert_eq!(hits[0].path, "D:\\Documents\\report");
        assert_eq!(hits[0].folder, "D:\\Documents");
        assert_eq!(hits[0].size, Some(10));
        assert!(hits[1].is_dir);
        assert_eq!(hits[1].path, "D:\\Photos\\report");
    }

    #[test]
    fn and_terms_negation_and_wildcards() {
        assert_eq!(names("rep final"), vec!["report-final.PDF"]);
        assert_eq!(names("report !final !notes type:file"), vec!["report"]);
        assert_eq!(names("img_????.jpg"), vec!["IMG_0001.JPG", "IMG_0002.jpg"]);
        assert_eq!(names("*.pdf"), vec!["報告.pdf", "report-final.PDF"]);
        assert!(names("*.pd").is_empty());
    }

    #[test]
    fn filters_by_ext_type_size_and_date() {
        assert_eq!(names("ext:pdf"), vec!["報告.pdf", "report-final.PDF"]);
        assert_eq!(names("ext:jpg;docx"), vec!["IMG_0001.JPG", "IMG_0002.jpg", "期末報告.docx"]);
        assert_eq!(names("type:dir"), vec!["Photos", "Documents", "工作", "report"]);
        assert_eq!(names("size:>10mb"), vec!["bigdata.bin", "報告.pdf"]);
        assert_eq!(names("size:>1gb"), vec!["bigdata.bin"]);
        assert_eq!(names("dm:2026-01-05"), vec!["期末報告.docx"]);
        assert_eq!(names("bg dm:<2026-01-01"), vec!["報告.pdf"]);
    }

    #[test]
    fn total_counts_everything_but_hits_are_capped() {
        let opts = SearchOptions { limit: 2, ..Default::default() };
        let r = run(&[sample()], "e", &opts);
        assert_eq!(r.hits.len(), 2);
        assert!(r.total > 2);
        assert_eq!(run(&[sample()], "", &opts).total, 0);
    }

    #[test]
    fn scope_limits_to_folder() {
        let roots = [sample()];
        let opts = SearchOptions { scope: Some("D:\\Photos".into()), ..Default::default() };
        let r = run(&roots, "re", &opts);
        assert!(r.scope_indexed);
        let paths: Vec<_> = r.hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, vec!["D:\\Photos\\report", "D:\\Photos\\report\\readme.md"]);

        let opts = SearchOptions { scope: Some("E:\\".into()), ..Default::default() };
        let r = run(&roots, "re", &opts);
        assert!(!r.scope_indexed);
        assert_eq!(r.total, 0);
    }

    #[test]
    fn multiple_roots_are_merged() {
        let mut b = IndexBuilder::new("E:\\", '\\');
        b.push(NONE, &file("report", 1, JAN_2026));
        let roots = [sample(), Arc::new(b.finish(BuildMethod::Walk))];
        let r = run(&roots, "report", &SearchOptions::default());
        assert_eq!(r.total, 5);
        assert_eq!(r.hits[0].path, "E:\\report");
        assert_eq!(r.hits[1].path, "D:\\Documents\\report");
        assert_eq!(r.hits[2].path, "D:\\Photos\\report");
    }

    #[test]
    fn zhuyin_option() {
        let roots = [sample()];
        let on = SearchOptions { zhuyin: true, ..Default::default() };
        assert!(run(&roots, "ㄅㄍ", &SearchOptions::default()).hits.is_empty());
        assert_eq!(run(&roots, "ㄅㄍ", &on).total, 2);
        // 大千鍵盤：1 = ㄅ、e = ㄍ
        assert_eq!(run(&roots, "1e", &on).total, 2);
    }

    #[test]
    fn unknown_metadata_is_read_within_budget() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            std::fs::write(dir.path().join(format!("f{i}.bin")), vec![0u8; 100 * (i + 1)]).unwrap();
        }
        let mut b = IndexBuilder::new(&dir.path().to_string_lossy(), std::path::MAIN_SEPARATOR);
        for i in 0..5 {
            b.push(NONE, &NewEntry { name: &format!("f{i}.bin"), ..Default::default() });
        }
        let roots = [Arc::new(b.finish(BuildMethod::Mft))];
        let q = parse("size:>250", CLOCK).unwrap();
        let tight = SearchOptions { stat_budget: 2, ..Default::default() };
        let r = search(&roots, &q, &tight);
        assert!(r.incomplete);
        assert!(r.total <= 2);
        // 讀過的會記住，額度足夠時結果完整。
        let r = search(&roots, &q, &SearchOptions::default());
        assert!(!r.incomplete);
        assert_eq!(r.total, 3);
        assert_eq!(r.hits.iter().filter(|h| h.size.is_some()).count(), 3);
    }

    #[test]
    fn scan_never_crosses_names() {
        let mut b = IndexBuilder::new("/", '/');
        for i in 0..5000 {
            b.push(NONE, &file(&format!("ab{i}"), 1, 0));
        }
        let idx = b.finish(BuildMethod::Walk);
        assert_eq!(scan_names(&idx, b"ab").len(), 5000);
        assert_eq!(scan_names(&idx, b"9ab").len(), 0);
        assert_eq!(scan_names(&idx, b"ab4999"), vec![4999]);
    }

    /// 合成 200 萬筆的索引並量測查詢時間：
    /// `cargo test --release -p perry-core bench_two_million -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_two_million() {
        use std::time::Instant;
        let words = [
            "report", "photo", "invoice", "readme", "config", "data", "backup", "project", "notes", "summary", "報告",
            "會議紀錄", "照片", "合約", "src", "lib", "index", "test", "draft", "final",
        ];
        let exts = ["pdf", "docx", "jpg", "png", "txt", "rs", "ts", "json", "xlsx", "md"];
        let t = Instant::now();
        let mut b = IndexBuilder::new("C:\\", '\\');
        b.reserve(2_000_000, 40_000_000);
        let mut dirs = vec![NONE];
        let mut seed: u64 = 42;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..2_000_000u32 {
            let r = rnd();
            let parent = dirs[(r % dirs.len() as u64) as usize];
            let w1 = words[(r >> 8) as usize % words.len()];
            let w2 = words[(r >> 16) as usize % words.len()];
            if i % 12 == 0 {
                let name = format!("{w1}_{w2}_{i}");
                dirs.push(b.push(parent, &dir(&name)));
            } else {
                let ext = exts[(r >> 24) as usize % exts.len()];
                let name = format!("{w1} {w2} {i}.{ext}");
                b.push(parent, &file(&name, r % 50_000_000, JAN_2026 - (r % 1000) as i64 * 86_400_000));
            }
        }
        let idx = Arc::new(b.finish(BuildMethod::Walk));
        println!(
            "建立 {} 筆：{:?}，約 {} MB，含中文 {} 筆",
            idx.len(),
            t.elapsed(),
            idx.memory_bytes() / 1_048_576,
            idx.cjk_ids.len()
        );
        for needle in ["report", "report", "zzzz", "e", "e"] {
            let t = Instant::now();
            let n = scan_names(&idx, needle.as_bytes()).len();
            println!("名稱池掃描 {needle}: {n} 筆 {:?}", t.elapsed());
        }
        let roots = [idx];
        for q in [
            "report",
            "repo",
            "e",
            "123456",
            "bg",
            "hyjl",
            "invoice final",
            "*.pdf",
            "ext:pdf summary",
            "size:>40mb",
            "dm:2025-12-01 photo",
            "!report type:dir",
            "zzzz",
        ] {
            let parsed = parse(q, CLOCK).unwrap();
            let opts = SearchOptions::default();
            let _ = search(&roots, &parsed, &opts);
            let t = Instant::now();
            let n = 5;
            let mut total = 0;
            for _ in 0..n {
                total = search(&roots, &parsed, &opts).total;
            }
            println!("{q:>22}: {:>8} 筆, {:>7.2} ms", total, t.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
    }
}
