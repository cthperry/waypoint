//! 搜尋服務：管理所有位置的索引。
//!
//! - 啟動時先載入存檔（馬上可以搜尋），再在背景更新：MFT 索引從存檔記下的日誌位置接著讀，
//!   逐一列舉的索引在背景重新掃描一次，完成後替換。
//! - 之後即時套用變更：NTFS 用變更日誌（[`super::usn`]，阻塞式等待新記錄），其他用資料夾監看（[`super::watch`]）。
//! - 有變更的索引最多每 [`SAVE_INTERVAL`] 存一次檔（累積夠多變更或超過 [`SAVE_MAX_AGE`] 才存，
//!   免得忙碌的磁碟每幾分鐘就重寫一次上百 MB；沒存到的變更下次啟動會由日誌或重新掃描補上），
//!   關閉程式時再存一次（[`Service::save_all`]）。
//! - 記錄開啟過的項目（[`super::frecency`]），查詢時常用的排前面。
//!
//! 建立與重新掃描排在同一個背景佇列依序執行（不同時掃好幾個磁碟）；每個位置另有一個負責即時更新的執行緒，
//! 它是唯一會改動那個索引結構的地方（重新掃描完成時的替換除外，替換時會把掃描期間的變更再套用一次）。

use super::engine::{search, SearchOptions, SearchResult};
use super::frecency::Frecency;
use super::index::{now_ms, BuildMethod, RootIndex};
use super::query::Query;
use super::store;
use super::usn::ApplyStats;
use super::watch::{self, Aliases, FsChange, TreeWatcher};
use crate::paths;
use serde::Serialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::{Duration, Instant};

/// 狀態改變時呼叫（介面據此更新）。
pub type Notify = Arc<dyn Fn(SearchStatus) + Send + Sync>;

/// 有變更的索引兩次存檔至少間隔多久。
pub const SAVE_INTERVAL: Duration = Duration::from_secs(180);
/// 累積這麼多筆變更才在執行中存檔……
pub const SAVE_MIN_CHANGES: u64 = 20_000;
/// ……或是距離上次存檔超過這麼久。
pub const SAVE_MAX_AGE: Duration = Duration::from_secs(3600);
/// 因事件遺失而整個重新掃描，兩次至少間隔多久。
const RESCAN_INTERVAL: Duration = Duration::from_secs(600);
/// 拿著寫入鎖一次最多套用幾筆變更，之後放開讓查詢進來。
const CHUNK: usize = 2000;
/// 即時更新的通知最多每秒一次。
const NOTIFY_INTERVAL: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

fn same_root(a: &str, b: &str) -> bool {
    paths::same(Path::new(a), Path::new(b))
}

/// 即時更新的方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveKind {
    /// NTFS 變更日誌。
    Journal,
    /// 資料夾監看。
    Watch,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootInfo {
    pub path: String,
    pub entries: usize,
    pub method: BuildMethod,
    /// 完整掃描花了多久（毫秒）。
    pub millis: u64,
    pub memory_mb: u64,
    /// 完整掃描完成的時間（Unix 毫秒）。
    pub built_at: i64,
    /// 這次啟動是從存檔載入、還沒重新掃描過。
    pub loaded: bool,
    /// 即時更新的方式；None 表示沒有即時更新。
    pub live: Option<LiveKind>,
    /// 正在背景重新掃描。
    pub refreshing: bool,
    /// 重新掃描已掃到的項目數。
    pub scanned: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchStatus {
    /// 正在建立（還沒有存檔可用的）索引，或正在載入存檔。
    pub building: bool,
    /// 正在載入存檔。
    pub loading: bool,
    /// 正在建立索引的位置。
    pub current: Option<String>,
    /// 目前位置已掃描的項目數。
    pub scanned: u64,
    /// 還在排隊的位置。
    pub pending: Vec<String>,
    /// 已可搜尋的位置。
    pub roots: Vec<RootInfo>,
    /// 已可搜尋的項目總數。
    pub total: usize,
    /// 即時更新套用過幾批變更（變了就該重新查詢）。
    pub changes: u64,
}

/// 一個位置的索引與它的即時更新狀態。
struct LiveRoot {
    path: String,
    index: RwLock<RootIndex>,
    loaded: AtomicBool,
    live: Mutex<Option<LiveKind>>,
    refreshing: AtomicBool,
    scanned: Arc<AtomicU64>,
    dirty: AtomicBool,
    /// 上次存檔後套用的變更筆數。
    unsaved: AtomicU64,
    last_saved: Mutex<Instant>,
    stop: Arc<AtomicBool>,
    #[cfg(windows)]
    stop_signal: Option<super::usn::StopSignal>,
    /// 重新掃描期間收到的監看變更，替換索引後要再套用一次。
    replay: Mutex<Option<Vec<FsChange>>>,
    last_rescan: Mutex<Option<Instant>>,
}

impl LiveRoot {
    fn new(index: RootIndex, loaded: bool) -> Arc<Self> {
        Arc::new(Self {
            path: index.root().to_string(),
            index: RwLock::new(index),
            loaded: AtomicBool::new(loaded),
            live: Mutex::new(None),
            refreshing: AtomicBool::new(false),
            scanned: Arc::new(AtomicU64::new(0)),
            dirty: AtomicBool::new(false),
            unsaved: AtomicU64::new(0),
            last_saved: Mutex::new(Instant::now()),
            stop: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            stop_signal: super::usn::StopSignal::new().ok(),
            replay: Mutex::new(None),
            last_rescan: Mutex::new(None),
        })
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// 停止即時更新（換成新的索引或不再索引這個位置）。
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        if let Some(s) = &self.stop_signal {
            s.stop();
        }
    }

    fn info(&self) -> RootInfo {
        let idx = read(&self.index);
        RootInfo {
            path: self.path.clone(),
            entries: idx.live_len(),
            method: idx.method(),
            millis: idx.build_ms(),
            memory_mb: (idx.memory_bytes() / 1_048_576) as u64,
            built_at: idx.built_at(),
            loaded: self.loaded.load(Ordering::Relaxed),
            live: *lock(&self.live),
            refreshing: self.refreshing.load(Ordering::Relaxed),
            scanned: self.scanned.load(Ordering::Relaxed),
        }
    }
}

enum Task {
    /// 完整建立一個位置的索引。
    Build(String),
    /// 背景重新掃描已載入的索引，完成後替換。
    Refresh(Arc<LiveRoot>),
    /// 移除不在清單裡的位置（完整重建之後）。
    Prune(Vec<String>),
}

#[derive(Default)]
struct Job {
    /// 背景佇列的執行緒正在跑。
    running: bool,
    queue: VecDeque<(u64, Task)>,
    building: bool,
    loading: bool,
    current: Option<String>,
    scanned: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

struct Shared {
    /// 存檔的資料夾；None 表示不存檔。
    dir: Option<PathBuf>,
    roots: RwLock<Vec<Arc<LiveRoot>>>,
    job: Mutex<Job>,
    /// 每次重新開始（或取消）就加一，舊的工作看到不同就不再執行。
    generation: AtomicU64,
    changes: AtomicU64,
    notified_changes: AtomicU64,
    last_notify: Mutex<Option<Instant>>,
    frecency: Mutex<Frecency>,
    notify: Notify,
    save_interval: Duration,
}

/// 整台電腦檔名搜尋的服務。
pub struct Service {
    shared: Arc<Shared>,
}

impl Service {
    /// `dir` 是存放索引檔的資料夾（例如 `<app_local_data_dir>/search`）；None 表示不存檔。
    pub fn new(dir: Option<PathBuf>, notify: Notify) -> Self {
        Self::with_save_interval(dir, notify, SAVE_INTERVAL)
    }

    pub fn with_save_interval(dir: Option<PathBuf>, notify: Notify, save_interval: Duration) -> Self {
        let frecency = dir.as_ref().map(|d| Frecency::load(&d.join("frecency.json"))).unwrap_or_default();
        let shared = Arc::new(Shared {
            dir,
            roots: RwLock::new(Vec::new()),
            job: Mutex::new(Job::default()),
            generation: AtomicU64::new(0),
            changes: AtomicU64::new(0),
            notified_changes: AtomicU64::new(0),
            last_notify: Mutex::new(None),
            frecency: Mutex::new(frecency),
            notify,
            save_interval,
        });
        let weak = Arc::downgrade(&shared);
        let _ = std::thread::Builder::new().name("perry-index-saver".into()).spawn(move || saver(weak));
        Self { shared }
    }

    /// 程式啟動時呼叫：載入上次的索引（沒有就用 `fallback`，再沒有就用預設位置），
    /// 載入的馬上可以搜尋，之後在背景更新；沒有存檔的位置排進佇列完整建立。
    pub fn startup(&self, fallback: Option<Vec<String>>) {
        let shared = self.shared.clone();
        {
            let mut job = lock(&shared.job);
            job.loading = true;
            job.building = true;
        }
        let _ = std::thread::Builder::new().name("perry-index-load".into()).spawn(move || {
            let targets = shared
                .read_manifest()
                .or(fallback)
                .unwrap_or_else(|| super::default_roots().iter().map(|p| paths::to_string(p)).collect());
            let generation = shared.generation.load(Ordering::SeqCst);
            let mut tasks = Vec::new();
            for target in targets {
                match shared.load(&target) {
                    Some(idx) => {
                        let root = LiveRoot::new(idx, true);
                        shared.replace_root(root.clone());
                        shared.ping(true);
                        if let Some(task) = start_live(&shared, &root, None, true) {
                            tasks.push(task);
                        }
                    }
                    None => tasks.push(Task::Build(target)),
                }
            }
            {
                let mut job = lock(&shared.job);
                job.loading = false;
                job.building = job.running;
            }
            if shared.generation.load(Ordering::SeqCst) == generation {
                shared.enqueue(generation, tasks);
            }
            shared.ping(true);
        });
    }

    /// 重新建立索引。`roots` 省略時用預設位置；`add` 為 true 時只加入新的位置（已在某個索引底下的略過），
    /// 否則完整重建並移除不在清單裡的位置。
    pub fn start(&self, roots: Option<Vec<String>>, add: bool) -> SearchStatus {
        let shared = &self.shared;
        let mut targets: Vec<String> =
            roots.unwrap_or_else(|| super::default_roots().iter().map(|p| paths::to_string(p)).collect());
        targets.dedup_by(|a, b| same_root(a, b));
        if add {
            // 只加入新位置：不打斷進行中的工作，已在某個索引底下的位置略過。
            let existing = shared.snapshot();
            targets.retain(|t| !existing.iter().any(|r| paths::is_same_or_inside(Path::new(t), Path::new(&r.path))));
            let generation = shared.generation.load(Ordering::SeqCst);
            shared.enqueue(generation, targets.into_iter().map(Task::Build).collect());
            shared.ping(true);
            return shared.status();
        }
        let generation = shared.cancel_jobs();
        let mut tasks: Vec<Task> = targets.iter().cloned().map(Task::Build).collect();
        tasks.push(Task::Prune(targets));
        shared.enqueue(generation, tasks);
        shared.ping(true);
        shared.status()
    }

    /// 停止建立索引（已完成的位置保留，即時更新繼續）。
    pub fn cancel(&self) {
        self.shared.cancel_jobs();
        self.shared.ping(true);
    }

    pub fn status(&self) -> SearchStatus {
        self.shared.status()
    }

    /// 在所有已完成的索引裡搜尋，常用項目排前面。回傳結果、已索引項目數、是否還在建立。
    pub fn search(&self, query: &Query, mut opts: SearchOptions) -> (SearchResult, usize, bool) {
        if opts.boost.is_empty() {
            opts.boost = lock(&self.shared.frecency).boosts(now_ms());
        }
        let roots = self.shared.snapshot();
        let guards: Vec<_> = roots.iter().map(|r| read(&r.index)).collect();
        let indexed = guards.iter().map(|g| g.live_len()).sum();
        let building = lock(&self.shared.job).building;
        (search(&guards, query, &opts), indexed, building)
    }

    /// 記下開啟過的項目（搜尋結果或從程式裡開啟的檔案）。
    pub fn record_open(&self, path: &str) {
        let mut f = lock(&self.shared.frecency);
        f.record(path, now_ms());
        if let Some(dir) = &self.shared.dir {
            let _ = f.save(&dir.join("frecency.json"));
        }
    }

    /// 由索引算出資料夾大小（底下所有檔案的總和）。不在任何索引裡、或有檔案大小未知時回傳 None。
    pub fn folder_size(&self, path: &str) -> Option<u64> {
        let mut roots = self.shared.snapshot();
        // 最深的根目錄優先（例如另外加入的資料夾在磁碟根目錄底下）。
        roots.sort_by_key(|r| std::cmp::Reverse(r.path.len()));
        for root in roots {
            let idx = read(&root.index);
            match idx.locate(path) {
                Some(None) => return idx.subtree_size(None),
                Some(Some(id)) if idx.is_dir(id) => return idx.subtree_size(Some(id)),
                Some(Some(id)) => return idx.known_meta(id).and_then(|m| m.0),
                None => continue,
            }
        }
        None
    }

    /// 把有變更的索引與常用項目存檔（關閉程式時呼叫）。
    pub fn save_all(&self) {
        for root in self.shared.snapshot() {
            if root.dirty.load(Ordering::Relaxed) {
                let _ = self.shared.save_root(&root);
            }
        }
        if let Some(dir) = &self.shared.dir {
            let _ = lock(&self.shared.frecency).save(&dir.join("frecency.json"));
        }
    }

    /// 停止所有背景工作與即時更新。
    pub fn shutdown(&self) {
        self.shared.cancel_jobs();
        for root in self.shared.snapshot() {
            root.stop();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Shared {
    fn snapshot(&self) -> Vec<Arc<LiveRoot>> {
        read(&self.roots).clone()
    }

    fn status(&self) -> SearchStatus {
        let roots: Vec<RootInfo> = self.snapshot().iter().map(|r| r.info()).collect();
        let job = lock(&self.job);
        SearchStatus {
            building: job.building || job.loading,
            loading: job.loading,
            current: job.current.clone(),
            scanned: job.scanned.load(Ordering::Relaxed),
            pending: job
                .queue
                .iter()
                .filter_map(|(_, t)| match t {
                    Task::Build(p) => Some(p.clone()),
                    _ => None,
                })
                .collect(),
            total: roots.iter().map(|r| r.entries).sum(),
            roots,
            changes: self.changes.load(Ordering::Relaxed),
        }
    }

    /// 通知介面；`force` 為 false 時最多每秒一次（漏掉的由存檔執行緒補發）。
    fn ping(&self, force: bool) {
        {
            let mut last = lock(&self.last_notify);
            if !force && last.is_some_and(|t| t.elapsed() < NOTIFY_INTERVAL) {
                return;
            }
            *last = Some(Instant::now());
        }
        self.notified_changes.store(self.changes.load(Ordering::Relaxed), Ordering::Relaxed);
        (self.notify)(self.status());
    }

    /// 即時更新套用了一批變更。
    fn changed(&self, root: &LiveRoot, stats: &ApplyStats) {
        root.dirty.store(true, Ordering::Relaxed);
        let n = stats.added + stats.removed + stats.moved + stats.touched;
        root.unsaved.fetch_add(n as u64, Ordering::Relaxed);
        self.changes.fetch_add(1, Ordering::Relaxed);
        self.ping(false);
    }

    /// 程式自己的資料夾（存索引、工作階段的地方）：這裡的變更不算，免得存檔又觸發存檔。
    fn quiet(&self) -> Option<&Path> {
        self.dir.as_deref().map(|d| d.parent().unwrap_or(d))
    }

    fn index_path(&self, root: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(store::file_name(root)))
    }

    /// 載入存檔；沒有、損壞或版本不同都回傳 None（之後重建）。
    fn load(&self, root: &str) -> Option<RootIndex> {
        let path = self.index_path(root)?;
        let idx = store::load(&path).ok()?;
        if !same_root(idx.root(), root) {
            return None;
        }
        let mut idx = idx;
        if idx.should_compact() {
            idx = idx.compacted();
        }
        Some(idx)
    }

    fn save_root(&self, root: &LiveRoot) -> std::io::Result<()> {
        let Some(path) = self.index_path(&root.path) else { return Ok(()) };
        let idx = read(&root.index);
        root.dirty.store(false, Ordering::Relaxed);
        let unsaved = root.unsaved.swap(0, Ordering::Relaxed);
        let result = store::save(&idx, &path);
        if result.is_err() {
            root.dirty.store(true, Ordering::Relaxed);
            root.unsaved.fetch_add(unsaved, Ordering::Relaxed);
        }
        *lock(&root.last_saved) = Instant::now();
        result
    }

    fn read_manifest(&self) -> Option<Vec<String>> {
        let bytes = std::fs::read(self.dir.as_ref()?.join("roots.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn write_manifest(&self) {
        let Some(dir) = &self.dir else { return };
        let list: Vec<String> = self.snapshot().iter().map(|r| r.path.clone()).collect();
        let _ = std::fs::create_dir_all(dir);
        let tmp = dir.join("roots.json.tmp");
        if std::fs::write(&tmp, serde_json::to_vec(&list).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("roots.json"));
        }
    }

    /// 放進新的索引，取代同一個位置的舊索引（舊的停止即時更新）。
    fn replace_root(&self, root: Arc<LiveRoot>) {
        let mut roots = write(&self.roots);
        if let Some(old) = roots.iter_mut().find(|r| same_root(&r.path, &root.path)) {
            old.stop();
            *old = root;
        } else {
            roots.push(root);
        }
    }

    /// 取消排隊與進行中的工作，回傳新的世代編號。
    fn cancel_jobs(&self) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut job = lock(&self.job);
        job.cancel.store(true, Ordering::Relaxed);
        job.cancel = Arc::new(AtomicBool::new(false));
        job.queue.clear();
        job.building = false;
        job.current = None;
        for root in self.snapshot() {
            root.refreshing.store(false, Ordering::Relaxed);
        }
        generation
    }

    fn enqueue(self: &Arc<Self>, generation: u64, tasks: Vec<Task>) {
        if tasks.is_empty() {
            return;
        }
        let mut job = lock(&self.job);
        job.queue.extend(tasks.into_iter().map(|t| (generation, t)));
        job.building |= job.queue.iter().any(|(_, t)| matches!(t, Task::Build(_)));
        if !job.running {
            job.running = true;
            let shared = self.clone();
            let _ = std::thread::Builder::new().name("perry-index-job".into()).spawn(move || worker(shared));
        }
    }

    /// 排一次重新掃描（事件遺失時），同一個位置有間隔限制。
    fn request_rescan(self: &Arc<Self>, root: &Arc<LiveRoot>) {
        {
            let mut last = lock(&root.last_rescan);
            if last.is_some_and(|t| t.elapsed() < RESCAN_INTERVAL) || root.refreshing.load(Ordering::Relaxed) {
                return;
            }
            *last = Some(Instant::now());
        }
        self.enqueue(self.generation.load(Ordering::SeqCst), vec![Task::Refresh(root.clone())]);
    }
}

/// 背景佇列：依序執行建立與重新掃描。
fn worker(shared: Arc<Shared>) {
    loop {
        let (task, cancel, scanned) = {
            let mut job = lock(&shared.job);
            let current_gen = shared.generation.load(Ordering::SeqCst);
            // 舊世代的工作直接丟掉。
            while job.queue.front().is_some_and(|(g, _)| *g != current_gen) {
                job.queue.pop_front();
            }
            let Some((_, task)) = job.queue.pop_front() else {
                job.running = false;
                job.building = job.loading;
                job.current = None;
                drop(job);
                shared.ping(true);
                return;
            };
            job.scanned = Arc::new(AtomicU64::new(0));
            match &task {
                Task::Build(target) => {
                    job.building = true;
                    job.current = Some(target.clone());
                }
                _ => {
                    job.building = job.loading || job.queue.iter().any(|(_, t)| matches!(t, Task::Build(_)));
                    job.current = None;
                }
            }
            (task, job.cancel.clone(), job.scanned.clone())
        };
        shared.ping(true);
        match task {
            Task::Build(target) => build_root(&shared, &target, &scanned, &cancel),
            Task::Refresh(root) => refresh_root(&shared, &root, &cancel),
            Task::Prune(targets) => {
                let removed: Vec<Arc<LiveRoot>> = {
                    let mut roots = write(&shared.roots);
                    let (keep, drop): (Vec<_>, Vec<_>) =
                        roots.drain(..).partition(|r| targets.iter().any(|t| same_root(&r.path, t)));
                    *roots = keep;
                    drop
                };
                for r in removed {
                    r.stop();
                    if let Some(p) = shared.index_path(&r.path) {
                        let _ = std::fs::remove_file(p);
                    }
                }
                shared.write_manifest();
            }
        }
    }
}

/// 完整建立一個位置的索引，存檔並開始即時更新。
fn build_root(shared: &Arc<Shared>, target: &str, scanned: &Arc<AtomicU64>, cancel: &Arc<AtomicBool>) {
    // 先開始監看再掃描，掃描期間的變更才不會漏掉（之後再核對一次）。
    let watcher = TreeWatcher::start(Path::new(target)).ok();
    let progress = {
        let shared = shared.clone();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(300));
                shared.ping(false);
            }
        });
        (done, handle)
    };
    let idx = super::build(Path::new(target), scanned, cancel);
    progress.0.store(true, Ordering::Relaxed);
    let _ = progress.1.join();
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let method = idx.method();
    let root = LiveRoot::new(idx, false);
    shared.replace_root(root.clone());
    let _ = shared.save_root(&root);
    shared.write_manifest();
    start_live(shared, &root, if method == BuildMethod::Walk { watcher } else { None }, false);
    shared.ping(true);
}

/// 背景重新掃描（逐一列舉），完成後替換索引並把掃描期間的變更再套用一次。
fn refresh_root(shared: &Arc<Shared>, root: &Arc<LiveRoot>, cancel: &Arc<AtomicBool>) {
    if root.stopped() {
        return;
    }
    root.scanned.store(0, Ordering::Relaxed);
    root.refreshing.store(true, Ordering::Relaxed);
    *lock(&root.replay) = Some(Vec::new());
    shared.ping(true);
    let started = Instant::now();
    let mut idx = super::walk::walk(Path::new(&root.path), &root.scanned, cancel);
    idx.set_build_ms(started.elapsed().as_millis() as u64);
    if cancel.load(Ordering::Relaxed) || root.stopped() {
        *lock(&root.replay) = None;
        root.refreshing.store(false, Ordering::Relaxed);
        shared.ping(true);
        return;
    }
    let old = {
        let mut guard = write(&root.index);
        let replay = lock(&root.replay).take().unwrap_or_default();
        watch::apply(&mut idx, &replay, shared.quiet(), &mut Aliases::default());
        std::mem::replace(&mut *guard, idx)
    };
    drop(old);
    root.loaded.store(false, Ordering::Relaxed);
    root.refreshing.store(false, Ordering::Relaxed);
    let _ = shared.save_root(root);
    shared.changes.fetch_add(1, Ordering::Relaxed);
    shared.ping(true);
}

/// 開始即時更新；需要背景重新掃描時回傳要排進佇列的工作。
fn start_live(shared: &Arc<Shared>, root: &Arc<LiveRoot>, watcher: Option<TreeWatcher>, loaded: bool) -> Option<Task> {
    #[cfg(windows)]
    {
        let idx = read(&root.index);
        if idx.method() == BuildMethod::Mft && idx.journal().is_some() {
            drop(idx);
            let (shared, root) = (shared.clone(), root.clone());
            let _ = std::thread::Builder::new()
                .name("perry-index-usn".into())
                .spawn(move || journal::run(shared, root));
            return None;
        }
    }
    let watcher = watcher.or_else(|| TreeWatcher::start(Path::new(&root.path)).ok());
    if let Some(w) = watcher {
        *lock(&root.live) = Some(LiveKind::Watch);
        let (shared, root) = (shared.clone(), root.clone());
        let _ = std::thread::Builder::new().name("perry-index-watch".into()).spawn(move || run_watch(shared, root, w));
    }
    loaded.then(|| Task::Refresh(root.clone()))
}

/// 資料夾監看的即時更新迴圈。
fn run_watch(shared: Arc<Shared>, root: Arc<LiveRoot>, watcher: TreeWatcher) {
    let mut aliases = Aliases::default();
    while !root.stopped() {
        // 最多等一秒（看看是否該停止），有事件後再收集 300 毫秒內的事件一起處理。
        let Some(batch) = watcher.next_batch(Duration::from_secs(1), Duration::from_millis(300), 50_000) else { break };
        if batch.is_empty() || root.stopped() {
            continue;
        }
        let mut stats = ApplyStats::default();
        let mut rescan = false;
        for chunk in batch.chunks(CHUNK) {
            let mut idx = write(&root.index);
            let (s, r) = watch::apply(&mut idx, chunk, shared.quiet(), &mut aliases);
            if let Some(replay) = lock(&root.replay).as_mut() {
                replay.extend_from_slice(chunk);
            }
            if idx.should_compact() {
                let compacted = idx.compacted();
                *idx = compacted;
            }
            stats.merge(s);
            rescan |= r;
        }
        if stats.changed() {
            shared.changed(&root, &stats);
        }
        if rescan {
            shared.request_rescan(&root);
        }
    }
    *lock(&root.live) = None;
}

/// 存檔執行緒：定時存有變更的索引，順便補發被節流掉的通知。
fn saver(weak: Weak<Shared>) {
    let mut last_check = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some(shared) = weak.upgrade() else { return };
        if shared.changes.load(Ordering::Relaxed) != shared.notified_changes.load(Ordering::Relaxed) {
            shared.ping(true);
        }
        let check_every = (shared.save_interval / 6).clamp(Duration::from_millis(100), Duration::from_secs(30));
        if last_check.elapsed() < check_every {
            continue;
        }
        last_check = Instant::now();
        for root in shared.snapshot() {
            let age = lock(&root.last_saved).elapsed();
            let enough = root.unsaved.load(Ordering::Relaxed) >= SAVE_MIN_CHANGES || age >= SAVE_MAX_AGE;
            if root.dirty.load(Ordering::Relaxed) && age >= shared.save_interval && enough {
                let _ = shared.save_root(&root);
            }
        }
    }
}

#[cfg(windows)]
mod journal {
    //! NTFS 變更日誌的即時更新（只在 Windows、系統管理員權限下）。

    use super::*;
    use crate::search::usn::{self, Volume};

    /// 拿不到日誌（沒有權限之類）時改用資料夾監看，並排一次重新掃描。
    fn fallback(shared: Arc<Shared>, root: Arc<LiveRoot>) {
        match TreeWatcher::start(Path::new(&root.path)) {
            Ok(w) => {
                *lock(&root.live) = Some(LiveKind::Watch);
                shared.request_rescan(&root);
                run_watch(shared, root, w);
            }
            Err(_) => {
                *lock(&root.live) = None;
                shared.request_rescan(&root);
            }
        }
    }

    /// 套用一批記錄並記下讀到的位置。
    fn apply(shared: &Shared, root: &LiveRoot, changes: &[usn::UsnChange], next_usn: i64) {
        let quiet = shared.quiet().map(|d| d.to_string_lossy().into_owned());
        let mut stats = ApplyStats::default();
        for chunk in changes.chunks(CHUNK) {
            let mut idx = write(&root.index);
            stats.merge(usn::apply(&mut idx, chunk, quiet.as_deref()));
            if idx.should_compact() {
                let compacted = idx.compacted();
                *idx = compacted;
            }
        }
        {
            let mut idx = write(&root.index);
            let mut j = idx.journal().unwrap_or_default();
            j.next_usn = next_usn;
            idx.set_journal(Some(j));
        }
        if stats.changed() {
            shared.changed(root, &stats);
        }
    }

    pub(super) fn run(shared: Arc<Shared>, root: Arc<LiveRoot>) {
        let letter = root.path.chars().next().unwrap_or('C');
        let Some(signal) = root.stop_signal.as_ref() else { return fallback(shared, root) };
        let Ok(volume) = Volume::open(letter) else { return fallback(shared, root) };
        let mut buf = vec![0u8; 1 << 20];
        'resume: loop {
            if root.stopped() {
                return;
            }
            let Ok(journal) = volume.query() else { return fallback(shared, root) };
            let saved = read(&root.index).journal();
            let resumable = saved.is_some_and(|s| {
                usn::can_resume(&s, volume.serial, journal.journal_id, journal.first_usn, journal.next_usn)
            });
            if !resumable {
                // 日誌換過或記下的位置已被覆蓋：重新讀 MFT。
                root.scanned.store(0, Ordering::Relaxed);
                root.refreshing.store(true, Ordering::Relaxed);
                shared.ping(true);
                let started = Instant::now();
                let built = crate::search::mft::build(Path::new(&root.path), &root.scanned, &root.stop);
                root.refreshing.store(false, Ordering::Relaxed);
                match built {
                    Ok(mut idx) if idx.journal().is_some() => {
                        idx.set_build_ms(started.elapsed().as_millis() as u64);
                        *write(&root.index) = idx;
                        root.loaded.store(false, Ordering::Relaxed);
                        let _ = shared.save_root(&root);
                        shared.changes.fetch_add(1, Ordering::Relaxed);
                        shared.ping(true);
                        continue 'resume;
                    }
                    _ => return fallback(shared, root),
                }
            }
            let journal_id = journal.journal_id;
            let mut pos = saved.map_or(journal.next_usn, |s| s.next_usn);
            *lock(&root.live) = Some(LiveKind::Journal);
            shared.ping(true);
            loop {
                if root.stopped() {
                    return;
                }
                let mut changes = Vec::new();
                // 阻塞式等待：沒有新記錄時停在這裡，直到有記錄或要停止。
                match volume.read(journal_id, pos, true, signal, &mut buf, &mut changes) {
                    Ok(None) => return,
                    Ok(Some(next)) => pos = next,
                    Err(e) if usn::needs_rebuild(&e) => {
                        write(&root.index).set_journal(None);
                        continue 'resume;
                    }
                    Err(_) => {
                        std::thread::sleep(Duration::from_secs(5));
                        continue;
                    }
                }
                // 已經在日誌裡的記錄一次讀完（不等待）。
                while changes.len() < 200_000 {
                    match volume.read(journal_id, pos, false, signal, &mut buf, &mut changes) {
                        Ok(Some(next)) if next != pos => pos = next,
                        Ok(None) => return,
                        _ => break,
                    }
                }
                apply(&shared, &root, &changes, pos);
                // 讓連續的變更累積一下再處理（下一次讀取仍是阻塞式等待，不是輪詢）。
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::query::{parse, Clock};
    use super::*;
    use std::fs;

    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("等太久：{what}");
    }

    fn names(svc: &Service, q: &str) -> Vec<String> {
        let clock = Clock { now_ms: now_ms(), utc_offset_minutes: 480 };
        svc.search(&parse(q, clock).unwrap(), SearchOptions::default()).0.hits.into_iter().map(|h| h.name).collect()
    }

    fn idle(svc: &Service) -> bool {
        let s = svc.status();
        !s.building && s.roots.iter().all(|r| !r.refreshing)
    }

    #[test]
    fn builds_saves_loads_and_stays_live() {
        let data = tempfile::tempdir().unwrap();
        let tree = tempfile::tempdir().unwrap();
        let root = tree.path().canonicalize().unwrap();
        let root_s = paths::to_string(&root);
        fs::create_dir_all(root.join("專案/src")).unwrap();
        fs::write(root.join("專案/src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("專案/README.md"), "hello").unwrap();
        let dir = data.path().join("search");
        let silent: Notify = Arc::new(|_| {});

        // 第一次：沒有存檔，完整建立並存檔。
        let svc = Service::new(Some(dir.clone()), silent.clone());
        svc.startup(Some(vec![root_s.clone()]));
        wait_until("建立索引", || idle(&svc) && svc.status().roots.len() == 1);
        let info = svc.status().roots[0].clone();
        assert!(!info.loaded);
        assert_eq!(info.entries, 4);
        assert!(info.built_at > 0);
        assert!(dir.join(store::file_name(&root_s)).exists(), "建立完馬上存檔");
        assert_eq!(names(&svc, "za"), vec!["專案"], "拼音首字");

        // 即時更新：新增的檔案不必重建就找得到。
        fs::write(root.join("專案/src/新功能.rs"), "x").unwrap();
        wait_until("監看到新檔案", || names(&svc, "xgn") == vec!["新功能.rs"]);
        assert!(svc.status().changes > 0);
        assert_eq!(svc.folder_size(&paths::to_string(&root.join("專案/src"))), Some(13));
        assert_eq!(svc.folder_size(&paths::to_string(&root.join("專案"))), Some(18));
        assert_eq!(svc.folder_size("/somewhere/else"), None);

        // 常用項目排前面，並且存檔。
        let feature = paths::to_string(&root.join("專案/src/新功能.rs"));
        svc.record_open(&feature);
        svc.save_all();
        drop(svc);

        // 關閉期間的變更。
        fs::remove_file(root.join("專案/README.md")).unwrap();
        fs::write(root.join("closed.txt"), "c").unwrap();

        // 第二次：先載入存檔（馬上可以搜尋），背景重新掃描後反映關閉期間的變更。
        let svc = Service::new(Some(dir.clone()), silent);
        svc.startup(None);
        wait_until("載入存檔", || svc.status().roots.len() == 1);
        let first = svc.status().roots[0].clone();
        assert!(first.loaded || !first.refreshing, "一開始是載入的索引");
        wait_until("背景重新掃描", || idle(&svc) && !svc.status().roots[0].loaded);
        assert_eq!(names(&svc, "closed"), vec!["closed.txt"]);
        assert!(names(&svc, "readme").is_empty());
        assert_eq!(names(&svc, "xgn"), vec!["新功能.rs"]);
        let clock = Clock { now_ms: now_ms(), utc_offset_minutes: 480 };
        // 沒開過時 main.rs（名稱較短）在前；新功能.rs 開過，排到前面。
        let hits = svc.search(&parse("rs", clock).unwrap(), SearchOptions::default()).0.hits;
        assert_eq!(hits[0].path, feature, "開過的檔案排在同一等級的前面");
        let plain = SearchOptions { boost: vec![(String::new(), 0)], ..Default::default() };
        assert_eq!(svc.search(&parse("rs", clock).unwrap(), plain).0.hits[0].name, "main.rs");

        // 重新掃描後仍會即時更新。
        fs::write(root.join("after.txt"), "a").unwrap();
        wait_until("重新掃描後的監看", || names(&svc, "after") == vec!["after.txt"]);
    }

    #[test]
    fn corrupt_saved_index_is_rebuilt() {
        let data = tempfile::tempdir().unwrap();
        let tree = tempfile::tempdir().unwrap();
        let root_s = paths::to_string(&tree.path().canonicalize().unwrap());
        fs::write(tree.path().join("a.txt"), "a").unwrap();
        let dir = data.path().join("search");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(store::file_name(&root_s)), b"PRYIDX\r\ngarbage garbage garbage").unwrap();
        fs::write(dir.join("roots.json"), serde_json::to_vec(&vec![root_s.clone()]).unwrap()).unwrap();
        let svc = Service::new(Some(dir.clone()), Arc::new(|_| {}));
        svc.startup(None);
        wait_until("重建", || idle(&svc) && svc.status().roots.len() == 1);
        assert!(!svc.status().roots[0].loaded);
        assert_eq!(names(&svc, "a.txt"), vec!["a.txt"]);
        assert!(store::load(&dir.join(store::file_name(&root_s))).is_ok(), "重建後存回去");
    }

    #[test]
    fn rebuild_replaces_and_prunes_roots() {
        let tree = tempfile::tempdir().unwrap();
        let a = tree.path().join("a");
        let b = tree.path().join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("one.txt"), "").unwrap();
        fs::write(b.join("two.txt"), "").unwrap();
        let svc = Service::new(None, Arc::new(|_| {}));
        svc.start(Some(vec![paths::to_string(&a), paths::to_string(&b)]), false);
        wait_until("兩個位置", || idle(&svc) && svc.status().roots.len() == 2);
        // 已在索引底下的位置不會重複加入。
        svc.start(Some(vec![paths::to_string(&a.join("sub"))]), true);
        assert_eq!(svc.status().pending.len(), 0);
        svc.start(Some(vec![paths::to_string(&b)]), false);
        wait_until("只剩一個位置", || idle(&svc) && svc.status().roots.len() == 1);
        assert_eq!(names(&svc, "txt"), vec!["two.txt"]);
    }
}
