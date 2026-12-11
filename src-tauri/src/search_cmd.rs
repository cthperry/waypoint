//! 檔名搜尋的指令。索引的建立、載入、即時更新與存檔都在 [`perry_core::search::Service`]，
//! 這裡只把狀態以 `search-status` 事件轉給介面。程式啟動時就在背景載入或建立索引。

use perry_core::search::{self, Clock, SearchOptions, SearchStatus, Service};
use perry_core::paths;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

type CmdResult<T> = Result<T, String>;

/// 搜尋服務；在 `setup` 裡建立（需要知道資料夾位置）。
#[derive(Default)]
pub struct SearchState(OnceLock<Arc<Service>>);

impl SearchState {
    fn service(&self) -> CmdResult<&Arc<Service>> {
        self.0.get().ok_or_else(|| "搜尋服務尚未啟動".to_string())
    }

    /// 記下開啟過的項目（常用的排前面）。
    pub fn record_open(&self, path: &str) {
        if let Ok(svc) = self.service() {
            svc.record_open(path);
        }
    }

    /// 關閉程式前把有變更的索引存檔。
    pub fn save_all(&self) {
        if let Ok(svc) = self.service() {
            svc.save_all();
        }
    }
}

/// 程式啟動時呼叫：建立服務並在背景載入上次的索引（沒有就建立）。
pub fn init(app: &AppHandle) {
    let dir = app.path().app_local_data_dir().ok().map(|d| d.join("search"));
    let handle = app.clone();
    let notify: search::service::Notify = Arc::new(move |status| {
        let _ = handle.emit("search-status", status);
    });
    let service = Arc::new(Service::new(dir, notify));
    service.startup(None);
    let _ = app.state::<SearchState>().0.set(service);
}

/// 開始（重新）建立索引。`roots` 省略時用預設位置（Windows 是所有本機磁碟）。
/// `add` 為 true 時只加入新的位置，保留其他已建好的索引。
#[tauri::command]
pub fn search_start(state: State<'_, SearchState>, roots: Option<Vec<String>>, add: bool) -> CmdResult<SearchStatus> {
    let roots = roots.map(|list| list.iter().map(|r| paths::to_string(&paths::normalize(&paths::expand_input(r)))).collect());
    Ok(state.service()?.start(roots, add))
}

#[tauri::command]
pub fn search_status(state: State<'_, SearchState>) -> CmdResult<SearchStatus> {
    Ok(state.service()?.status())
}

#[tauri::command]
pub fn search_cancel(state: State<'_, SearchState>) -> CmdResult<()> {
    state.service()?.cancel();
    Ok(())
}

/// 記下從搜尋結果開啟（或跳到所在資料夾）的項目。
#[tauri::command]
pub fn search_record_open(state: State<'_, SearchState>, path: String) {
    state.record_open(&path);
}

/// 由索引算出資料夾大小（底下所有檔案的總和）；不在索引裡或有檔案大小未知時回傳 null。
#[tauri::command]
pub async fn folder_size_from_index(state: State<'_, SearchState>, path: String) -> CmdResult<Option<u64>> {
    let svc = state.service()?.clone();
    let path = paths::to_string(&paths::normalize(&paths::expand_input(&path)));
    tauri::async_runtime::spawn_blocking(move || svc.folder_size(&path)).await.map_err(|e| e.to_string())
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
    let svc = state.service()?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let clock = Clock { now_ms, utc_offset_minutes: options.utc_offset_minutes };
        let scope = options.scope.filter(|s| !s.trim().is_empty());
        let (result, indexed, building, error) = match search::parse(&text, clock) {
            Ok(query) => {
                let opts = SearchOptions {
                    limit: options.limit.unwrap_or(500).min(5000),
                    zhuyin: options.zhuyin,
                    scope,
                    ..Default::default()
                };
                let (result, indexed, building) = svc.search(&query, opts);
                (result, indexed, building, None)
            }
            Err(e) => {
                let status = svc.status();
                (search::SearchResult { scope_indexed: true, ..Default::default() }, status.total, status.building, Some(e))
            }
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
