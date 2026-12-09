//! 預覽與壓縮檔相關的指令。讀取都在背景執行緒進行並有大小上限。

use perry_core::{archive, paths, preview};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

type CmdResult<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

/// 從壓縮檔解出來預覽或開啟的暫存資料夾。每次啟動後第一次使用時清掉上次留下的檔案。
fn temp_dir() -> PathBuf {
    static CLEANED: OnceLock<()> = OnceLock::new();
    let dir = preview::temp_root();
    CLEANED.get_or_init(|| {
        let _ = std::fs::remove_dir_all(&dir);
    });
    dir
}

#[tauri::command]
pub async fn preview_item(path: String) -> CmdResult<preview::Preview> {
    blocking(move || preview::preview(&paths::expand_input(&path), &temp_dir()).map_err(|e| e.to_string())).await?
}

/// 開啟壓縮檔內的檔案：先解到暫存資料夾，再用預設程式開啟。
#[tauri::command]
pub async fn open_archive_entry(app: AppHandle, path: String) -> CmdResult<()> {
    let extracted = blocking(move || {
        let location = archive::locate_inside(Path::new(&path)).ok_or("這個項目不在壓縮檔內")?;
        let dir = temp_dir().join(uuid_like());
        archive::extract_file_to(&location, &dir, u64::MAX).map_err(|e| e.to_string())
    })
    .await??;
    app.opener().open_path(paths::to_string(&extracted), None::<&str>).map_err(|e| e.to_string())
}

fn uuid_like() -> String {
    format!(
        "open-{}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    )
}

/// 解壓縮到另一側：在 destination 底下建立以壓縮檔命名的資料夾，回傳資料夾名稱。
#[tauri::command]
pub async fn extract_archive(archive: String, destination: String) -> CmdResult<String> {
    blocking(move || {
        archive::extract_all(Path::new(&archive), Path::new(&destination), &AtomicBool::new(false)).map_err(|e| e.to_string())
    })
    .await?
}

/// 任一路徑位於壓縮檔內時回傳唯讀錯誤（刪除、改名用）。
pub fn reject_inside_archive<S: AsRef<str>>(paths: &[S]) -> CmdResult<()> {
    if paths.iter().any(|p| archive::locate_inside(Path::new(p.as_ref())).is_some()) {
        Err(archive::READ_ONLY.to_string())
    } else {
        Ok(())
    }
}
