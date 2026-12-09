//! 檔名搜尋的指令：背景建立索引並以 `search-status` 事件回報進度，
//! 建立期間的查詢會搜尋已完成的部分。

use perry_core::search::{self, BuildMethod, RootIndex, SearchOptions};
use perry_core::{paths, search::Clock};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};

type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub struct SearchState(Arc<Inner>);

#[derive(Default)]
struct Inner {
    roots: RwLock<Vec<Arc<RootIndex>>>,
    job: Mutex<Job>,
    /// 每次開始建立索引就加一，舊的背景工作看到不同就停下。
    generation: AtomicU64,
}

#[derive(Default)]
struct Job {
    building: bool,
    current: Option<String>,
    pending: Vec<String>,
    scanned: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootInfo {
    path: String,
    entries: usize,
    method: BuildMethod,
    millis: u64,
    memory_mb: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchStatus {
    building: bool,
    /// 正在建立索引的位置。
    current: Option<String>,
    /// 目前位置已掃描的項目數。
    scanned: u64,
    /// 還在排隊的位置。
    pending: Vec<String>,
    /// 已完成的位置。
    roots: Vec<RootInfo>,
    /// 已完成的項目總數。
    total: usize,
}

impl Inner {
    fn status(&self) -> SearchStatus {
        let roots: Vec<RootInfo> = self
            .roots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|r| RootInfo {
                path: r.root().to_string(),
                entries: r.len(),
                method: r.method(),
                millis: r.build_ms(),
                memory_mb: (r.memory_bytes() / 1_048_576) as u64,
            })
            .collect();
        let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        SearchStatus {
            building: job.building,
            current: job.current.clone(),
            scanned: job.scanned.load(Ordering::Relaxed),
            pending: job.pending.clone(),
            total: roots.iter().map(|r| r.entries).sum(),
            roots,
        }
    }

    fn snapshot(&self) -> Vec<Arc<RootIndex>> {
        self.roots.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn emit(app: &AppHandle, inner: &Inner) {
    let _ = app.emit("search-status", inner.status());
}

fn same_root(a: &str, b: &str) -> bool {
    paths::same(std::path::Path::new(a), std::path::Path::new(b))
}

/// 開始（重新）建立索引。`roots` 省略時用預設位置（Windows 是所有本機磁碟）。
/// `add` 為 true 時只加入新的位置，保留其他已建好的索引。
#[tauri::command]
pub fn search_start(app: AppHandle, state: State<'_, SearchState>, roots: Option<Vec<String>>, add: bool) -> SearchStatus {
    let inner = state.0.clone();
    let mut targets: Vec<String> = match roots {
        Some(list) => list.iter().map(|r| paths::to_string(&paths::normalize(&paths::expand_input(r)))).collect(),
        None => search::default_roots().iter().map(|p| paths::to_string(p)).collect(),
    };
    targets.dedup_by(|a, b| same_root(a, b));
    if add {
        // 已經在某個索引底下的位置不必重建。
        let existing = inner.snapshot();
        targets.retain(|t| !existing.iter().any(|r| paths::is_same_or_inside(std::path::Path::new(t), std::path::Path::new(r.root()))));
    }

    let generation = inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut job = inner.job.lock().unwrap_or_else(|e| e.into_inner());
        job.cancel.store(true, Ordering::Relaxed);
        job.cancel = cancel.clone();
        job.building = !targets.is_empty();
        job.current = None;
        job.pending = targets.clone();
        job.scanned = Arc::new(AtomicU64::new(0));
    }
    if targets.is_empty() {
        emit(&app, &inner);
        return inner.status();
    }

    let worker = inner.clone();
    std::thread::spawn(move || build_all(app, worker, generation, cancel, targets, add));
    state.0.status()
}

fn build_all(app: AppHandle, inner: Arc<Inner>, generation: u64, cancel: Arc<AtomicBool>, targets: Vec<String>, add: bool) {
    let alive = || inner.generation.load(Ordering::SeqCst) == generation && !cancel.load(Ordering::Relaxed);
    for target in &targets {
        if !alive() {
            return;
        }
        let scanned = Arc::new(AtomicU64::new(0));
        {
            let mut job = inner.job.lock().unwrap_or_else(|e| e.into_inner());
            job.current = Some(target.clone());
            job.pending.retain(|p| p != target);
            job.scanned = scanned.clone();
        }
        emit(&app, &inner);

        let done = AtomicBool::new(false);
        let index = std::thread::scope(|scope| {
            scope.spawn(|| {
                // 建立期間每 300 毫秒回報一次進度。
                let mut last = Instant::now();
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                    if last.elapsed() >= Duration::from_millis(300) {
                        emit(&app, &inner);
                        last = Instant::now();
                    }
                }
            });
            let index = search::build(&PathBuf::from(target), &scanned, &cancel);
            done.store(true, Ordering::Relaxed);
            index
        });
        if !alive() {
            return;
        }
        let index = Arc::new(index);
        {
            let mut roots = inner.roots.write().unwrap_or_else(|e| e.into_inner());
            roots.retain(|r| !same_root(r.root(), target));
            roots.push(index);
        }
    }
    if !add {
        // 完整重建：移除不在這次清單裡的舊索引。
        let mut roots = inner.roots.write().unwrap_or_else(|e| e.into_inner());
        roots.retain(|r| targets.iter().any(|t| same_root(r.root(), t)));
    }
    {
        let mut job = inner.job.lock().unwrap_or_else(|e| e.into_inner());
        job.building = false;
        job.current = None;
        job.pending.clear();
    }
    emit(&app, &inner);
}

#[tauri::command]
pub fn search_status(state: State<'_, SearchState>) -> SearchStatus {
    state.0.status()
}

#[tauri::command]
pub fn search_cancel(app: AppHandle, state: State<'_, SearchState>) {
    {
        let mut job = state.0.job.lock().unwrap_or_else(|e| e.into_inner());
        job.cancel.store(true, Ordering::Relaxed);
        job.building = false;
        job.current = None;
        job.pending.clear();
    }
    state.0.generation.fetch_add(1, Ordering::SeqCst);
    emit(&app, &state.0);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryOptions {
    limit: Option<usize>,
    #[serde(default)]
    zhuyin: bool,
    scope: Option<String>,
    /// 當地時間與 UTC 的差（分鐘），台灣是 480。
    #[serde(default)]
    utc_offset_minutes: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResponse {
    total: usize,
    hits: Vec<search::Hit>,
    millis: f64,
    /// 已索引的項目數。
    indexed: usize,
    building: bool,
    scope_indexed: bool,
    /// 有項目還沒讀到大小／日期，結果可能不完整。
    incomplete: bool,
    /// 查詢語法有誤時的說明。
    error: Option<String>,
}

#[tauri::command]
pub async fn search_query(state: State<'_, SearchState>, text: String, options: QueryOptions) -> CmdResult<QueryResponse> {
    let inner = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let roots = inner.snapshot();
        let indexed = roots.iter().map(|r| r.len()).sum();
        let building = inner.job.lock().unwrap_or_else(|e| e.into_inner()).building;
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let clock = Clock { now_ms, utc_offset_minutes: options.utc_offset_minutes };
        let scope = options.scope.filter(|s| !s.trim().is_empty());
        let (result, error) = match search::parse(&text, clock) {
            Ok(query) => {
                let opts = SearchOptions {
                    limit: options.limit.unwrap_or(500).min(5000),
                    zhuyin: options.zhuyin,
                    scope,
                    ..Default::default()
                };
                (search::search(&roots, &query, &opts), None)
            }
            Err(e) => (search::SearchResult { scope_indexed: true, ..Default::default() }, Some(e)),
        };
        QueryResponse {
            total: result.total,
            hits: result.hits,
            millis: started.elapsed().as_secs_f64() * 1000.0,
            indexed,
            building,
            scope_indexed: result.scope_indexed,
            incomplete: result.incomplete,
            error,
        }
    })
    .await
    .map_err(|e| e.to_string())
}
