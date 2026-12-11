//! 刪除：永久刪除（Shift+Delete）與分批移到資源回收筒，都在背景執行、回報進度、可以取消。
//!
//! 永久刪除遇到刪不掉的檔案時停下來，回報是哪個檔案、原因與（Windows 上）正在使用它的程式，
//! 由介面詢問要重試、略過還是取消，再用剩下的項目繼續。

use crate::locks::{self, Holder};
use crate::paths;
use crate::transfer::Progress;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 刪不掉的項目。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// 選取的項目（重試時重新刪除這一項）。
    pub item: String,
    /// 實際刪不掉的檔案或資料夾（可能在 item 裡面）。
    pub path: String,
    pub error: String,
    /// 正在使用這個檔案的程式（只有 Windows 查得到）。
    pub holders: Vec<Holder>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOutcome {
    pub deleted: usize,
    /// 停在這個項目；None 表示沒有失敗。
    pub failure: Option<Failure>,
    /// 失敗或取消後還沒處理的項目（不含失敗的那一項）。
    pub remaining: Vec<String>,
    pub cancelled: bool,
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "已取消")
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| paths::to_string(path))
}

/// 永久刪除，不經過資源回收筒。遇到第一個失敗就停下來回報。
pub fn delete_permanently(items: &[String], mut progress: impl FnMut(Progress), cancel: &AtomicBool) -> DeleteOutcome {
    let mut outcome = DeleteOutcome::default();
    let total = items.len();
    for (done, raw) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            outcome.remaining = items[done..].to_vec();
            break;
        }
        let item = paths::normalize(Path::new(raw));
        if paths::is_root(&item) {
            outcome.failure = Some(Failure { item: raw.clone(), path: raw.clone(), error: "不能刪除磁碟根目錄。".into(), holders: Vec::new() });
            outcome.remaining = items[done + 1..].to_vec();
            break;
        }
        let mut report = |path: &Path| progress(Progress { done, total, current: Some(name_of(path)) });
        report(&item);
        match remove_item(&item, &mut report, cancel) {
            Ok(()) => outcome.deleted += 1,
            Err((_, e)) if e.kind() == io::ErrorKind::Interrupted => {
                outcome.cancelled = true;
                // 刪到一半的資料夾還在，留在剩下的項目裡。
                outcome.remaining = items[done..].to_vec();
                break;
            }
            Err((path, e)) => {
                outcome.failure = Some(Failure {
                    item: raw.clone(),
                    path: paths::to_string(&path),
                    error: describe(&e),
                    holders: locks::holders(&path),
                });
                outcome.remaining = items[done + 1..].to_vec();
                break;
            }
        }
    }
    progress(Progress { done: total, total, current: None });
    outcome
}

fn describe(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => format!("沒有權限或檔案正在使用中（{e}）"),
        _ => e.to_string(),
    }
}

type Failed = (PathBuf, io::Error);

fn remove_item(path: &Path, report: &mut impl FnMut(&Path), cancel: &AtomicBool) -> Result<(), Failed> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()), // 已經不在了
        Err(e) => return Err((path.to_path_buf(), e)),
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        remove_tree(path, report, cancel)
    } else {
        remove_file(path).map_err(|e| (path.to_path_buf(), e))
    }
}

/// 遞迴刪除資料夾。連結資料夾只刪連結本身，不跟進去。
fn remove_tree(dir: &Path, report: &mut impl FnMut(&Path), cancel: &AtomicBool) -> Result<(), Failed> {
    let entries = fs::read_dir(dir).map_err(|e| (dir.to_path_buf(), e))?;
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err((dir.to_path_buf(), interrupted()));
        }
        let entry = entry.map_err(|e| (dir.to_path_buf(), e))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| (path.clone(), e))?;
        if file_type.is_dir() && !file_type.is_symlink() {
            remove_tree(&path, report, cancel)?;
        } else {
            report(&path);
            remove_file(&path).map_err(|e| (path.clone(), e))?;
        }
    }
    fs::remove_dir(dir).or_else(|e| clear_readonly_and(dir, e, |p: &Path| fs::remove_dir(p))).map_err(|e| (dir.to_path_buf(), e))
}

fn remove_file(path: &Path) -> io::Result<()> {
    let attempt = |p: &Path| fs::remove_file(p).or_else(|e| if p.is_dir() { fs::remove_dir(p) } else { Err(e) });
    match attempt(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => clear_readonly_and(path, e, attempt),
    }
}

/// Windows 的唯讀檔案不能直接刪除：拿掉唯讀屬性再試一次。
fn clear_readonly_and(path: &Path, error: io::Error, retry: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                if fs::set_permissions(path, perms).is_ok() {
                    return retry(path);
                }
            }
        }
    }
    Err(error)
}

/// 確認對話框顯示的統計：檔案數、資料夾數與合計大小（不跟進連結）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measure {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

pub fn measure(items: &[String], cancel: &AtomicBool) -> io::Result<Measure> {
    fn walk(path: &Path, m: &mut Measure, cancel: &AtomicBool) -> io::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(interrupted());
        }
        let Ok(meta) = fs::symlink_metadata(path) else { return Ok(()) };
        if meta.is_dir() && !meta.file_type().is_symlink() {
            m.folders += 1;
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    walk(&entry.path(), m, cancel)?;
                }
            }
        } else {
            m.files += 1;
            m.bytes += meta.len();
        }
        Ok(())
    }
    let mut m = Measure::default();
    for item in items {
        walk(Path::new(item), &mut m, cancel)?;
    }
    Ok(m)
}

/// 資源回收筒。實際的系統回收筒用 [`SystemBin`]，測試可以換成假的。
pub trait RecycleBin: Sync {
    fn trash(&self, paths: &[PathBuf]) -> Result<(), String>;
    /// 把原本在這些位置、在 `since`（Unix 秒）之後丟進回收筒的項目放回原處。
    fn restore(&self, paths: &[PathBuf], since: i64) -> Result<(), String>;
    /// 這個系統能不能從回收筒還原。
    fn can_restore(&self) -> bool;
}

/// 系統的資源回收筒（Windows 用 IFileOperation，一次呼叫處理一整批）。
pub struct SystemBin;

impl RecycleBin for SystemBin {
    fn trash(&self, paths: &[PathBuf]) -> Result<(), String> {
        trash::delete_all(paths).map_err(|e| e.to_string())
    }

    #[cfg(any(windows, all(unix, not(target_os = "macos"), not(target_os = "ios"), not(target_os = "android"))))]
    fn restore(&self, paths: &[PathBuf], since: i64) -> Result<(), String> {
        let listed = trash::os_limited::list().map_err(|e| e.to_string())?;
        let mut chosen = Vec::new();
        for path in paths {
            if paths::exists(path) {
                return Err(format!("原位置已有「{}」。", name_of(path)));
            }
            // 同一個位置可能被刪過好幾次：取這次作業之後最新的那一個（容許幾秒的時鐘誤差）。
            let found = listed
                .iter()
                .filter(|item| item.time_deleted >= since - 5 && paths::same(&item.original_path(), path))
                .max_by_key(|item| item.time_deleted)
                .ok_or_else(|| format!("在資源回收筒找不到「{}」，可能已被清除或還原。", name_of(path)))?;
            chosen.push(found.clone());
        }
        trash::os_limited::restore_all(chosen).map_err(|e| e.to_string())
    }

    #[cfg(not(any(windows, all(unix, not(target_os = "macos"), not(target_os = "ios"), not(target_os = "android")))))]
    fn restore(&self, _paths: &[PathBuf], _since: i64) -> Result<(), String> {
        Err("這個系統不支援從資源回收筒還原，請手動還原。".into())
    }

    fn can_restore(&self) -> bool {
        cfg!(any(windows, all(unix, not(target_os = "macos"), not(target_os = "ios"), not(target_os = "android"))))
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashOutcome {
    /// 已移到回收筒的項目。
    pub trashed: Vec<String>,
    pub errors: Vec<String>,
    pub cancelled: bool,
    /// 開始時間（Unix 秒），還原時用來找回這次刪除的項目。
    #[serde(skip)]
    pub started: i64,
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 每批的項目數：大約分成二十批，讓進度與取消有反應，又不會每個項目各呼叫一次系統。
pub fn batch_size(total: usize) -> usize {
    total.div_ceil(20).clamp(32, 2000)
}

/// 分批移到資源回收筒。一批失敗時，只對那一批還在的項目逐一重試，找出是哪些刪不掉。
pub fn trash_batched(items: &[String], bin: &dyn RecycleBin, mut progress: impl FnMut(Progress), cancel: &AtomicBool) -> TrashOutcome {
    let mut outcome = TrashOutcome { started: now_secs(), ..Default::default() };
    let total = items.len();
    let mut done = 0;
    for chunk in items.chunks(batch_size(total)) {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        progress(Progress { done, total, current: chunk.first().map(|p| name_of(Path::new(p))) });
        let batch: Vec<PathBuf> = chunk.iter().map(|p| paths::normalize(Path::new(p))).collect();
        if bin.trash(&batch).is_ok() {
            outcome.trashed.extend(chunk.iter().cloned());
        } else {
            for (raw, path) in chunk.iter().zip(&batch) {
                if !paths::exists(path) {
                    outcome.trashed.push(raw.clone()); // 這一批裡已經成功的
                    continue;
                }
                match bin.trash(std::slice::from_ref(path)) {
                    Ok(()) => outcome.trashed.push(raw.clone()),
                    Err(e) => outcome.errors.push(format!("{}：{e}", name_of(path))),
                }
            }
        }
        done += chunk.len();
    }
    progress(Progress { done: total, total, current: None });
    outcome
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 測試用的資源回收筒：把項目搬到一個資料夾，記下原位置與時間。
    pub struct FakeBin {
        dir: PathBuf,
        pub items: Mutex<Vec<(PathBuf, PathBuf, i64)>>,
        pub calls: Mutex<usize>,
        pub refuse: Mutex<Vec<String>>,
    }

    impl FakeBin {
        pub fn new(dir: &Path) -> Self {
            fs::create_dir_all(dir).unwrap();
            Self { dir: dir.to_path_buf(), items: Mutex::new(Vec::new()), calls: Mutex::new(0), refuse: Mutex::new(Vec::new()) }
        }
    }

    impl RecycleBin for FakeBin {
        fn trash(&self, paths: &[PathBuf]) -> Result<(), String> {
            *self.calls.lock().unwrap() += 1;
            let mut failed = None;
            for path in paths {
                if self.refuse.lock().unwrap().iter().any(|r| path.ends_with(r)) {
                    failed = Some(format!("拒絕 {}", name_of(path)));
                    continue;
                }
                let stored = self.dir.join(uuid::Uuid::new_v4().simple().to_string());
                fs::rename(path, &stored).map_err(|e| e.to_string())?;
                self.items.lock().unwrap().push((path.clone(), stored, now_secs()));
            }
            failed.map_or(Ok(()), Err)
        }

        fn restore(&self, paths: &[PathBuf], since: i64) -> Result<(), String> {
            let mut items = self.items.lock().unwrap();
            for path in paths {
                let i = items.iter().rposition(|(o, _, t)| o == path && *t >= since - 5).ok_or("找不到")?;
                let (original, stored, _) = items.remove(i);
                fs::rename(stored, original).map_err(|e| e.to_string())?;
            }
            Ok(())
        }

        fn can_restore(&self) -> bool {
            true
        }
    }

    fn tree() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        fs::create_dir_all(root.join("folder").join("inner")).unwrap();
        fs::write(root.join("folder").join("inner").join("deep.txt"), "12345").unwrap();
        fs::write(root.join("folder").join("b.txt"), "abc").unwrap();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("c.txt"), "c").unwrap();
        (tmp, root)
    }

    fn s(p: &Path) -> String {
        paths::to_string(p)
    }

    #[test]
    fn measures_files_folders_and_bytes() {
        let (_t, root) = tree();
        let m = measure(&[s(&root.join("folder")), s(&root.join("a.txt"))], &AtomicBool::new(false)).unwrap();
        assert_eq!(m, Measure { files: 3, folders: 2, bytes: 9 });
        assert!(measure(&[s(&root)], &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn deletes_files_and_folders_permanently() {
        let (_t, root) = tree();
        let mut seen = Vec::new();
        let out = delete_permanently(&[s(&root.join("folder")), s(&root.join("a.txt")), s(&root.join("gone.txt"))], |p| seen.push(p), &AtomicBool::new(false));
        assert_eq!(out.deleted, 3, "已經不在的項目也算刪除完成");
        assert!(out.failure.is_none() && out.remaining.is_empty() && !out.cancelled);
        assert!(!root.join("folder").exists() && !root.join("a.txt").exists());
        assert!(root.join("c.txt").exists());
        assert!(seen.iter().any(|p| p.current.as_deref() == Some("deep.txt")));
        assert_eq!(seen.last().unwrap().current, None);
    }

    #[test]
    fn cancelling_keeps_the_rest() {
        let (_t, root) = tree();
        let items = [s(&root.join("a.txt")), s(&root.join("c.txt"))];
        let out = delete_permanently(&items, |_| {}, &AtomicBool::new(true));
        assert!(out.cancelled);
        assert_eq!(out.remaining, items);
        assert!(root.join("a.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_removed_without_touching_the_target() {
        let (_t, root) = tree();
        let link = root.join("link");
        std::os::unix::fs::symlink(root.join("folder"), &link).unwrap();
        let holder = root.join("holder");
        fs::create_dir(&holder).unwrap();
        std::os::unix::fs::symlink(root.join("folder"), holder.join("inside")).unwrap();
        let out = delete_permanently(&[s(&link), s(&holder)], |_| {}, &AtomicBool::new(false));
        assert_eq!(out.deleted, 2);
        assert!(root.join("folder").join("b.txt").exists());
    }

    /// 讓檔案刪不掉：Windows 用不分享的方式開著，其他系統把所在資料夾設成唯讀。
    struct Lock {
        #[cfg(windows)]
        _file: fs::File,
        #[cfg(unix)]
        dir: PathBuf,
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
        let dir = path.parent()?.to_path_buf();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).ok()?;
        let probe = dir.join(".probe");
        if fs::write(&probe, "").is_ok() {
            let _ = fs::remove_file(&probe);
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).ok()?;
            return None; // root 不受權限限制
        }
        Some(Lock { dir })
    }

    #[cfg(unix)]
    impl Drop for Lock {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn a_locked_file_stops_with_its_name_and_the_rest_can_continue() {
        let (_t, root) = tree();
        let locked = root.join("folder").join("inner").join("deep.txt");
        let items = [s(&root.join("a.txt")), s(&root.join("folder")), s(&root.join("c.txt"))];
        let Some(guard) = lock(&locked) else { return };

        let out = delete_permanently(&items, |_| {}, &AtomicBool::new(false));
        assert_eq!(out.deleted, 1);
        let failure = out.failure.clone().expect("應該回報失敗");
        assert_eq!(failure.item, items[1]);
        assert!(failure.path.ends_with("deep.txt"), "{}", failure.path);
        assert!(!failure.error.is_empty());
        #[cfg(windows)]
        assert!(failure.holders.iter().any(|h| h.pid == std::process::id()), "應該查到是測試程式自己開著檔案：{:?}", failure.holders);
        assert_eq!(out.remaining, [items[2].clone()]);

        // 重試仍然失敗
        let again = delete_permanently(std::slice::from_ref(&failure.item), |_| {}, &AtomicBool::new(false));
        assert!(again.failure.is_some());
        // 略過：繼續刪剩下的
        let rest = delete_permanently(&out.remaining, |_| {}, &AtomicBool::new(false));
        assert_eq!(rest.deleted, 1);
        assert!(!root.join("c.txt").exists());

        // 解除鎖定後重試成功
        drop(guard);
        let retry = delete_permanently(&[failure.item], |_| {}, &AtomicBool::new(false));
        assert!(retry.failure.is_none());
        assert!(!root.join("folder").exists());
    }

    #[test]
    fn trash_goes_in_batches() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = FakeBin::new(&tmp.path().join("bin"));
        let dir = tmp.path().join("files");
        fs::create_dir(&dir).unwrap();
        let items: Vec<String> = (0..100).map(|i| {
            let p = dir.join(format!("f{i}.txt"));
            fs::write(&p, "x").unwrap();
            s(&p)
        }).collect();
        let mut reports = 0;
        let out = trash_batched(&items, &bin, |_| reports += 1, &AtomicBool::new(false));
        assert_eq!(out.trashed.len(), 100);
        assert!(out.errors.is_empty());
        assert_eq!(*bin.calls.lock().unwrap(), 100usize.div_ceil(batch_size(100)), "每批只呼叫一次");
        assert!(reports >= 3);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_batch_is_retried_item_by_item() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = FakeBin::new(&tmp.path().join("bin"));
        bin.refuse.lock().unwrap().push("bad.txt".into());
        let items: Vec<String> = ["a.txt", "bad.txt", "c.txt"].iter().map(|n| {
            let p = tmp.path().join(n);
            fs::write(&p, "x").unwrap();
            s(&p)
        }).collect();
        let out = trash_batched(&items, &bin, |_| {}, &AtomicBool::new(false));
        assert_eq!(out.trashed.len(), 2);
        assert_eq!(out.errors.len(), 1);
        assert!(out.errors[0].starts_with("bad.txt："));
        assert!(tmp.path().join("bad.txt").exists());
    }

    #[test]
    fn cancelled_trash_leaves_items() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = FakeBin::new(&tmp.path().join("bin"));
        let p = tmp.path().join("a.txt");
        fs::write(&p, "x").unwrap();
        let out = trash_batched(&[s(&p)], &bin, |_| {}, &AtomicBool::new(true));
        assert!(out.cancelled && out.trashed.is_empty());
        assert!(p.exists());
    }

    #[test]
    fn batch_sizes() {
        assert_eq!(batch_size(1), 32);
        assert_eq!(batch_size(1000), 50);
        assert_eq!(batch_size(10_000), 500);
        assert_eq!(batch_size(1_000_000), 2000);
    }
}
