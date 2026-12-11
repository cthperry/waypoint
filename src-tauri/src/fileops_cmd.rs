//! 剪貼簿、新增資料夾、單一改名、永久刪除、資源回收筒與復原／重做的指令。
//! 會動到檔案的作業和複製／移動共用同一個排隊鎖與取消旗標，一次只跑一個。

use crate::{blocking, CmdResult, Transfers};
use perry_core::clipboard::{self, ClipFiles};
use perry_core::delete::{self, SystemBin};
use perry_core::transfer::Progress;
use perry_core::undo::{self, JournalState};
use perry_core::{create, paths, rename};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State, WebviewWindow};

#[derive(Default)]
pub struct FileOps {
    journal: Mutex<undo::Journal>,
}

impl FileOps {
    pub fn journal(&self) -> MutexGuard<'_, undo::Journal> {
        self.journal.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub type Ops = Arc<FileOps>;

/// 剪貼簿要綁在程式的視窗上（Windows 的 HWND），其他系統不需要。
fn owner(window: &WebviewWindow) -> isize {
    #[cfg(windows)]
    {
        window.hwnd().map(|h| h.0 as isize).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}

// 剪貼簿的指令不加 async：在主執行緒執行，和視窗同一個執行緒開啟剪貼簿。

#[tauri::command]
pub fn clipboard_write(window: WebviewWindow, files: ClipFiles) -> CmdResult<()> {
    crate::preview_cmd::reject_inside_archive(&files.paths)?;
    clipboard::write(&files, owner(&window)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clipboard_read(window: WebviewWindow) -> CmdResult<Option<ClipFiles>> {
    clipboard::read(owner(&window)).map_err(|e| e.to_string())
}

/// 剪下的檔案貼上後清空剪貼簿（只在內容還是同一批時）。
#[tauri::command]
pub fn clipboard_clear_cut(window: WebviewWindow, paths: Vec<String>) -> CmdResult<()> {
    clipboard::clear_if_cut(&paths, owner(&window)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_folder(ops: State<'_, Ops>, dir: String) -> CmdResult<String> {
    crate::preview_cmd::reject_inside_archive(std::slice::from_ref(&dir))?;
    let ops = ops.inner().clone();
    blocking(move || {
        let path = create::new_folder(Path::new(&dir)).map_err(|e| format!("無法建立資料夾：{e}"))?;
        ops.journal().record_new_folder(&path);
        Ok(paths::to_string(&path))
    })
    .await?
}

/// 單一項目改名，回傳新的路徑（名稱沒變時回傳原路徑）。
#[tauri::command]
pub async fn rename_item(ops: State<'_, Ops>, path: String, new_name: String) -> CmdResult<String> {
    crate::preview_cmd::reject_inside_archive(std::slice::from_ref(&path))?;
    let ops = ops.inner().clone();
    blocking(move || match rename::rename_one(Path::new(&path), &new_name).map_err(|e| e.to_string())? {
        Some(item) => {
            let renamed = paths::to_string(&item.new_path());
            ops.journal().record_rename(&[item]);
            Ok(renamed)
        }
        None => Ok(path),
    })
    .await?
}

#[tauri::command]
pub async fn measure_items(paths: Vec<String>) -> CmdResult<delete::Measure> {
    blocking(move || delete::measure(&paths, &AtomicBool::new(false)).map_err(|e| e.to_string())).await?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    id: u64,
    progress: Progress,
}

/// 進度事件最多每 80 毫秒送一次（刪除大量小檔時不會塞爆介面），最後一次一定送出。
fn throttled(app: AppHandle, id: u64) -> impl FnMut(Progress) {
    let mut last: Option<Instant> = None;
    move |progress: Progress| {
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_millis(80));
        if due || progress.current.is_none() {
            last = Some(Instant::now());
            let _ = app.emit("transfer-progress", ProgressEvent { id, progress });
        }
    }
}

#[tauri::command]
pub async fn delete_permanently(app: AppHandle, transfers: State<'_, Arc<Transfers>>, id: u64, paths: Vec<String>) -> CmdResult<delete::DeleteOutcome> {
    crate::preview_cmd::reject_inside_archive(&paths)?;
    let transfers = transfers.inner().clone();
    blocking(move || {
        let _turn = transfers.queue.lock().unwrap_or_else(|e| e.into_inner());
        transfers.cancel.store(false, Ordering::Relaxed);
        delete::delete_permanently(&paths, throttled(app, id), &transfers.cancel)
    })
    .await
}

#[tauri::command]
pub async fn delete_to_trash(
    app: AppHandle,
    transfers: State<'_, Arc<Transfers>>,
    ops: State<'_, Ops>,
    id: u64,
    paths: Vec<String>,
) -> CmdResult<delete::TrashOutcome> {
    crate::preview_cmd::reject_inside_archive(&paths)?;
    let transfers = transfers.inner().clone();
    let ops = ops.inner().clone();
    blocking(move || {
        let _turn = transfers.queue.lock().unwrap_or_else(|e| e.into_inner());
        transfers.cancel.store(false, Ordering::Relaxed);
        let outcome = delete::trash_batched(&paths, &SystemBin, throttled(app, id), &transfers.cancel);
        let trashed: Vec<PathBuf> = outcome.trashed.iter().map(|p| paths::normalize(Path::new(p))).collect();
        ops.journal().record_trash(&trashed, outcome.started);
        outcome
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    /// 成功時為作業說明；失敗時為 None。
    label: Option<String>,
    /// 受影響的資料夾，介面據此重新整理。
    folders: Vec<String>,
    /// 失敗原因。
    error: Option<String>,
    state: JournalState,
}

#[tauri::command]
pub fn journal_state(ops: State<'_, Ops>) -> JournalState {
    ops.journal().state()
}

async fn step(transfers: Arc<Transfers>, ops: Ops, redo: bool) -> CmdResult<UndoResult> {
    blocking(move || {
        let _turn = transfers.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut journal = ops.journal();
        let result = if redo { journal.redo(&SystemBin) } else { journal.undo(&SystemBin) };
        let state = journal.state();
        match result {
            Ok(done) => UndoResult {
                label: Some(done.label),
                folders: done.folders.iter().map(|p| paths::to_string(p)).collect(),
                error: None,
                state,
            },
            Err(refused) => UndoResult { label: None, folders: Vec::new(), error: Some(refused.message), state },
        }
    })
    .await
}

#[tauri::command]
pub async fn undo_last(transfers: State<'_, Arc<Transfers>>, ops: State<'_, Ops>) -> CmdResult<UndoResult> {
    step(transfers.inner().clone(), ops.inner().clone(), false).await
}

#[tauri::command]
pub async fn redo_last(transfers: State<'_, Arc<Transfers>>, ops: State<'_, Ops>) -> CmdResult<UndoResult> {
    step(transfers.inner().clone(), ops.inner().clone(), true).await
}
