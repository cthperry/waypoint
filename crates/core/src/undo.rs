//! 檔案操作的復原／重做紀錄（Ctrl+Z／Ctrl+Y）。
//!
//! 每筆紀錄都記下項目完成當下的大小與修改時間；復原或重做前先比對，
//! 檔案在那之後被改過就拒絕，避免把使用者後來的修改一起丟掉。
//! 資料夾只確認還是資料夾，不比對修改時間：復原新增資料夾後再重做會建立新的資料夾，
//! 修改時間必然不同；而資料夾的復原都是搬移或移到資源回收筒，不會讓內容消失
//! （新增資料夾的復原另外確認資料夾是空的）。

use crate::delete::{now_secs, RecycleBin};
use crate::paths;
use crate::rename;
use crate::transfer::{self, Kind, Placed};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

/// 最多保留幾筆紀錄。
const LIMIT: usize = 100;

/// 項目在某個時間點的樣子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
}

pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.is_dir() {
        return Some(Stamp { is_dir: true, size: 0, modified: None });
    }
    Some(Stamp { is_dir: false, size: meta.len(), modified: meta.modified().ok() })
}

/// 一個項目從 `from` 變成 `to`；`stamp` 是它目前所在位置（完成時為 to，復原後為 from）的樣子。
#[derive(Debug, Clone)]
pub struct Step {
    pub from: PathBuf,
    pub to: PathBuf,
    stamp: Option<Stamp>,
}

impl Step {
    pub fn new(from: PathBuf, to: PathBuf) -> Self {
        let stamp = stamp(&to);
        Self { from, to, stamp }
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Copy(Vec<Step>),
    Move(Vec<Step>),
    Rename(Vec<Step>),
    NewFolder(Step),
    /// 移到資源回收筒；`since` 是開始時間（Unix 秒）。Step 的 from 與 to 都是原本的位置。
    Trash { steps: Vec<Step>, since: i64 },
    /// 無法復原的作業（例如覆蓋了既有項目）。
    Irreversible(String),
}

#[derive(Debug, Clone)]
struct Entry {
    label: String,
    action: Action,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalState {
    /// Ctrl+Z 會復原的作業。
    pub undo: Option<String>,
    /// Ctrl+Y 會重做的作業。
    pub redo: Option<String>,
}

/// 復原或重做失敗的原因。`dropped` 表示這筆紀錄已無法再處理並已移除。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
    pub dropped: bool,
}

impl Refused {
    fn keep(message: impl Into<String>) -> Self {
        Self { message: message.into(), dropped: false }
    }
    fn drop(message: impl Into<String>) -> Self {
        Self { message: message.into(), dropped: true }
    }
}

/// 復原或重做完成：作業說明與受影響的資料夾（介面據此重新整理）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub label: String,
    pub folders: Vec<PathBuf>,
}

fn folders_of(action: &Action) -> Vec<PathBuf> {
    let steps: Vec<&Step> = match action {
        Action::Copy(steps) | Action::Move(steps) | Action::Rename(steps) | Action::Trash { steps, .. } => steps.iter().collect(),
        Action::NewFolder(step) => vec![step],
        Action::Irreversible(_) => Vec::new(),
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    for step in steps {
        for path in [&step.from, &step.to] {
            if let Some(parent) = path.parent() {
                if !folders.iter().any(|f| paths::same(f, parent)) {
                    folders.push(parent.to_path_buf());
                }
            }
        }
    }
    folders
}

#[derive(Debug, Default)]
pub struct Journal {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| paths::to_string(path))
}

/// 「複製「a.txt」」或「複製 3 個項目」。
pub fn describe(verb: &str, paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("{verb}「{}」", name_of(one)),
        many => format!("{verb} {} 個項目", many.len()),
    }
}

impl Journal {
    pub fn state(&self) -> JournalState {
        JournalState { undo: self.undo.last().map(|e| e.label.clone()), redo: self.redo.last().map(|e| e.label.clone()) }
    }

    pub fn record(&mut self, label: impl Into<String>, action: Action) {
        self.undo.push(Entry { label: label.into(), action });
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 記錄複製或移動的結果；覆蓋了既有項目時記成無法復原。沒有完成任何項目時不記。
    pub fn record_transfer(&mut self, kind: Kind, placed: &[Placed]) {
        if placed.is_empty() {
            return;
        }
        let verb = if kind == Kind::Copy { "複製" } else { "移動" };
        let label = describe(verb, &placed.iter().map(|p| p.target.clone()).collect::<Vec<_>>());
        if placed.iter().any(|p| p.replaced) {
            return self.record(label, Action::Irreversible("這次作業覆蓋了既有項目，舊的內容已無法找回".into()));
        }
        let steps = placed.iter().map(|p| Step::new(p.source.clone(), p.target.clone())).collect();
        self.record(label, if kind == Kind::Copy { Action::Copy(steps) } else { Action::Move(steps) });
    }

    pub fn record_rename(&mut self, items: &[rename::PlanItem]) {
        if items.is_empty() {
            return;
        }
        let label = match items {
            [one] => format!("改名「{}」→「{}」", one.old_name, one.new_name),
            many => format!("批次改名 {} 個項目", many.len()),
        };
        self.record(label, Action::Rename(items.iter().map(|i| Step::new(i.old_path(), i.new_path())).collect()));
    }

    pub fn record_new_folder(&mut self, path: &Path) {
        self.record(format!("新增資料夾「{}」", name_of(path)), Action::NewFolder(Step::new(path.to_path_buf(), path.to_path_buf())));
    }

    pub fn record_trash(&mut self, trashed: &[PathBuf], since: i64) {
        if trashed.is_empty() {
            return;
        }
        let steps = trashed.iter().map(|p| Step { from: p.clone(), to: p.clone(), stamp: None }).collect();
        self.record(describe("刪除", trashed), Action::Trash { steps, since });
    }

    /// 復原最近一次作業，成功時回傳它的說明。
    pub fn undo(&mut self, bin: &dyn RecycleBin) -> Result<Done, Refused> {
        let Some(mut entry) = self.undo.pop() else { return Err(Refused::keep("沒有可以復原的作業")) };
        match revert(&mut entry.action, bin) {
            Ok(()) => {
                let done = Done { label: entry.label.clone(), folders: folders_of(&entry.action) };
                self.redo.push(entry);
                Ok(done)
            }
            Err(e) => {
                let message = format!("無法復原「{}」：{}", entry.label, e.message);
                if !e.dropped {
                    self.undo.push(entry);
                }
                Err(Refused { message, dropped: e.dropped })
            }
        }
    }

    /// 重做最近一次復原的作業。
    pub fn redo(&mut self, bin: &dyn RecycleBin) -> Result<Done, Refused> {
        let Some(mut entry) = self.redo.pop() else { return Err(Refused::keep("沒有可以重做的作業")) };
        match replay(&mut entry.action, bin) {
            Ok(()) => {
                let done = Done { label: entry.label.clone(), folders: folders_of(&entry.action) };
                self.undo.push(entry);
                Ok(done)
            }
            Err(e) => {
                let message = format!("無法重做「{}」：{}", entry.label, e.message);
                if !e.dropped {
                    self.redo.push(entry);
                }
                Err(Refused { message, dropped: e.dropped })
            }
        }
    }
}

/// 確認項目還是記錄時的樣子。
fn unchanged(path: &Path, expected: &Option<Stamp>, what: &str) -> Result<(), Refused> {
    match stamp(path) {
        None => Err(Refused::drop(format!("「{}」已不存在", name_of(path)))),
        Some(now) if Some(&now) != expected.as_ref() => Err(Refused::drop(format!("「{}」在{what}之後已被修改", name_of(path)))),
        Some(_) => Ok(()),
    }
}

fn free(path: &Path) -> Result<(), Refused> {
    if paths::exists(path) {
        Err(Refused::drop(format!("「{}」的位置已有同名項目", name_of(path))))
    } else {
        Ok(())
    }
}

fn io_refused(e: io::Error) -> Refused {
    Refused::keep(e.to_string())
}

/// 依序搬移；中途失敗就把已搬的搬回去，維持全有或全無。
fn move_all(moves: &[(&Path, &Path)]) -> Result<(), Refused> {
    let none = AtomicBool::new(false);
    for (i, (from, to)) in moves.iter().enumerate() {
        if let Err(e) = transfer::place(Kind::Move, from, to, &none) {
            for (done_from, done_to) in moves[..i].iter().rev() {
                let _ = transfer::place(Kind::Move, done_to, done_from, &none);
            }
            return Err(io_refused(e));
        }
    }
    Ok(())
}

fn restamp(steps: &mut [Step], at_target: bool) {
    for step in steps {
        step.stamp = stamp(if at_target { &step.to } else { &step.from });
    }
}

/// 把作業倒回去。
fn revert(action: &mut Action, bin: &dyn RecycleBin) -> Result<(), Refused> {
    let what = if matches!(action, Action::Rename(_)) { "改名" } else { "移動" };
    match action {
        Action::Irreversible(reason) => Err(Refused::drop(reason.clone())),
        Action::Copy(steps) => {
            for s in steps.iter() {
                unchanged(&s.to, &s.stamp, "複製")?;
            }
            let created: Vec<PathBuf> = steps.iter().map(|s| s.to.clone()).collect();
            bin.trash(&created).map_err(Refused::keep)?;
            restamp(steps, false);
            Ok(())
        }
        Action::Move(steps) | Action::Rename(steps) => {
            for s in steps.iter() {
                unchanged(&s.to, &s.stamp, what)?;
                // 舊位置會被這批之中的另一個項目空出來（例如互換名稱、只改大小寫）時不算衝突。
                if !steps.iter().any(|o| paths::same(&o.to, &s.from)) {
                    free(&s.from)?;
                }
            }
            if what == "改名" {
                rename::execute(steps.iter().map(|s| (s.to.clone(), s.from.clone())).collect()).map_err(io_refused)?;
            } else {
                move_all(&steps.iter().map(|s| (s.to.as_path(), s.from.as_path())).collect::<Vec<_>>())?;
            }
            restamp(steps, false);
            Ok(())
        }
        Action::NewFolder(step) => {
            unchanged(&step.to, &step.stamp, "建立")?;
            if fs::read_dir(&step.to).map(|mut d| d.next().is_some()).unwrap_or(true) {
                return Err(Refused::drop(format!("「{}」裡面已有內容", name_of(&step.to))));
            }
            fs::remove_dir(&step.to).map_err(io_refused)?;
            step.stamp = None;
            Ok(())
        }
        Action::Trash { steps, since } => {
            if !bin.can_restore() {
                return Err(Refused::drop("這個系統不支援從資源回收筒還原，請從資源回收筒手動還原"));
            }
            for s in steps.iter() {
                free(&s.from)?;
            }
            bin.restore(&steps.iter().map(|s| s.from.clone()).collect::<Vec<_>>(), *since).map_err(Refused::keep)?;
            restamp(steps, false);
            Ok(())
        }
    }
}

/// 再做一次已復原的作業。
fn replay(action: &mut Action, bin: &dyn RecycleBin) -> Result<(), Refused> {
    let is_rename = matches!(action, Action::Rename(_));
    match action {
        Action::Irreversible(reason) => Err(Refused::drop(reason.clone())),
        Action::Copy(steps) => {
            for s in steps.iter() {
                if !paths::exists(&s.from) {
                    return Err(Refused::drop(format!("來源「{}」已不存在", name_of(&s.from))));
                }
                free(&s.to)?;
            }
            let none = AtomicBool::new(false);
            for (i, s) in steps.iter().enumerate() {
                if let Err(e) = transfer::place(Kind::Copy, &s.from, &s.to, &none) {
                    for done in &steps[..i] {
                        transfer::discard(&done.to);
                    }
                    return Err(io_refused(e));
                }
            }
            restamp(steps, true);
            Ok(())
        }
        Action::Move(steps) | Action::Rename(steps) => {
            for s in steps.iter() {
                unchanged(&s.from, &s.stamp, "復原")?;
                if !steps.iter().any(|o| paths::same(&o.from, &s.to)) {
                    free(&s.to)?;
                }
            }
            if is_rename {
                rename::execute(steps.iter().map(|s| (s.from.clone(), s.to.clone())).collect()).map_err(io_refused)?;
            } else {
                move_all(&steps.iter().map(|s| (s.from.as_path(), s.to.as_path())).collect::<Vec<_>>())?;
            }
            restamp(steps, true);
            Ok(())
        }
        Action::NewFolder(step) => {
            free(&step.to)?;
            fs::create_dir(&step.to).map_err(io_refused)?;
            step.stamp = stamp(&step.to);
            Ok(())
        }
        Action::Trash { steps, since } => {
            for s in steps.iter() {
                unchanged(&s.from, &s.stamp, "還原")?;
            }
            *since = now_secs();
            bin.trash(&steps.iter().map(|s| s.from.clone()).collect::<Vec<_>>()).map_err(Refused::keep)?;
            for s in steps.iter_mut() {
                s.stamp = None;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delete::tests::FakeBin;
    use crate::transfer::{Job, Policy};

    struct Fixture {
        _tmp: tempfile::TempDir,
        src: PathBuf,
        dst: PathBuf,
        bin: FakeBin,
        journal: Journal,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("a.txt"), "A").unwrap();
        fs::create_dir(src.join("folder")).unwrap();
        fs::write(src.join("folder").join("in.txt"), "IN").unwrap();
        let bin = FakeBin::new(&tmp.path().join("bin"));
        Fixture { _tmp: tmp, src, dst, bin, journal: Journal::default() }
    }

    fn run(f: &mut Fixture, kind: Kind, sources: &[PathBuf], policy: Policy) {
        let job = Job {
            kind,
            sources: sources.iter().map(|p| paths::to_string(p)).collect(),
            destination: paths::to_string(&f.dst),
            policy,
            verify: false,
        };
        let out = transfer::run(&job, |_| {}, &AtomicBool::new(false));
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        f.journal.record_transfer(kind, &out.placed);
    }

    /// 讓修改時間一定不同（有些檔案系統的時間精度只到秒）。
    fn touch(path: &Path, content: &str) {
        fs::write(path, content).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options().write(true).open(path).unwrap().set_modified(later).unwrap();
    }

    #[test]
    fn copy_undo_trashes_the_copies_and_redo_copies_again() {
        let mut f = fixture();
        let sources = [f.src.join("a.txt"), f.src.join("folder")];
        run(&mut f, Kind::Copy, &sources, Policy::KeepBoth);
        assert_eq!(f.journal.state().undo.as_deref(), Some("複製 2 個項目"));

        let done = f.journal.undo(&f.bin).unwrap();
        assert_eq!(done.label, "複製 2 個項目");
        assert_eq!(done.folders, [f.src.clone(), f.dst.clone()]);
        assert!(!f.dst.join("a.txt").exists() && !f.dst.join("folder").exists());
        assert!(f.src.join("a.txt").exists(), "來源不受影響");
        assert_eq!(f.bin.items.lock().unwrap().len(), 2, "複本進了資源回收筒，不是直接刪掉");
        assert_eq!(f.journal.state(), JournalState { undo: None, redo: Some("複製 2 個項目".into()) });

        assert_eq!(f.journal.redo(&f.bin).unwrap().label, "複製 2 個項目");
        assert_eq!(fs::read_to_string(f.dst.join("folder").join("in.txt")).unwrap(), "IN");
        assert_eq!(f.journal.state().undo.as_deref(), Some("複製 2 個項目"));
    }

    #[test]
    fn undo_is_refused_after_the_copy_was_modified() {
        let mut f = fixture();
        let a = f.src.join("a.txt");
        run(&mut f, Kind::Copy, &[a], Policy::KeepBoth);
        touch(&f.dst.join("a.txt"), "edited");
        let refused = f.journal.undo(&f.bin).unwrap_err();
        assert!(refused.message.contains("已被修改"), "{}", refused.message);
        assert!(refused.dropped);
        assert_eq!(fs::read_to_string(f.dst.join("a.txt")).unwrap(), "edited", "修改過的檔案不能被丟掉");
        assert_eq!(f.journal.state(), JournalState::default());
    }

    #[test]
    fn move_undo_moves_back_and_redo_moves_again() {
        let mut f = fixture();
        let sources = [f.src.join("a.txt"), f.src.join("folder")];
        run(&mut f, Kind::Move, &sources, Policy::KeepBoth);
        assert!(!f.src.join("a.txt").exists());

        f.journal.undo(&f.bin).unwrap();
        assert_eq!(fs::read_to_string(f.src.join("a.txt")).unwrap(), "A");
        assert!(f.src.join("folder").join("in.txt").exists());
        assert!(!f.dst.join("a.txt").exists());

        f.journal.redo(&f.bin).unwrap();
        assert!(f.dst.join("a.txt").exists() && !f.src.join("a.txt").exists());

        // 原位置又出現同名檔案：拒絕，不覆蓋
        fs::write(f.src.join("a.txt"), "other").unwrap();
        let refused = f.journal.undo(&f.bin).unwrap_err();
        assert!(refused.message.contains("同名"), "{}", refused.message);
        assert_eq!(fs::read_to_string(f.src.join("a.txt")).unwrap(), "other");
        assert!(f.dst.join("folder").exists(), "全有或全無：資料夾也沒有被搬回去");
    }

    #[test]
    fn overwriting_is_not_undoable() {
        let mut f = fixture();
        fs::write(f.dst.join("a.txt"), "old").unwrap();
        let a = f.src.join("a.txt");
        run(&mut f, Kind::Copy, &[a], Policy::Overwrite);
        let refused = f.journal.undo(&f.bin).unwrap_err();
        assert!(refused.message.contains("覆蓋"), "{}", refused.message);
        assert_eq!(fs::read_to_string(f.dst.join("a.txt")).unwrap(), "A");
    }

    #[test]
    fn new_folder_undo_and_redo() {
        let mut f = fixture();
        let folder = crate::create::new_folder(&f.dst).unwrap();
        f.journal.record_new_folder(&folder);
        assert_eq!(f.journal.state().undo.as_deref(), Some("新增資料夾「新增資料夾」"));
        f.journal.undo(&f.bin).unwrap();
        assert!(!folder.exists());
        f.journal.redo(&f.bin).unwrap();
        assert!(folder.is_dir());

        // 裡面放了東西就不刪
        fs::write(folder.join("x.txt"), "x").unwrap();
        let refused = f.journal.undo(&f.bin).unwrap_err();
        assert!(refused.dropped);
        assert!(folder.join("x.txt").exists());
    }

    #[test]
    fn redoing_a_new_folder_then_its_rename() {
        let mut f = fixture();
        let folder = crate::create::new_folder(&f.dst).unwrap();
        f.journal.record_new_folder(&folder);
        let done = rename::rename_one(&folder, "相簿").unwrap().unwrap();
        f.journal.record_rename(&[done]);
        f.journal.undo(&f.bin).unwrap();
        f.journal.undo(&f.bin).unwrap();
        assert!(!folder.exists());
        // 重做會建立新的資料夾（修改時間不同），接著的改名仍要能重做
        f.journal.redo(&f.bin).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        f.journal.redo(&f.bin).unwrap();
        assert!(f.dst.join("相簿").is_dir());
    }

    #[test]
    fn rename_undo_redo_and_refusal() {
        let mut f = fixture();
        let done = rename::rename_one(&f.src.join("a.txt"), "b.txt").unwrap().unwrap();
        f.journal.record_rename(&[done]);
        assert_eq!(f.journal.state().undo.as_deref(), Some("改名「a.txt」→「b.txt」"));
        f.journal.undo(&f.bin).unwrap();
        assert!(f.src.join("a.txt").exists() && !f.src.join("b.txt").exists());
        f.journal.redo(&f.bin).unwrap();
        assert!(f.src.join("b.txt").exists());

        touch(&f.src.join("b.txt"), "changed");
        assert!(f.journal.undo(&f.bin).unwrap_err().message.contains("已被修改"));
        assert!(f.src.join("b.txt").exists());
    }

    #[test]
    fn batch_rename_swaps_back() {
        let mut f = fixture();
        fs::write(f.src.join("b.txt"), "B").unwrap();
        let dir = paths::to_string(&f.src);
        let item = |o: &str, n: &str| rename::PlanItem { directory: dir.clone(), old_name: o.into(), new_name: n.into(), problem: None };
        let plan = rename::Plan { changed: 2, problems: 0, can_apply: true, items: vec![item("a.txt", "b.txt"), item("b.txt", "a.txt")] };
        let journal = rename::apply(&plan).unwrap();
        f.journal.record_rename(&journal.applied);
        assert_eq!(f.journal.state().undo.as_deref(), Some("批次改名 2 個項目"));
        f.journal.undo(&f.bin).unwrap();
        assert_eq!(fs::read_to_string(f.src.join("a.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(f.src.join("b.txt")).unwrap(), "B");
    }

    #[test]
    fn trash_undo_restores_and_redo_trashes_again() {
        let mut f = fixture();
        let a = f.src.join("a.txt");
        let out = crate::delete::trash_batched(&[paths::to_string(&a)], &f.bin, |_| {}, &AtomicBool::new(false));
        f.journal.record_trash(std::slice::from_ref(&a), out.started);
        assert!(!a.exists());
        assert_eq!(f.journal.undo(&f.bin).unwrap().label, "刪除「a.txt」");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        f.journal.redo(&f.bin).unwrap();
        assert!(!a.exists());
        f.journal.undo(&f.bin).unwrap();
        assert!(a.exists());
    }

    #[test]
    fn a_new_operation_clears_redo_and_the_history_is_limited() {
        let mut f = fixture();
        let a = f.src.join("a.txt");
        run(&mut f, Kind::Copy, &[a], Policy::KeepBoth);
        f.journal.undo(&f.bin).unwrap();
        assert!(f.journal.state().redo.is_some());
        let dst = f.dst.clone();
        f.journal.record_new_folder(&dst);
        assert!(f.journal.state().redo.is_none());
        for _ in 0..(LIMIT + 10) {
            f.journal.record("x", Action::Irreversible("x".into()));
        }
        assert_eq!(f.journal.undo.len(), LIMIT);
        assert_eq!(Journal::default().undo(&f.bin).unwrap_err().message, "沒有可以復原的作業");
        assert_eq!(Journal::default().redo(&f.bin).unwrap_err().message, "沒有可以重做的作業");
    }
}
