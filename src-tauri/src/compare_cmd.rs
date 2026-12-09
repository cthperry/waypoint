//! 資料夾比對與 SHA-256 的指令。都在背景執行緒做，可隨時取消，進度以事件回報（每 100 毫秒最多一次）。

use perry_core::{compare, hash, paths};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

type CmdResult<T> = Result<T, String>;

const EMIT_EVERY: Duration = Duration::from_millis(100);

/// 進行中的比對或雜湊作業，依介面給的編號取消。
#[derive(Default)]
pub struct Tasks(Mutex<HashMap<u64, Arc<AtomicBool>>>);

impl Tasks {
    fn start(&self, id: u64) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(id, flag.clone());
        flag
    }

    fn finish(&self, id: u64) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }

    fn cancel(&self, id: u64) {
        if let Some(flag) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// 跑背景作業：登記取消旗標，結束後一定移除。
async fn run_task<T: Send + 'static>(
    tasks: State<'_, Arc<Tasks>>,
    id: u64,
    work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
) -> CmdResult<T> {
    let tasks = tasks.inner().clone();
    let cancel = tasks.start(id);
    let result = tauri::async_runtime::spawn_blocking(move || work(&cancel)).await.map_err(|e| e.to_string());
    tasks.finish(id);
    result
}

/// 節流：第一次與之後每隔 EMIT_EVERY 才放行。
struct Throttle(Option<Instant>);

impl Throttle {
    fn ready(&mut self) -> bool {
        let now = Instant::now();
        if self.0.is_some_and(|last| now.duration_since(last) < EMIT_EVERY) {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

fn error_text(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::Interrupted {
        "已取消".into()
    } else {
        e.to_string()
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CompareEvent {
    id: u64,
    progress: compare::Progress,
}

#[tauri::command]
pub async fn compare_folders(
    app: AppHandle,
    tasks: State<'_, Arc<Tasks>>,
    id: u64,
    left: String,
    right: String,
    options: compare::Options,
) -> CmdResult<compare::Report> {
    run_task(tasks, id, move |cancel| {
        let mut throttle = Throttle(None);
        compare::compare(
            &paths::expand_input(&left),
            &paths::expand_input(&right),
            &options,
            |progress| {
                if throttle.ready() {
                    let _ = app.emit("compare-progress", CompareEvent { id, progress });
                }
            },
            cancel,
        )
        .map_err(error_text)
    })
    .await?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HashResult {
    path: String,
    name: String,
    hash: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HashEvent {
    id: u64,
    done: u64,
    total: u64,
    current: Option<String>,
}

/// 計算多個檔案的 SHA-256；資料夾或讀不到的檔案回報原因，其他照常計算。取消時回傳錯誤。
#[tauri::command]
pub async fn hash_files(app: AppHandle, tasks: State<'_, Arc<Tasks>>, id: u64, paths: Vec<String>) -> CmdResult<Vec<HashResult>> {
    run_task(tasks, id, move |cancel| {
        let total: u64 = paths.iter().filter_map(|p| fs::metadata(p).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
        let mut done = 0u64;
        let mut throttle = Throttle(None);
        let mut results = Vec::with_capacity(paths.len());
        for path in paths {
            let name = paths::display_name(Path::new(&path));
            let mut result = HashResult { path: path.clone(), name: name.clone(), hash: None, error: None };
            if Path::new(&path).is_dir() {
                result.error = Some("資料夾無法計算雜湊".into());
                results.push(result);
                continue;
            }
            let hashed = hash::sha256_file(Path::new(&path), cancel, |n| {
                done += n;
                if throttle.ready() {
                    let _ = app.emit("hash-progress", HashEvent { id, done, total, current: Some(name.clone()) });
                }
            });
            match hashed {
                Ok(h) => result.hash = Some(h),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Err("已取消".to_string()),
                Err(e) => result.error = Some(e.to_string()),
            }
            results.push(result);
        }
        Ok(results)
    })
    .await?
}

#[tauri::command]
pub fn cancel_task(tasks: State<'_, Arc<Tasks>>, id: u64) {
    tasks.cancel(id);
}
