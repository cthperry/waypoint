//! 介面與核心之間的指令。所有檔案系統工作都在背景執行緒做，畫面不會卡住。

mod compare_cmd;
mod fileops_cmd;
mod preview_cmd;
mod search_cmd;

use perry_core::{archive, drives, listing, paths, places, rename, session, transfer};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub(crate) struct Transfers {
    /// 一次只跑一個複製／移動作業，其他的排隊。
    pub(crate) queue: Mutex<()>,
    pub(crate) cancel: Arc<AtomicBool>,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

fn session_store(app: &AppHandle) -> CmdResult<session::SessionStore> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(session::SessionStore::new(dir.join("session.json")))
}

fn home() -> PathBuf {
    paths::home_dir().unwrap_or_else(|| PathBuf::from("C:\\"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DefaultPaths {
    home: String,
    downloads: String,
}

#[tauri::command]
fn default_paths() -> DefaultPaths {
    let home = home();
    let downloads = home.join("Downloads");
    DefaultPaths {
        downloads: paths::to_string(if downloads.is_dir() { &downloads } else { &home }),
        home: paths::to_string(&home),
    }
}

/// 列出磁碟（含標籤與剩餘空間）。網路磁碟可能較慢，放到背景執行緒。
#[tauri::command]
async fn list_drives() -> CmdResult<Vec<drives::Drive>> {
    blocking(drives::list).await
}

/// 側邊欄的常用位置（桌面、文件、下載、圖片），只回傳存在的資料夾。
#[tauri::command]
async fn user_places() -> CmdResult<Vec<places::Place>> {
    blocking(places::current_user_places).await
}

/// 列出資料夾。輸入可以含 %VAR%、~ 或引號。用精簡的欄位陣列格式回傳，大型資料夾傳得快。
#[tauri::command]
async fn list_dir(path: String, show_hidden: bool) -> CmdResult<listing::CompactListing> {
    blocking(move || listing::list(&paths::expand_input(&path), show_hidden).map(listing::CompactListing::from).map_err(|e| e.to_string())).await?
}

#[tauri::command]
fn load_session(app: AppHandle) -> CmdResult<Option<session::SessionSnapshot>> {
    let fallback = paths::to_string(&home());
    Ok(session_store(&app)?.load().map(|s| s.sanitized(&fallback)))
}

#[tauri::command]
fn save_session(app: AppHandle, snapshot: session::SessionSnapshot) -> CmdResult<()> {
    session_store(&app)?.save(&snapshot).map_err(|e| e.to_string())
}

#[tauri::command]
async fn count_conflicts(job: transfer::Job) -> CmdResult<usize> {
    blocking(move || match archive::classify(&job)? {
        true => Ok(archive::count_conflicts(&job)),
        false => Ok(transfer::count_conflicts(&job)),
    })
    .await?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferEvent {
    id: u64,
    progress: transfer::Progress,
}

#[tauri::command]
async fn run_transfer(
    app: AppHandle,
    state: State<'_, Arc<Transfers>>,
    ops: State<'_, fileops_cmd::Ops>,
    id: u64,
    job: transfer::Job,
) -> CmdResult<transfer::Outcome> {
    let transfers = state.inner().clone();
    let ops = ops.inner().clone();
    blocking(move || {
        let _turn = transfers.queue.lock().unwrap_or_else(|e| e.into_inner());
        transfers.cancel.store(false, Ordering::Relaxed);
        let report = |progress| {
            let _ = app.emit("transfer-progress", TransferEvent { id, progress });
        };
        // 來源在壓縮檔內時改成解壓縮；放進壓縮檔或從壓縮檔移出則拒絕。
        match archive::classify(&job)? {
            true => Ok(archive::run(&job, report, &transfers.cancel)),
            false => {
                let outcome = transfer::run(&job, report, &transfers.cancel);
                ops.journal().record_transfer(job.kind, &outcome.placed);
                Ok(outcome)
            }
        }
    })
    .await?
}

#[tauri::command]
fn cancel_transfers(state: State<'_, Arc<Transfers>>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
async fn plan_rename(sources: Vec<String>, rules: rename::Rules) -> CmdResult<rename::Plan> {
    blocking(move || rename::plan(&sources, &rules)).await
}

/// 依規則重新計算再套用，不信任介面端傳回的計畫。完成後記入復原紀錄（Ctrl+Z）。
#[tauri::command]
async fn apply_rename(ops: State<'_, fileops_cmd::Ops>, sources: Vec<String>, rules: rename::Rules) -> CmdResult<rename::Journal> {
    preview_cmd::reject_inside_archive(&sources)?;
    let ops = ops.inner().clone();
    blocking(move || {
        let done = rename::apply(&rename::plan(&sources, &rules)).map_err(|e| e.to_string())?;
        ops.journal().record_rename(&done.applied);
        Ok(done)
    })
    .await?
}

/// 用預設程式開啟；成功時記到搜尋的常用項目（常開的檔案搜尋時排前面）。
#[tauri::command]
fn open_item(app: AppHandle, search: State<'_, search_cmd::SearchState>, path: String) -> CmdResult<()> {
    app.opener().open_path(&path, None::<&str>).map_err(|e| e.to_string())?;
    search.record_open(&path);
    Ok(())
}

#[tauri::command]
fn reveal_item(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(Arc::new(Transfers::default()))
        .manage(fileops_cmd::Ops::default())
        .manage(Arc::new(compare_cmd::Tasks::default()))
        .manage(search_cmd::SearchState::default())
        .setup(|app| {
            // 程式一開就在背景載入（或建立）搜尋索引，不必等打開搜尋面板。
            search_cmd::init(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            default_paths,
            list_drives,
            user_places,
            list_dir,
            load_session,
            save_session,
            count_conflicts,
            run_transfer,
            cancel_transfers,
            plan_rename,
            apply_rename,
            fileops_cmd::delete_to_trash,
            fileops_cmd::delete_permanently,
            fileops_cmd::measure_items,
            fileops_cmd::create_folder,
            fileops_cmd::rename_item,
            fileops_cmd::clipboard_write,
            fileops_cmd::clipboard_read,
            fileops_cmd::clipboard_clear_cut,
            fileops_cmd::journal_state,
            fileops_cmd::undo_last,
            fileops_cmd::redo_last,
            open_item,
            reveal_item,
            preview_cmd::preview_item,
            preview_cmd::open_archive_entry,
            preview_cmd::extract_archive,
            compare_cmd::compare_folders,
            compare_cmd::hash_files,
            compare_cmd::cancel_task,
            search_cmd::search_start,
            search_cmd::search_status,
            search_cmd::search_cancel,
            search_cmd::search_query,
            search_cmd::search_record_open,
            search_cmd::folder_size_from_index,
        ])
        .build(tauri::generate_context!())
        .expect("無法啟動 Perry檔案總管")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                // 關閉前把有變更的搜尋索引存檔（平常最多每幾分鐘存一次）。
                app.state::<search_cmd::SearchState>().save_all();
            }
        });
}
