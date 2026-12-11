//! 逐一列舉建立的索引（沒有系統管理員權限、或不是 NTFS）用資料夾監看保持最新。
//!
//! 監看只告訴我們「哪些路徑可能變了」，套用時一律回頭看檔案系統現在的樣子（[`reconcile`]）：
//! 存在就新增或更新，不存在就刪除。這樣事件順序錯亂、重複或在重新掃描期間發生都不會出錯。
//! 改名同時知道新舊路徑時改成「搬家」，資料夾底下的項目不必重新列舉。

use super::index::{strip_root, NewEntry, RootIndex, NONE};
use super::usn::ApplyStats;
use super::walk::{self, Child};
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// 一個需要處理的變更。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsChange {
    /// 這個路徑可能新增、刪除或內容改變。
    Path(PathBuf),
    /// 改名或搬家（同時知道新舊路徑）。
    Rename(PathBuf, PathBuf),
    /// 事件遺失（緩衝區滿了之類），需要整個重新掃描。
    Rescan,
}

/// 遞迴監看一個資料夾。
pub struct TreeWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<notify::Event>>,
}

impl TreeWatcher {
    pub fn start(root: &Path) -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |ev| {
            let _ = tx.send(ev);
        })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(Self { _watcher: watcher, rx })
    }

    /// 等第一個事件最多 `wait`（阻塞式等待，不輪詢），之後再收集 `gather` 時間內的事件一起處理
    /// （最多 `max` 個）。沒有事件回傳空的清單；監看已停止回傳 None。
    pub fn next_batch(&self, wait: Duration, gather: Duration, max: usize) -> Option<Vec<FsChange>> {
        let mut events = Vec::new();
        match self.rx.recv_timeout(wait) {
            Ok(ev) => events.push(ev),
            Err(RecvTimeoutError::Timeout) => return Some(Vec::new()),
            Err(RecvTimeoutError::Disconnected) => return None,
        }
        let deadline = Instant::now() + gather;
        while events.len() < max {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(ev) => events.push(ev),
                Err(_) => break,
            }
        }
        Some(normalize(events))
    }
}

/// 把監看事件整理成要處理的變更：配對改名的新舊路徑、去掉重複的路徑、忽略讀取事件。
pub fn normalize(events: Vec<notify::Result<notify::Event>>) -> Vec<FsChange> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pending_from: Option<PathBuf> = None;
    let mut push_path = |out: &mut Vec<FsChange>, p: PathBuf| {
        if seen.insert(p.clone()) {
            out.push(FsChange::Path(p));
        }
    };
    for ev in events {
        let ev = match ev {
            Ok(ev) => ev,
            Err(_) => {
                out.push(FsChange::Rescan);
                continue;
            }
        };
        if ev.need_rescan() {
            out.push(FsChange::Rescan);
            continue;
        }
        match ev.kind {
            EventKind::Access(_) => continue,
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if ev.paths.len() == 2 => {
                pending_from = None;
                let mut paths = ev.paths.into_iter();
                let (from, to) = (paths.next().unwrap(), paths.next().unwrap());
                out.push(FsChange::Rename(from, to));
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) if ev.paths.len() == 1 => {
                if let Some(prev) = pending_from.take() {
                    push_path(&mut out, prev);
                }
                pending_from = ev.paths.into_iter().next();
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) if ev.paths.len() == 1 => {
                let to = ev.paths.into_iter().next().unwrap();
                match pending_from.take() {
                    Some(from) => out.push(FsChange::Rename(from, to)),
                    None => push_path(&mut out, to),
                }
            }
            _ => {
                if let Some(prev) = pending_from.take() {
                    push_path(&mut out, prev);
                }
                for p in ev.paths {
                    push_path(&mut out, p);
                }
            }
        }
    }
    if let Some(prev) = pending_from {
        push_path(&mut out, prev);
    }
    out
}

/// 最近的改名（舊路徑 → 新路徑）。
///
/// Linux 的 inotify 在資料夾改名後，之後底下的事件有時仍回報舊路徑；
/// 所以舊路徑底下的事件也換成新路徑再核對一次（一律以檔案系統為準，多核對不會出錯）。
#[derive(Default)]
pub struct Aliases(std::collections::VecDeque<(PathBuf, PathBuf, Instant)>);

impl Aliases {
    const KEEP: Duration = Duration::from_secs(60);
    const MAX: usize = 32;

    fn remember(&mut self, from: &Path, to: &Path) {
        self.0.retain(|(_, _, at)| at.elapsed() < Self::KEEP);
        if self.0.len() >= Self::MAX {
            self.0.pop_front();
        }
        self.0.push_back((from.to_path_buf(), to.to_path_buf(), Instant::now()));
    }

    /// `path` 在某個改名前的路徑底下時，換成改名後的路徑。
    fn translate(&self, path: &Path) -> Option<PathBuf> {
        self.0.iter().rev().find_map(|(from, to, _)| path.strip_prefix(from).ok().map(|rest| to.join(rest)))
    }
}

/// 套用一批變更並整理索引。`quiet` 底下的路徑（例如程式自己存索引檔的資料夾）略過不處理。
/// 回傳統計與是否需要整個重新掃描。
pub fn apply(idx: &mut RootIndex, changes: &[FsChange], quiet: Option<&Path>, aliases: &mut Aliases) -> (ApplyStats, bool) {
    let mut stats = ApplyStats::default();
    let mut rescan = false;
    let is_quiet = |p: &Path| quiet.is_some_and(|q| strip_root(&q.to_string_lossy(), &p.to_string_lossy()).is_some());
    for c in changes {
        match c {
            FsChange::Rescan => rescan = true,
            FsChange::Path(p) if !is_quiet(p) => {
                reconcile(idx, p, &mut stats);
                if let Some(alias) = aliases.translate(p) {
                    reconcile(idx, &alias, &mut stats);
                }
            }
            FsChange::Rename(from, to) => {
                if is_quiet(from) && is_quiet(to) {
                    continue;
                }
                rename(idx, from, to, &mut stats);
                if to.is_dir() {
                    aliases.remember(from, to);
                }
            }
            FsChange::Path(_) => {}
        }
    }
    idx.settle();
    (stats, rescan)
}

fn locate(idx: &RootIndex, path: &Path) -> Option<Option<u32>> {
    idx.locate(&path.to_string_lossy())
}

/// 父資料夾在索引裡的編號（根目錄是 [`NONE`]）。
fn parent_of(idx: &RootIndex, path: &Path) -> Option<u32> {
    locate(idx, path.parent()?).map(|p| p.unwrap_or(NONE))
}

fn entry(c: &Child) -> NewEntry<'_> {
    NewEntry { name: &c.name, is_dir: c.is_dir, hidden: c.hidden, meta_known: true, size: c.size, modified: c.modified }
}

/// 讓索引裡的這個路徑與檔案系統一致。
pub fn reconcile(idx: &mut RootIndex, path: &Path, stats: &mut ApplyStats) {
    reconcile_inner(idx, path, stats, 64);
}

fn reconcile_inner(idx: &mut RootIndex, path: &Path, stats: &mut ApplyStats, budget: u32) {
    let text = path.to_string_lossy();
    if strip_root(idx.root(), &text).is_none() {
        return;
    }
    let existing = match idx.locate(&text) {
        Some(None) => return, // 根目錄本身
        found => found.flatten(),
    };
    let child = match walk::describe(path) {
        Ok(c) => c,
        Err(e) => {
            // 只有確定不存在才刪；沒有權限之類的錯誤維持原狀。
            if e.kind() == io::ErrorKind::NotFound {
                if let Some(id) = existing {
                    idx.remove(id);
                    stats.removed += 1;
                }
            }
            return;
        }
    };
    let Some(parent) = parent_of(idx, path) else {
        // 父資料夾也還沒進索引：處理父資料夾（會連同底下的項目一起列舉）。
        if let (Some(p), true) = (path.parent(), budget > 0) {
            reconcile_inner(idx, p, stats, budget - 1);
        }
        return;
    };
    match existing {
        Some(id) if idx.is_dir(id) != child.is_dir => {
            idx.remove(id);
            stats.removed += 1;
            insert_tree(idx, parent, path, &child, stats);
        }
        Some(mut id) => {
            if idx.parent(id) != parent || idx.name(id) != child.name {
                id = idx.relocate(id, parent, &child.name);
                stats.moved += 1;
                if id == NONE {
                    return;
                }
            }
            if idx.known_meta(id) != Some((child.size, child.modified)) {
                idx.set_meta(id, child.size, child.modified);
                stats.touched += 1;
            }
            if idx.is_hidden(id) != child.hidden {
                idx.set_hidden(id, child.hidden);
                stats.touched += 1;
            }
        }
        None => insert_tree(idx, parent, path, &child, stats),
    }
}

/// 新增一個項目；是資料夾時連同底下所有項目一起列舉加入。
fn insert_tree(idx: &mut RootIndex, parent: u32, path: &Path, child: &Child, stats: &mut ApplyStats) {
    let id = idx.insert(parent, &entry(child), None);
    if id == NONE {
        return;
    }
    stats.added += 1;
    if !child.descend {
        return;
    }
    let mut stack = vec![(path.to_path_buf(), id)];
    while let Some((dir, id)) = stack.pop() {
        let Ok(children) = walk::read_children(&dir) else { continue };
        for c in &children {
            let cid = idx.insert(id, &entry(c), None);
            if cid == NONE {
                return;
            }
            stats.added += 1;
            if c.descend {
                stack.push((dir.join(&c.name), cid));
            }
        }
    }
}

/// 改名或搬家：舊路徑在索引裡、新路徑還沒有時直接搬過去（保留底下的項目），
/// 之後兩個路徑都再與檔案系統核對一次。
fn rename(idx: &mut RootIndex, from: &Path, to: &Path, stats: &mut ApplyStats) {
    let from_id = locate(idx, from).flatten();
    let to_id = locate(idx, to).flatten();
    if let (Some(id), None) = (from_id, to_id) {
        if let (Ok(child), Some(parent)) = (walk::describe(to), parent_of(idx, to)) {
            if walk::describe(from).is_err() && idx.is_dir(id) == child.is_dir {
                idx.relocate(id, parent, &child.name);
                stats.moved += 1;
            }
        }
    }
    reconcile(idx, from, stats);
    reconcile(idx, to, stats);
}

#[cfg(test)]
mod tests {
    use super::super::index::BuildMethod;
    use super::*;
    use notify::event::{CreateKind, Event, RemoveKind};
    use std::fs;
    use std::sync::atomic::{AtomicBool, AtomicU64};

    fn build(root: &Path) -> RootIndex {
        walk::walk(root, &AtomicU64::new(0), &AtomicBool::new(false))
    }

    fn rel_paths(idx: &RootIndex) -> Vec<String> {
        let root = idx.root().to_string();
        let mut v: Vec<String> = (0..idx.len() as u32)
            .filter(|&i| !idx.is_dead(i))
            .map(|i| idx.path(i)[root.len()..].trim_start_matches(['/', '\\']).replace('\\', "/"))
            .collect();
        v.sort();
        v
    }

    fn ev(kind: EventKind, paths: &[&str]) -> notify::Result<Event> {
        let mut e = Event::new(kind);
        for p in paths {
            e = e.add_path(PathBuf::from(p));
        }
        Ok(e)
    }

    #[test]
    fn normalize_pairs_renames_and_dedupes() {
        let from = || EventKind::Modify(ModifyKind::Name(RenameMode::From));
        let to = || EventKind::Modify(ModifyKind::Name(RenameMode::To));
        let changes = normalize(vec![
            ev(EventKind::Create(CreateKind::File), &["/r/a"]),
            ev(EventKind::Modify(ModifyKind::Any), &["/r/a"]),
            ev(EventKind::Access(notify::event::AccessKind::Any), &["/r/z"]),
            // Windows：舊名、新名分成兩個事件。
            ev(from(), &["/r/old"]),
            ev(to(), &["/r/new"]),
            // inotify：另外還有一個同時帶新舊路徑的事件。
            ev(EventKind::Modify(ModifyKind::Name(RenameMode::Both)), &["/r/x", "/r/y"]),
            ev(from(), &["/r/moved-away"]),
            ev(EventKind::Remove(RemoveKind::File), &["/r/b"]),
            Ok(Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)),
        ]);
        assert_eq!(
            changes,
            vec![
                FsChange::Path("/r/a".into()),
                FsChange::Rename("/r/old".into(), "/r/new".into()),
                FsChange::Rename("/r/x".into(), "/r/y".into()),
                FsChange::Path("/r/moved-away".into()),
                FsChange::Path("/r/b".into()),
                FsChange::Rescan,
            ]
        );
    }

    #[test]
    fn reconcile_follows_the_file_system() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("docs/old")).unwrap();
        fs::write(root.join("docs/old/a.txt"), "1").unwrap();
        fs::write(root.join("keep.txt"), "k").unwrap();
        let mut idx = build(root);
        assert_eq!(idx.method(), BuildMethod::Walk);

        // 新增一整個資料夾樹（只收到最上層的事件）、改大小、刪檔、資料夾改名。
        fs::create_dir_all(root.join("新資料夾/深/更深")).unwrap();
        fs::write(root.join("新資料夾/深/更深/報告.pdf"), "pdf").unwrap();
        fs::write(root.join("keep.txt"), "longer content").unwrap();
        fs::rename(root.join("docs/old"), root.join("docs/renamed")).unwrap();
        let p = |s: &str| root.join(s);
        let (stats, rescan) = apply(
            &mut idx,
            &[
                FsChange::Path(p("新資料夾")),
                FsChange::Path(p("keep.txt")),
                FsChange::Rename(p("docs/old"), p("docs/renamed")),
                FsChange::Path(p("not-there")),
            ],
            None,
            &mut Aliases::default(),
        );
        assert!(!rescan);
        assert_eq!(stats.added, 4);
        assert_eq!(stats.moved, 1);
        assert_eq!(
            rel_paths(&idx),
            vec![
                "docs",
                "docs/renamed",
                "docs/renamed/a.txt",
                "keep.txt",
                "新資料夾",
                "新資料夾/深",
                "新資料夾/深/更深",
                "新資料夾/深/更深/報告.pdf"
            ]
        );
        let keep = idx.locate(&p("keep.txt").to_string_lossy()).unwrap().unwrap();
        assert_eq!(idx.known_meta(keep).unwrap().0, Some(14));
        // 改名的資料夾底下的項目沿用原本的編號以外的資料，路徑跟著變。
        let a = idx.locate(&p("docs/renamed/a.txt").to_string_lossy()).unwrap().unwrap();
        assert_eq!(idx.depth(a), 3);

        // 刪除資料夾：只收到資料夾本身的事件也要連同底下一起刪。
        fs::remove_dir_all(root.join("新資料夾")).unwrap();
        apply(&mut idx, &[FsChange::Path(p("新資料夾"))], None, &mut Aliases::default());
        assert_eq!(rel_paths(&idx), vec!["docs", "docs/renamed", "docs/renamed/a.txt", "keep.txt"]);

        // 父資料夾的事件漏掉了：處理子項目時會補上父資料夾。
        fs::create_dir_all(root.join("x/y")).unwrap();
        fs::write(root.join("x/y/z.txt"), "").unwrap();
        apply(&mut idx, &[FsChange::Path(p("x/y/z.txt"))], None, &mut Aliases::default());
        assert!(rel_paths(&idx).contains(&"x/y/z.txt".to_string()));

        // quiet 底下的路徑略過。
        fs::write(root.join("x/ignored.idx"), "").unwrap();
        let (stats, _) = apply(&mut idx, &[FsChange::Path(p("x/ignored.idx"))], Some(&p("x")), &mut Aliases::default());
        assert!(!stats.changed());
        assert!(!rel_paths(&idx).contains(&"x/ignored.idx".to_string()));

        // 檔案變資料夾。
        fs::remove_file(root.join("keep.txt")).unwrap();
        fs::create_dir(root.join("keep.txt")).unwrap();
        apply(&mut idx, &[FsChange::Path(p("keep.txt"))], None, &mut Aliases::default());
        let keep = idx.locate(&p("keep.txt").to_string_lossy()).unwrap().unwrap();
        assert!(idx.is_dir(keep));
    }

    /// 等到條件成立（監看事件是非同步的）。
    fn wait_until(mut f: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if f() {
                return true;
            }
        }
        false
    }

    #[test]
    fn watcher_keeps_index_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/old.txt"), "x").unwrap();
        let watcher = TreeWatcher::start(&root).unwrap();
        let mut idx = build(&root);
        let mut aliases = Aliases::default();

        fs::create_dir_all(root.join("新/子")).unwrap();
        fs::write(root.join("新/子/會議紀錄.docx"), "doc").unwrap();
        fs::rename(root.join("a/b"), root.join("a/c")).unwrap();
        fs::write(root.join("a/c/more.txt"), "more").unwrap();
        fs::remove_file(root.join("a/c/old.txt")).unwrap();

        let want = vec!["a", "a/c", "a/c/more.txt", "新", "新/子", "新/子/會議紀錄.docx"];
        let ok = wait_until(|| {
            if let Some(batch) = watcher.next_batch(Duration::from_millis(200), Duration::from_millis(100), 10_000) {
                apply(&mut idx, &batch, None, &mut aliases);
            }
            rel_paths(&idx) == want
        });
        assert!(ok, "索引沒有跟上：{:?}", rel_paths(&idx));
        let doc = idx.locate(&root.join("新/子/會議紀錄.docx").to_string_lossy()).unwrap().unwrap();
        assert!(idx.pinyin_key(doc).is_some(), "新項目也要有拼音");
    }

    /// 量測核對速度（每個路徑都要讀一次檔案系統）：
    /// `cargo test --release -p perry-core bench_reconcile -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_reconcile() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut idx = build(root);
        let n = 20_000;
        for i in 0..n {
            fs::write(root.join(format!("f{i}.txt")), "x").unwrap();
        }
        let changes: Vec<FsChange> = (0..n).map(|i| FsChange::Path(root.join(format!("f{i}.txt")))).collect();
        let t = Instant::now();
        let (stats, _) = apply(&mut idx, &changes, None, &mut Aliases::default());
        let took = t.elapsed();
        println!("核對 {n} 個新路徑 {took:?}（每秒約 {:.0} 個）：{stats:?}", n as f64 / took.as_secs_f64());
        let t = Instant::now();
        let (stats, _) = apply(&mut idx, &changes, None, &mut Aliases::default());
        println!("再核對一次（沒有變化）{:?}：{stats:?}", t.elapsed());
    }
}
