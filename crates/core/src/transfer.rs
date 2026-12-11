//! 複製與移動檔案或資料夾。
//!
//! 安全原則：
//! - 資料夾先複製到暫存名稱，全部成功才換成正式名稱，失敗時目的地不留下半套資料夾。
//! - 覆蓋時新內容完整就位後才把舊項目換掉，失敗會還原，舊項目不會遺失。
//! - 連結資料夾（junction / symlink）保留成連結，不跟進去，避免無限遞迴。
//! - 不能把資料夾放進它自己裡面，透過連結別名也一樣。

use crate::{hash, paths};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Copy,
    Move,
}

/// 目的地已有同名項目時的處理方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    #[default]
    KeepBoth,
    Overwrite,
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub kind: Kind,
    pub sources: Vec<String>,
    pub destination: String,
    #[serde(default)]
    pub policy: Policy,
    /// 複製完成後用 SHA-256 比對來源與目的地（移動不適用，來源已不存在）。
    #[serde(default)]
    pub verify: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub succeeded: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    /// 已驗證內容一致的項目數。
    pub verified: usize,
    /// 完成的項目（復原用，不傳給介面）。
    #[serde(skip)]
    pub placed: Vec<Placed>,
}

/// 一個完成的複製或移動。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub source: PathBuf,
    pub target: PathBuf,
    /// 目的地原本的同名項目被覆蓋掉了。
    pub replaced: bool,
}

/// 跨磁碟移動時，目的地已完整，只是來源沒刪乾淨。
#[derive(Debug)]
struct SourceCleanup(io::Error);

impl fmt::Display for SourceCleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "已完整複製到目的地，但無法刪除來源：{}", self.0)
    }
}

impl std::error::Error for SourceCleanup {}

fn is_source_cleanup(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<SourceCleanup>())
}

fn fail(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| paths::to_string(path))
}

/// 目的地已有幾個同名項目（同資料夾內複製不算衝突，會自動改名）。
pub fn count_conflicts(job: &Job) -> usize {
    let dest = Path::new(&job.destination);
    job.sources
        .iter()
        .filter(|s| {
            let source = paths::normalize(Path::new(s));
            let target = dest.join(file_name(&source));
            paths::exists(&target) && !paths::same(&source, &target)
        })
        .count()
}

pub fn run(job: &Job, mut progress: impl FnMut(Progress), cancel: &AtomicBool) -> Outcome {
    let mut outcome = Outcome::default();
    let dest = paths::normalize(Path::new(&job.destination));
    let total = job.sources.len();

    for (done, raw) in job.sources.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        let source = paths::normalize(Path::new(raw));
        let name = file_name(&source);
        progress(Progress { done, total, current: Some(name.clone()) });

        let result = match transfer_one(job, &source, &dest, &name, cancel) {
            Ok(Some((target, replaced))) if job.verify && job.kind == Kind::Copy => verify(&source, &target, cancel).map(|()| {
                outcome.verified += 1;
                Some((target, replaced))
            }),
            other => other,
        };
        match result {
            Ok(Some((target, replaced))) => {
                outcome.succeeded += 1;
                outcome.placed.push(Placed { source, target, replaced });
            }
            Ok(None) => outcome.skipped += 1,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                outcome.cancelled = true;
                break;
            }
            Err(e) => outcome.errors.push(format!("{name}：{e}")),
        }
    }

    progress(Progress { done: total, total, current: None });
    outcome
}

/// 複製後比對內容；不一致時回報錯誤（已複製的項目保留，方便使用者自行檢查）。
fn verify(source: &Path, target: &Path, cancel: &AtomicBool) -> io::Result<()> {
    match hash::same_content(source, target, cancel) {
        Ok(true) => Ok(()),
        Ok(false) => Err(fail("驗證失敗：複製後的內容與來源不一致。")),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
        Err(e) => Err(fail(format!("無法驗證：{e}"))),
    }
}

/// 回傳 Ok(Some((目的地, 是否覆蓋了既有項目))) 表示完成，Ok(None) 表示略過。
fn transfer_one(job: &Job, source: &Path, dest: &Path, name: &str, cancel: &AtomicBool) -> io::Result<Option<(PathBuf, bool)>> {
    let meta = fs::symlink_metadata(source).map_err(|_| fail("來源已不存在。"))?;
    let is_dir = meta.is_dir() || (meta.file_type().is_symlink() && source.is_dir() && job.kind == Kind::Copy);
    if is_dir && paths::is_same_or_inside_resolved(dest, source) {
        return Err(fail("不能把資料夾放進它自己裡面。"));
    }

    let target = dest.join(name);
    let same_item = paths::same(source, &target);

    if same_item && job.kind == Kind::Move {
        return Ok(None);
    }
    if same_item || !paths::exists(&target) {
        let target = if same_item { dest.join(paths::unique_name(dest, name, is_dir)) } else { target };
        transfer(job.kind, source, &target, is_dir, cancel)?;
        return Ok(Some((target, false)));
    }

    match job.policy {
        Policy::Skip => Ok(None),
        Policy::KeepBoth => {
            let target = dest.join(paths::unique_name(dest, name, is_dir));
            transfer(job.kind, source, &target, is_dir, cancel)?;
            Ok(Some((target, false)))
        }
        Policy::Overwrite => {
            replace_existing(job.kind, source, &target, is_dir, cancel)?;
            Ok(Some((target, true)))
        }
    }
}

/// 把一個項目複製或移動到指定的完整路徑（復原／重做用）。目的地已存在時拒絕。
pub fn place(kind: Kind, source: &Path, target: &Path, cancel: &AtomicBool) -> io::Result<()> {
    let meta = fs::symlink_metadata(source).map_err(|_| fail(format!("「{}」已不存在。", file_name(source))))?;
    let is_dir = meta.is_dir() || (meta.file_type().is_symlink() && source.is_dir() && kind == Kind::Copy);
    if is_dir && paths::is_same_or_inside_resolved(target, source) {
        return Err(fail("不能把資料夾放進它自己裡面。"));
    }
    if let Some(parent) = target.parent() {
        if !parent.is_dir() {
            return Err(fail(format!("「{}」已不存在。", paths::to_string(parent))));
        }
    }
    transfer(kind, source, target, is_dir, cancel)
}

/// 刪除剛建立的項目（重做失敗時收拾用）。
pub(crate) fn discard(path: &Path) {
    try_delete(path)
}

fn temp_sibling(target: &Path, tag: &str) -> PathBuf {
    let dir = target.parent().unwrap_or(Path::new("."));
    dir.join(format!(".pfm-{tag}-{}", uuid::Uuid::new_v4().simple()))
}

/// 覆蓋：先把來源完整放到暫存名稱，成功後才把舊項目改名備份、換上新項目，最後刪除備份。
/// 任何一步失敗都會還原，舊項目不會因為來源讀取失敗而遺失。
fn replace_existing(kind: Kind, source: &Path, target: &Path, is_dir: bool, cancel: &AtomicBool) -> io::Result<()> {
    let staging = temp_sibling(target, "staging");
    let mut cleanup_failure = None;
    match transfer(kind, source, &staging, is_dir, cancel) {
        Ok(()) => {}
        Err(e) if is_source_cleanup(&e) => cleanup_failure = Some(e),
        Err(e) => {
            try_delete(&staging);
            return Err(e);
        }
    }

    let backup = temp_sibling(target, "backup");
    if let Err(e) = move_item(target, &backup) {
        unstage(kind, &staging, source);
        return Err(e);
    }
    if let Err(e) = move_item(&staging, target) {
        try_move(&backup, target);
        unstage(kind, &staging, source);
        return Err(e);
    }
    try_delete(&backup);
    cleanup_failure.map_or(Ok(()), Err)
}

fn unstage(kind: Kind, staging: &Path, source: &Path) {
    match kind {
        Kind::Copy => try_delete(staging),
        Kind::Move => try_move(staging, source),
    }
}

/// 改名但不覆蓋既有項目（Windows 的 rename 會直接蓋掉同名檔案）。
fn move_item(from: &Path, to: &Path) -> io::Result<()> {
    if paths::exists(to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "目的地已有同名項目。"));
    }
    fs::rename(from, to)
}

fn try_move(from: &Path, to: &Path) {
    if paths::exists(from) {
        let _ = move_item(from, to);
    }
}

fn try_delete(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        let _ = if meta.is_dir() { fs::remove_dir_all(path) } else { remove_file_or_link(path) };
    }
}

fn remove_file_or_link(path: &Path) -> io::Result<()> {
    // Windows 的資料夾連結要用 remove_dir 刪，刪掉的只有連結本身。
    fs::remove_file(path).or_else(|e| if path.is_dir() { fs::remove_dir(path) } else { Err(e) })
}

fn transfer(kind: Kind, source: &Path, target: &Path, is_dir: bool, cancel: &AtomicBool) -> io::Result<()> {
    if paths::exists(target) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "目的地已有同名項目。"));
    }

    if kind == Kind::Move {
        match fs::rename(source, target) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
            Err(e) => return Err(e),
        }
    }

    if !is_dir {
        fs::copy(source, target)?;
    } else {
        // 資料夾複製（或跨磁碟移動）先複製到暫存名稱，全部成功才改成正式名稱。
        let staging = temp_sibling(target, "staging");
        if let Err(e) = copy_dir(source, &staging, cancel).and_then(|()| move_item(&staging, target)) {
            try_delete(&staging);
            return Err(e);
        }
    }

    if kind == Kind::Move {
        let removed = if is_dir { fs::remove_dir_all(source) } else { fs::remove_file(source) };
        removed.map_err(|e| io::Error::other(SourceCleanup(e)))?;
    }
    Ok(())
}

fn copy_dir(source: &Path, target: &Path, cancel: &AtomicBool) -> io::Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        let entry = entry?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_symlink() && from.is_dir() {
            copy_dir_link(&from, &to)?;
        } else if file_type.is_dir() {
            copy_dir(&from, &to, cancel)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// 連結資料夾保留成連結，不跟進去，避免指回上層時無限遞迴。
fn copy_dir_link(link: &Path, destination: &Path) -> io::Result<()> {
    let name = file_name(link);
    let target = fs::read_link(link).map_err(|_| fail(format!("「{name}」是無法辨識的連結資料夾，目前不支援複製。")))?;
    #[cfg(windows)]
    let created = std::os::windows::fs::symlink_dir(&target, destination);
    #[cfg(not(windows))]
    let created = std::os::unix::fs::symlink(&target, destination);
    created.map_err(|_| fail(format!("「{name}」是連結資料夾，無法建立對應的連結（可能需要開發人員模式或系統管理員權限）。")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(kind: Kind, sources: &[&Path], dest: &Path, policy: Policy) -> Job {
        Job {
            kind,
            sources: sources.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            destination: dest.to_string_lossy().into_owned(),
            policy,
            verify: false,
        }
    }

    fn go(job: &Job) -> Outcome {
        run(job, |_| {}, &AtomicBool::new(false))
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        (tmp, src, dst)
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn copies_files_and_folders_recursively() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        let photos = src.join("photos");
        fs::create_dir(&photos).unwrap();
        fs::write(photos.join("p.jpg"), "P").unwrap();

        let out = go(&job(Kind::Copy, &[&src.join("a.txt"), &photos], &dst, Policy::KeepBoth));

        assert_eq!(out.succeeded, 2);
        assert!(out.errors.is_empty());
        assert_eq!(read(&dst.join("a.txt")), "A");
        assert_eq!(read(&dst.join("photos").join("p.jpg")), "P");
        assert!(src.join("a.txt").exists());
    }

    #[test]
    fn move_removes_the_source() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        let folder = src.join("case");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("r.txt"), "R").unwrap();

        let out = go(&job(Kind::Move, &[&src.join("a.txt"), &folder], &dst, Policy::KeepBoth));

        assert_eq!(out.succeeded, 2);
        assert!(!src.join("a.txt").exists());
        assert!(!folder.exists());
        assert_eq!(read(&dst.join("case").join("r.txt")), "R");
    }

    #[test]
    fn finished_items_are_reported_for_undo() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "new").unwrap();
        fs::write(src.join("b.txt"), "B").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();
        let out = go(&job(Kind::Copy, &[&src.join("a.txt"), &src.join("b.txt")], &dst, Policy::KeepBoth));
        assert_eq!(
            out.placed,
            [
                Placed { source: src.join("a.txt"), target: dst.join("a - 複本.txt"), replaced: false },
                Placed { source: src.join("b.txt"), target: dst.join("b.txt"), replaced: false },
            ]
        );
        let out = go(&job(Kind::Copy, &[&src.join("a.txt")], &dst, Policy::Overwrite));
        assert!(out.placed[0].replaced);
        let out = go(&job(Kind::Copy, &[&src.join("a.txt")], &dst, Policy::Skip));
        assert!(out.placed.is_empty());
        assert!(!serde_json::to_string(&out).unwrap().contains("placed"));
    }

    #[test]
    fn place_puts_an_item_at_an_exact_path() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        let none = AtomicBool::new(false);
        place(Kind::Copy, &src.join("a.txt"), &dst.join("x.txt"), &none).unwrap();
        assert_eq!(read(&dst.join("x.txt")), "A");
        assert!(place(Kind::Copy, &src.join("a.txt"), &dst.join("x.txt"), &none).is_err(), "目的地已存在");
        place(Kind::Move, &dst.join("x.txt"), &src.join("y.txt"), &none).unwrap();
        assert!(!dst.join("x.txt").exists());
        assert!(place(Kind::Move, &src.join("gone"), &dst.join("z"), &none).is_err());
        assert!(place(Kind::Copy, &src, &src.join("inner"), &none).is_err());
    }

    #[test]
    fn conflicts_are_counted_but_same_folder_copies_are_not() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "new").unwrap();
        fs::write(src.join("b.txt"), "B").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();
        assert_eq!(count_conflicts(&job(Kind::Copy, &[&src.join("a.txt"), &src.join("b.txt")], &dst, Policy::KeepBoth)), 1);
        assert_eq!(count_conflicts(&job(Kind::Copy, &[&src.join("a.txt")], &src, Policy::KeepBoth)), 0);
    }

    #[test]
    fn keep_both_skip_and_overwrite() {
        let (_t, src, dst) = setup();
        let a = src.join("a.txt");
        fs::write(&a, "new").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();

        let out = go(&job(Kind::Copy, &[&a], &dst, Policy::Skip));
        assert_eq!((out.succeeded, out.skipped), (0, 1));
        assert_eq!(read(&dst.join("a.txt")), "old");

        go(&job(Kind::Copy, &[&a], &dst, Policy::KeepBoth));
        assert_eq!(read(&dst.join("a - 複本.txt")), "new");
        assert_eq!(read(&dst.join("a.txt")), "old");

        go(&job(Kind::Copy, &[&a], &dst, Policy::Overwrite));
        assert_eq!(read(&dst.join("a.txt")), "new");
        assert_eq!(names(&dst), ["a - 複本.txt", "a.txt"]);
    }

    #[test]
    fn copying_into_the_same_folder_makes_a_copy() {
        let (_t, src, _dst) = setup();
        let a = src.join("a.txt");
        fs::write(&a, "A").unwrap();
        let out = go(&job(Kind::Copy, &[&a], &src, Policy::KeepBoth));
        assert_eq!(out.succeeded, 1);
        assert_eq!(read(&src.join("a - 複本.txt")), "A");
    }

    #[test]
    fn moving_into_the_same_folder_is_skipped() {
        let (_t, src, _dst) = setup();
        let a = src.join("a.txt");
        fs::write(&a, "A").unwrap();
        let out = go(&job(Kind::Move, &[&a], &src, Policy::KeepBoth));
        assert_eq!((out.succeeded, out.skipped), (0, 1));
        assert!(a.exists());
    }

    #[test]
    fn a_folder_cannot_go_inside_itself() {
        let (_t, src, _dst) = setup();
        let inner = src.join("inner");
        fs::create_dir(&inner).unwrap();
        let out = go(&job(Kind::Copy, &[&src], &inner, Policy::KeepBoth));
        assert_eq!(out.errors.len(), 1);
        assert!(names(&inner).is_empty());
    }

    #[test]
    fn missing_sources_are_reported_and_the_rest_continue() {
        let (_t, src, dst) = setup();
        fs::write(src.join("b.txt"), "B").unwrap();
        let out = go(&job(Kind::Copy, &[&src.join("gone.txt"), &src.join("b.txt")], &dst, Policy::KeepBoth));
        assert_eq!(out.succeeded, 1);
        assert_eq!(out.errors.len(), 1);
        assert!(out.errors[0].starts_with("gone.txt："));
    }

    #[test]
    fn overwrite_replaces_a_folder_and_leaves_no_temporary_items() {
        let (_t, src, dst) = setup();
        let case = src.join("case");
        fs::create_dir(&case).unwrap();
        fs::write(case.join("new.txt"), "N").unwrap();
        fs::create_dir(dst.join("case")).unwrap();
        fs::write(dst.join("case").join("old.txt"), "O").unwrap();

        let out = go(&job(Kind::Copy, &[&case], &dst, Policy::Overwrite));

        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(names(&dst.join("case")), ["new.txt"]);
        assert_eq!(names(&dst), ["case"]);
    }

    #[test]
    fn cancelling_stops_before_the_next_item() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        let out = run(&job(Kind::Copy, &[&src.join("a.txt")], &dst, Policy::KeepBoth), |_| {}, &AtomicBool::new(true));
        assert!(out.cancelled);
        assert!(names(&dst).is_empty());
    }

    #[test]
    fn progress_reports_each_item_and_the_end() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        fs::write(src.join("b.txt"), "B").unwrap();
        let mut seen = Vec::new();
        run(&job(Kind::Copy, &[&src.join("a.txt"), &src.join("b.txt")], &dst, Policy::KeepBoth), |p| seen.push(p), &AtomicBool::new(false));
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[1].current.as_deref(), Some("b.txt"));
        assert_eq!((seen[2].done, seen[2].current.clone()), (2, None));
    }

    #[test]
    fn verify_defaults_to_off_and_checks_copies_when_on() {
        let parsed: Job = serde_json::from_str(r#"{"kind":"copy","sources":[],"destination":"x"}"#).unwrap();
        assert!(!parsed.verify);

        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        let folder = src.join("f");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("b.txt"), "B").unwrap();

        let mut checked = job(Kind::Copy, &[&src.join("a.txt"), &folder], &dst, Policy::KeepBoth);
        checked.verify = true;
        let out = go(&checked);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!((out.succeeded, out.verified), (2, 2));

        // 同名保留兩者時驗證的是新產生的複本。
        let out = go(&checked);
        assert_eq!((out.succeeded, out.verified), (2, 2));
        assert_eq!(read(&dst.join("a - 複本.txt")), "A");

        let out = go(&job(Kind::Copy, &[&src.join("a.txt")], &dst, Policy::KeepBoth));
        assert_eq!((out.succeeded, out.verified), (1, 0));
    }

    #[test]
    fn verification_reports_a_mismatch() {
        let (_t, src, dst) = setup();
        fs::write(src.join("a.txt"), "A").unwrap();
        fs::write(dst.join("a.txt"), "Z").unwrap();
        assert!(verify(&src.join("a.txt"), &dst.join("a.txt"), &AtomicBool::new(false)).is_err());
        assert!(verify(&src.join("a.txt"), &src.join("a.txt"), &AtomicBool::new(false)).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_back_to_the_folder_is_copied_as_a_link() {
        let (_t, src, dst) = setup();
        let case = src.join("case");
        fs::create_dir(&case).unwrap();
        fs::write(case.join("a.txt"), "A").unwrap();
        std::os::unix::fs::symlink(&case, case.join("loop")).unwrap();

        let out = go(&job(Kind::Copy, &[&case], &dst, Policy::KeepBoth));

        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(read(&dst.join("case").join("a.txt")), "A");
        assert_eq!(fs::read_link(dst.join("case").join("loop")).unwrap(), case);
    }

    #[cfg(unix)]
    #[test]
    fn copying_into_an_alias_of_itself_is_rejected() {
        let (t, src, _dst) = setup();
        let case = src.join("case");
        fs::create_dir(&case).unwrap();
        fs::write(case.join("a.txt"), "A").unwrap();
        let alias = t.path().join("alias");
        std::os::unix::fs::symlink(&case, &alias).unwrap();

        let out = go(&job(Kind::Copy, &[&case], &alias, Policy::KeepBoth));

        assert_eq!(out.errors.len(), 1);
        assert_eq!(names(&case), ["a.txt"]);
    }

    /// 讓檔案暫時無法讀取：Windows 用不分享的方式開啟，其他系統拿掉讀取權限。
    /// 回傳 None 表示這台機器做不到（例如以 root 執行），測試直接略過。
    struct Lock {
        #[cfg(windows)]
        _file: fs::File,
        #[cfg(unix)]
        path: PathBuf,
    }

    #[cfg(windows)]
    fn lock(path: &Path) -> Option<Lock> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new().read(true).share_mode(0).open(path).ok()?;
        Some(Lock { _file: file })
    }

    #[cfg(unix)]
    fn lock(path: &Path) -> Option<Lock> {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).ok()?;
        if fs::File::open(path).is_ok() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).ok()?;
            return None; // root 不受權限限制
        }
        Some(Lock { path: path.to_path_buf() })
    }

    #[cfg(unix)]
    impl Drop for Lock {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o644));
        }
    }

    #[test]
    fn a_failed_folder_copy_leaves_nothing_behind() {
        let (_t, src, dst) = setup();
        let case = src.join("case");
        fs::create_dir(&case).unwrap();
        fs::write(case.join("a.txt"), "A").unwrap();
        let locked = case.join("b.txt");
        fs::write(&locked, "B").unwrap();
        let Some(guard) = lock(&locked) else { return };

        let out = go(&job(Kind::Copy, &[&case], &dst, Policy::KeepBoth));

        drop(guard);
        assert_eq!(out.errors.len(), 1);
        assert!(names(&dst).is_empty());
    }

    #[test]
    fn a_failed_overwrite_keeps_the_existing_destination() {
        let (_t, src, dst) = setup();
        let a = src.join("a.txt");
        fs::write(&a, "new").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();
        let Some(guard) = lock(&a) else { return };

        let out = go(&job(Kind::Copy, &[&a], &dst, Policy::Overwrite));

        drop(guard);
        assert_eq!(out.errors.len(), 1);
        assert_eq!(read(&dst.join("a.txt")), "old");
        assert_eq!(names(&dst), ["a.txt"]);
    }
}
