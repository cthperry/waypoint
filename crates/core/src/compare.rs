//! 比對兩個資料夾：依名稱配對（Windows 不分大小寫），把每個項目分成
//! 只在左側、只在右側、相同、不同。
//!
//! - 預設依大小與修改時間判斷，時間容許 2 秒誤差（FAT 檔案系統只記到 2 秒）。
//! - 勾選「比對內容」時，大小相同的檔案再用 SHA-256 確認，此時不看修改時間。
//! - 勾選「含子資料夾」時，兩側都有的資料夾會往下比對，資料夾本身只要底下有任何差異就算「不同」，
//!   並統計每個子資料夾的數量。連結資料夾不跟進去。

use crate::{hash, listing, paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::sync::atomic::{AtomicBool, Ordering};

/// FAT 檔案系統的時間只精確到 2 秒。
pub const TIME_TOLERANCE_MS: i64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    LeftOnly,
    RightOnly,
    Same,
    Different,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub left_only: usize,
    pub right_only: usize,
    pub same: usize,
    pub different: usize,
}

impl Counts {
    fn add(&mut self, status: Status) {
        match status {
            Status::LeftOnly => self.left_only += 1,
            Status::RightOnly => self.right_only += 1,
            Status::Same => self.same += 1,
            Status::Different => self.different += 1,
        }
    }

    fn merge(&mut self, other: &Counts) {
        self.left_only += other.left_only;
        self.right_only += other.right_only;
        self.same += other.same;
        self.different += other.different;
    }

    /// 不是「相同」的項目數。
    pub fn differences(&self) -> usize {
        self.left_only + self.right_only + self.different
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// 往下比對兩側都有的子資料夾。
    #[serde(default)]
    pub recursive: bool,
    /// 大小相同的檔案再比對 SHA-256。
    #[serde(default)]
    pub content: bool,
    #[serde(default)]
    pub show_hidden: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    pub status: Status,
    pub left: Option<String>,
    pub right: Option<String>,
    /// 往下比對過的資料夾：底下所有項目（含更深層）的統計。
    pub counts: Option<Counts>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSummary {
    /// 相對於比對起點的路徑。
    pub relative: String,
    pub counts: Counts,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub left: String,
    pub right: String,
    pub options: Options,
    /// 起點資料夾這一層的項目。
    pub items: Vec<Item>,
    /// 起點這一層的統計。
    pub counts: Counts,
    /// 含所有子資料夾的統計（未往下比對時與 counts 相同）。
    pub total: Counts,
    /// 往下比對過的每個子資料夾（依路徑排序）。
    pub folders: Vec<FolderSummary>,
    /// 讀不到的子資料夾或無法計算雜湊的檔案。
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Scan,
    Hash,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    /// 掃描階段：已讀的資料夾數；雜湊階段：已讀的位元組。
    pub done: u64,
    /// 雜湊階段要讀的總位元組；掃描階段為 0。
    pub total: u64,
    pub current: Option<String>,
}

/// 配對用的名稱：Windows 不分大小寫。
pub fn match_key(name: &str, case_insensitive: bool) -> String {
    if case_insensitive {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// 只看大小與修改時間時，兩個檔案算不算相同。
pub fn same_by_metadata(a_size: Option<u64>, a_modified: Option<i64>, b_size: Option<u64>, b_modified: Option<i64>) -> bool {
    if a_size != b_size {
        return false;
    }
    match (a_modified, b_modified) {
        (Some(a), Some(b)) => (a - b).abs() <= TIME_TOLERANCE_MS,
        _ => true,
    }
}

struct Node {
    name: String,
    is_dir: bool,
    /// None：還要比對雜湊（檔案）或由子項目決定（資料夾）。
    status: Option<Status>,
    left: Option<PathBuf>,
    right: Option<PathBuf>,
    size: u64,
    children: Option<Vec<Node>>,
    relative: String,
}

struct Ctx<'a, P: FnMut(Progress)> {
    options: &'a Options,
    case_insensitive: bool,
    progress: P,
    cancel: &'a AtomicBool,
    scanned: u64,
    errors: Vec<String>,
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "已取消")
}

pub fn compare(left: &Path, right: &Path, options: &Options, progress: impl FnMut(Progress), cancel: &AtomicBool) -> io::Result<Report> {
    compare_with_case(left, right, options, cfg!(windows), progress, cancel)
}

/// 同 [`compare`]，但可指定是否不分大小寫（方便在各平台測試）。
pub fn compare_with_case(
    left: &Path,
    right: &Path,
    options: &Options,
    case_insensitive: bool,
    progress: impl FnMut(Progress),
    cancel: &AtomicBool,
) -> io::Result<Report> {
    let left = paths::normalize(left);
    let right = paths::normalize(right);
    let mut ctx = Ctx { options, case_insensitive, progress, cancel, scanned: 0, errors: Vec::new() };

    let mut nodes = scan(&mut ctx, &left, &right, "")?;

    if options.content {
        let total: u64 = pending_bytes(&nodes);
        let mut done = 0u64;
        hash_pending(&mut ctx, &mut nodes, &mut done, total)?;
    }

    let mut folders = Vec::new();
    let mut counts = Counts::default();
    let mut total = Counts::default();
    let items = nodes
        .into_iter()
        .map(|node| {
            let (item, below) = finish(node, &mut folders);
            counts.add(item.status);
            total.add(item.status);
            total.merge(&below);
            item
        })
        .collect();
    folders.sort_by(|a: &FolderSummary, b| a.relative.cmp(&b.relative));

    Ok(Report {
        left: paths::to_string(&left),
        right: paths::to_string(&right),
        options: *options,
        items,
        counts,
        total,
        folders,
        errors: ctx.errors,
    })
}

fn join_relative(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}{MAIN_SEPARATOR}{name}")
    }
}

fn scan<P: FnMut(Progress)>(ctx: &mut Ctx<P>, left: &Path, right: &Path, relative: &str) -> io::Result<Vec<Node>> {
    if ctx.cancel.load(Ordering::Relaxed) {
        return Err(interrupted());
    }
    ctx.scanned += 1;
    (ctx.progress)(Progress {
        phase: Phase::Scan,
        done: ctx.scanned,
        total: 0,
        current: (!relative.is_empty()).then(|| relative.to_string()),
    });

    let show_hidden = ctx.options.show_hidden;
    let left_entries = listing::list(left, show_hidden)?.entries;
    let right_entries = listing::list(right, show_hidden)?.entries;

    let mut right_by_key: HashMap<String, usize> = HashMap::new();
    for (i, e) in right_entries.iter().enumerate() {
        right_by_key.entry(match_key(&e.name, ctx.case_insensitive)).or_insert(i);
    }
    let mut right_used = vec![false; right_entries.len()];
    let mut nodes = Vec::with_capacity(left_entries.len().max(right_entries.len()));

    for l in &left_entries {
        let matched = right_by_key
            .get(&match_key(&l.name, ctx.case_insensitive))
            .copied()
            .filter(|&i| !right_used[i]);
        let node_relative = join_relative(relative, &l.name);
        let Some(i) = matched else {
            nodes.push(Node {
                name: l.name.clone(),
                is_dir: l.is_dir,
                status: Some(Status::LeftOnly),
                left: Some(PathBuf::from(&l.path)),
                right: None,
                size: 0,
                children: None,
                relative: node_relative,
            });
            continue;
        };
        right_used[i] = true;
        let r = &right_entries[i];
        let (lp, rp) = (PathBuf::from(&l.path), PathBuf::from(&r.path));

        let mut node = Node {
            name: l.name.clone(),
            is_dir: l.is_dir && r.is_dir,
            status: None,
            left: Some(lp.clone()),
            right: Some(rp.clone()),
            size: 0,
            children: None,
            relative: node_relative,
        };
        if l.is_dir != r.is_dir {
            node.is_dir = l.is_dir;
            node.status = Some(Status::Different);
        } else if l.is_dir {
            if ctx.options.recursive && !l.is_link && !r.is_link {
                match scan(ctx, &lp, &rp, &node.relative) {
                    Ok(children) => node.children = Some(children),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                    Err(e) => {
                        ctx.errors.push(format!("{}：{e}", node.relative));
                        node.status = Some(Status::Different);
                    }
                }
            } else {
                // 沒有往下比對：兩側都有就算相同。
                node.status = Some(Status::Same);
            }
        } else if ctx.options.content {
            if l.size == r.size {
                node.size = l.size.unwrap_or(0);
            } else {
                node.status = Some(Status::Different);
            }
        } else {
            let same = same_by_metadata(l.size, l.modified, r.size, r.modified);
            node.status = Some(if same { Status::Same } else { Status::Different });
        }
        nodes.push(node);
    }

    for (i, r) in right_entries.iter().enumerate() {
        if !right_used[i] {
            nodes.push(Node {
                name: r.name.clone(),
                is_dir: r.is_dir,
                status: Some(Status::RightOnly),
                left: None,
                right: Some(PathBuf::from(&r.path)),
                size: 0,
                children: None,
                relative: join_relative(relative, &r.name),
            });
        }
    }
    Ok(nodes)
}

fn needs_hash(node: &Node) -> bool {
    node.status.is_none() && node.children.is_none()
}

/// 每個待比對的檔案兩側都要讀一次。
fn pending_bytes(nodes: &[Node]) -> u64 {
    nodes
        .iter()
        .map(|n| match &n.children {
            Some(children) => pending_bytes(children),
            None if needs_hash(n) => n.size * 2,
            None => 0,
        })
        .sum()
}

fn hash_pending<P: FnMut(Progress)>(ctx: &mut Ctx<P>, nodes: &mut [Node], done: &mut u64, total: u64) -> io::Result<()> {
    for node in nodes {
        if let Some(children) = node.children.as_mut() {
            hash_pending(ctx, children, done, total)?;
            continue;
        }
        if !needs_hash(node) {
            continue;
        }
        let (Some(l), Some(r)) = (node.left.clone(), node.right.clone()) else { continue };
        let current = Some(node.relative.clone());
        let hash_one = |path: &Path, ctx: &mut Ctx<P>, done: &mut u64| {
            let progress = &mut ctx.progress;
            hash::sha256_file(path, ctx.cancel, |n| {
                *done += n;
                progress(Progress { phase: Phase::Hash, done: *done, total, current: current.clone() });
            })
        };
        let result = hash_one(&l, ctx, done).and_then(|a| hash_one(&r, ctx, done).map(|b| a == b));
        node.status = Some(match result {
            Ok(true) => Status::Same,
            Ok(false) => Status::Different,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Err(e) => {
                ctx.errors.push(format!("{}：{e}", node.relative));
                Status::Different
            }
        });
    }
    Ok(())
}

/// 由下往上決定資料夾狀態，回傳項目與它底下所有項目的統計。
fn finish(node: Node, folders: &mut Vec<FolderSummary>) -> (Item, Counts) {
    let mut below = Counts::default();
    let mut status = node.status;
    let mut counts = None;
    if let Some(children) = node.children {
        for child in children {
            let (item, child_below) = finish(child, folders);
            below.add(item.status);
            below.merge(&child_below);
        }
        if status.is_none() {
            status = Some(if below.differences() == 0 { Status::Same } else { Status::Different });
        }
        counts = Some(below);
        folders.push(FolderSummary { relative: node.relative, counts: below });
    }
    let item = Item {
        name: node.name,
        is_dir: node.is_dir,
        status: status.unwrap_or(Status::Different),
        left: node.left.map(|p| paths::to_string(&p)),
        right: node.right.map(|p| paths::to_string(&p)),
        counts,
    };
    (item, below)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, SystemTime};

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let l = tmp.path().join("L");
        let r = tmp.path().join("R");
        fs::create_dir(&l).unwrap();
        fs::create_dir(&r).unwrap();
        (tmp, l, r)
    }

    fn set_time(path: &Path, t: SystemTime) {
        fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
    }

    fn write_at(path: &Path, content: &str, t: SystemTime) {
        fs::write(path, content).unwrap();
        set_time(path, t);
    }

    fn run(l: &Path, r: &Path, options: Options) -> Report {
        compare_with_case(l, r, &options, false, |_| {}, &AtomicBool::new(false)).unwrap()
    }

    fn status_of(report: &Report, name: &str) -> Status {
        report.items.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("找不到 {name}")).status
    }

    fn base_time() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
    }

    #[test]
    fn classifies_by_size_and_time() {
        let (_t, l, r) = setup();
        let t0 = base_time();
        write_at(&l.join("same.txt"), "abc", t0);
        write_at(&r.join("same.txt"), "abc", t0);
        write_at(&l.join("size.txt"), "abc", t0);
        write_at(&r.join("size.txt"), "abcd", t0);
        write_at(&l.join("time.txt"), "abc", t0);
        write_at(&r.join("time.txt"), "abc", t0 + Duration::from_secs(60));
        write_at(&l.join("left.txt"), "", t0);
        write_at(&r.join("right.txt"), "", t0);

        let report = run(&l, &r, Options::default());

        assert_eq!(status_of(&report, "same.txt"), Status::Same);
        assert_eq!(status_of(&report, "size.txt"), Status::Different);
        assert_eq!(status_of(&report, "time.txt"), Status::Different);
        assert_eq!(status_of(&report, "left.txt"), Status::LeftOnly);
        assert_eq!(status_of(&report, "right.txt"), Status::RightOnly);
        assert_eq!(report.counts, Counts { left_only: 1, right_only: 1, same: 1, different: 2 });
        assert_eq!(report.total, report.counts);
        let left_item = report.items.iter().find(|i| i.name == "left.txt").unwrap();
        assert!(left_item.left.is_some() && left_item.right.is_none());
    }

    #[test]
    fn two_seconds_of_clock_difference_is_tolerated() {
        assert!(same_by_metadata(Some(1), Some(10_000), Some(1), Some(12_000)));
        assert!(same_by_metadata(Some(1), Some(10_000), Some(1), Some(8_000)));
        assert!(!same_by_metadata(Some(1), Some(10_000), Some(1), Some(12_001)));
        assert!(!same_by_metadata(Some(1), Some(10_000), Some(2), Some(10_000)));
        assert!(same_by_metadata(Some(1), None, Some(1), Some(5)));

        let (_t, l, r) = setup();
        write_at(&l.join("fat.txt"), "x", base_time());
        write_at(&r.join("fat.txt"), "x", base_time() + Duration::from_millis(1500));
        assert_eq!(status_of(&run(&l, &r, Options::default()), "fat.txt"), Status::Same);
    }

    #[test]
    fn names_match_case_insensitively_when_asked() {
        let (_t, l, r) = setup();
        write_at(&l.join("Report.PDF"), "x", base_time());
        write_at(&r.join("report.pdf"), "x", base_time());

        let insensitive = compare_with_case(&l, &r, &Options::default(), true, |_| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(insensitive.items.len(), 1);
        assert_eq!(insensitive.items[0].status, Status::Same);
        assert!(insensitive.items[0].right.as_deref().unwrap().ends_with("report.pdf"));

        let sensitive = run(&l, &r, Options::default());
        assert_eq!(sensitive.counts, Counts { left_only: 1, right_only: 1, same: 0, different: 0 });
        assert_eq!(match_key("ÄBC", true), "äbc");
    }

    #[test]
    fn content_check_uses_hash_instead_of_time() {
        let (_t, l, r) = setup();
        let t0 = base_time();
        write_at(&l.join("touched.txt"), "same", t0);
        write_at(&r.join("touched.txt"), "same", t0 + Duration::from_secs(3600));
        write_at(&l.join("edited.txt"), "aaaa", t0);
        write_at(&r.join("edited.txt"), "bbbb", t0);

        let quick = run(&l, &r, Options::default());
        assert_eq!(status_of(&quick, "touched.txt"), Status::Different);
        assert_eq!(status_of(&quick, "edited.txt"), Status::Same);

        let mut hashed_bytes = 0;
        let deep = compare_with_case(
            &l,
            &r,
            &Options { content: true, ..Options::default() },
            false,
            |p| {
                if p.phase == Phase::Hash {
                    assert_eq!(p.total, 16);
                    hashed_bytes = p.done;
                }
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(status_of(&deep, "touched.txt"), Status::Same);
        assert_eq!(status_of(&deep, "edited.txt"), Status::Different);
        assert_eq!(hashed_bytes, 16);
    }

    #[test]
    fn a_file_and_a_folder_with_the_same_name_differ() {
        let (_t, l, r) = setup();
        fs::write(l.join("thing"), "").unwrap();
        fs::create_dir(r.join("thing")).unwrap();
        assert_eq!(status_of(&run(&l, &r, Options::default()), "thing"), Status::Different);
    }

    #[test]
    fn folders_are_only_compared_by_name_unless_recursive() {
        let (_t, l, r) = setup();
        let t0 = base_time();
        for d in [&l, &r] {
            fs::create_dir_all(d.join("docs").join("deep")).unwrap();
            fs::create_dir_all(d.join("same")).unwrap();
            write_at(&d.join("same").join("a.txt"), "a", t0);
            write_at(&d.join("docs").join("a.txt"), "a", t0);
        }
        write_at(&l.join("docs").join("deep").join("only-left.txt"), "x", t0);
        write_at(&l.join("docs").join("changed.txt"), "1", t0);
        write_at(&r.join("docs").join("changed.txt"), "22", t0);

        let flat = run(&l, &r, Options::default());
        assert_eq!(status_of(&flat, "docs"), Status::Same);
        assert!(flat.items.iter().all(|i| i.counts.is_none()));
        assert!(flat.folders.is_empty());

        let deep = run(&l, &r, Options { recursive: true, ..Options::default() });
        assert_eq!(status_of(&deep, "docs"), Status::Different);
        assert_eq!(status_of(&deep, "same"), Status::Same);
        let docs = deep.items.iter().find(|i| i.name == "docs").unwrap();
        // docs 底下：a.txt 相同、changed.txt 不同、deep 不同、deep/only-left.txt 只在左側
        assert_eq!(docs.counts, Some(Counts { left_only: 1, right_only: 0, same: 1, different: 2 }));
        assert_eq!(deep.counts, Counts { left_only: 0, right_only: 0, same: 1, different: 1 });
        assert_eq!(deep.total, Counts { left_only: 1, right_only: 0, same: 3, different: 3 });

        let relatives: Vec<_> = deep.folders.iter().map(|f| f.relative.as_str()).collect();
        let deep_rel = format!("docs{MAIN_SEPARATOR}deep");
        assert_eq!(relatives, ["docs", deep_rel.as_str(), "same"]);
        assert_eq!(deep.folders[1].counts, Counts { left_only: 1, ..Counts::default() });
    }

    #[test]
    fn cancelling_returns_interrupted() {
        let (_t, l, r) = setup();
        let err = compare_with_case(&l, &r, &Options::default(), false, |_| {}, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_missing_side_is_an_error() {
        let (_t, l, r) = setup();
        assert!(compare(&l, &r.join("missing"), &Options::default(), |_| {}, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn options_default_when_fields_are_missing() {
        let o: Options = serde_json::from_str("{}").unwrap();
        assert!(!o.recursive && !o.content && !o.show_hidden);
        let o: Options = serde_json::from_str(r#"{"recursive":true}"#).unwrap();
        assert!(o.recursive);
    }
}
