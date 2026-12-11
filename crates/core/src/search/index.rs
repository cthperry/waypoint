//! 記憶體中的檔名索引。
//!
//! 每個項目只存固定大小的欄位（父項目編號、深度、旗標、大小、修改時間），
//! 名稱集中放在一條字串池裡，完整路徑由父項目一路往上組回來。
//!
//! 小寫名稱池的格式是 `\0name\0name\0…`：前後都有 `\0`，
//! 所以整池可以直接用 memmem 找子字串，也能用 `\0名稱\0` 找完全相同的名稱。
//! 原始大小寫只在和小寫不同時另外存一份，省下大部分全小寫名稱的空間。
//!
//! 索引可以增量更新：新項目一律接在最後面（名稱池的順序因此與編號一致）；
//! 刪除只在旗標上做記號（墓碑），改名是「舊的做記號 + 新增一筆」，
//! 墓碑太多時用 [`RootIndex::compacted`] 重新整理成緊密的索引。
//! 「父項目 + 小寫名稱 → 項目」另外有一個開放定址雜湊表，路徑查詢不必掃描整個名稱池。

use super::pinyin_key;
use rayon::prelude::*;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 沒有父項目（直接在根目錄底下）或沒有對應資料。
pub const NONE: u32 = u32::MAX;
/// 雜湊表裡被刪除的格子。
pub(crate) const GONE: u32 = u32::MAX - 1;

pub(crate) const FLAG_DIR: u8 = 1;
pub(crate) const FLAG_HIDDEN: u8 = 2;
/// 大小與修改時間已確定（建立時就有，或事後補查過）。
pub(crate) const FLAG_META: u8 = 4;
/// 已刪除（墓碑），查詢時略過，整理時移除。
pub(crate) const FLAG_DEAD: u8 = 8;

pub(crate) const NO_SIZE: u64 = u64::MAX;
pub(crate) const NO_TIME: i64 = i64::MIN;

/// NTFS 檔案參照編號的低 48 位元是 MFT 記錄序號，高 16 位元是重複使用的序號。
pub(crate) const RECORD_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

/// 索引是怎麼建立的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BuildMethod {
    /// 直接讀 NTFS 主檔案表（需要系統管理員權限）。
    Mft,
    /// 逐一列舉資料夾。
    Walk,
}

/// NTFS 變更日誌的位置：存檔時一起記下，下次啟動從這裡接著讀。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JournalState {
    pub volume_serial: u64,
    pub journal_id: u64,
    /// 下一筆要讀的 USN（這之前的變更都已經套用到索引）。
    pub next_usn: i64,
}

/// 新增項目時提供的資料。
#[derive(Debug, Clone, Default)]
pub struct NewEntry<'a> {
    pub name: &'a str,
    pub is_dir: bool,
    pub hidden: bool,
    /// `size` 與 `modified` 是否可信。為 false 時查詢需要時才去讀檔案系統。
    pub meta_known: bool,
    pub size: Option<u64>,
    /// Unix 毫秒。
    pub modified: Option<i64>,
}

/// 單一根目錄（磁碟或資料夾）的索引。
pub struct RootIndex {
    pub(crate) root: String,
    pub(crate) sep: char,
    pub(crate) method: BuildMethod,
    pub(crate) build_ms: u64,
    /// 建立（完整掃描）完成的時間，Unix 毫秒。
    pub(crate) built_at: i64,
    pub(crate) truncated: bool,
    pub(crate) journal: Option<JournalState>,

    pub(crate) lower: Vec<u8>,
    /// 第 i 個項目小寫名稱的開頭；最後多一個哨兵，名稱結尾是 `lower_off[i + 1] - 1`。
    pub(crate) lower_off: Vec<u32>,
    pub(crate) orig_idx: Vec<u32>,
    pub(crate) orig: Vec<u8>,
    pub(crate) orig_off: Vec<u32>,
    pub(crate) parent: Vec<u32>,
    pub(crate) depth: Vec<u16>,
    pub(crate) flags: Vec<AtomicU8>,
    pub(crate) size: Vec<AtomicU64>,
    pub(crate) mtime: Vec<AtomicI64>,

    /// 含中文的名稱才有拼音鍵，依項目編號排序。
    pub(crate) cjk_ids: Vec<u32>,
    /// 每個拼音鍵可能比對到的字元（見 [`pinyin_key::key_mask`]）。
    pub(crate) cjk_mask: Vec<u64>,
    pub(crate) cjk_off: Vec<u32>,
    pub(crate) cjk_keys: Vec<u8>,

    /// NTFS 檔案參照編號，只有 MFT 索引才有（與項目一一對應）。
    pub(crate) frn: Vec<u64>,
    /// MFT 記錄序號 → 項目編號，只有 MFT 索引才有。
    pub(crate) by_record: Vec<u32>,
    /// 父項目 + 小寫名稱的雜湊表（線性探測，容量是 2 的次方），格子裡放項目編號。
    pub(crate) children: Vec<u32>,
    /// 雜湊表裡非空的格子數（含刪除記號）。
    pub(crate) child_used: usize,
    /// 墓碑數。
    pub(crate) dead: usize,
    /// 已刪除、子孫還沒一起刪的資料夾（[`RootIndex::settle`] 處理）。
    pending_removals: Vec<u32>,
    /// 有資料夾搬家，子孫的深度要重算。
    pub(crate) depth_dirty: bool,
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl RootIndex {
    pub(crate) fn empty(root: &str, sep: char, method: BuildMethod) -> Self {
        RootIndex {
            root: root.to_string(),
            sep,
            method,
            build_ms: 0,
            built_at: 0,
            truncated: false,
            journal: None,
            lower: vec![0],
            lower_off: vec![1],
            orig_idx: Vec::new(),
            orig: Vec::new(),
            orig_off: vec![0],
            parent: Vec::new(),
            depth: Vec::new(),
            flags: Vec::new(),
            size: Vec::new(),
            mtime: Vec::new(),
            cjk_ids: Vec::new(),
            cjk_mask: Vec::new(),
            cjk_off: vec![0],
            cjk_keys: Vec::new(),
            frn: Vec::new(),
            by_record: Vec::new(),
            children: Vec::new(),
            child_used: 0,
            dead: 0,
            pending_removals: Vec::new(),
            depth_dirty: false,
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn sep(&self) -> char {
        self.sep
    }

    pub fn method(&self) -> BuildMethod {
        self.method
    }

    pub fn build_ms(&self) -> u64 {
        self.build_ms
    }

    pub fn set_build_ms(&mut self, ms: u64) {
        self.build_ms = ms;
    }

    /// 完整掃描完成的時間（Unix 毫秒）。
    pub fn built_at(&self) -> i64 {
        self.built_at
    }

    pub fn set_built_at(&mut self, ms: i64) {
        self.built_at = ms;
    }

    /// NTFS 變更日誌讀到哪裡（只有 MFT 索引才有）。
    pub fn journal(&self) -> Option<JournalState> {
        self.journal
    }

    pub fn set_journal(&mut self, journal: Option<JournalState>) {
        self.journal = journal;
    }

    /// 名稱池超過 4 GB 時停止加入，這時為 true。
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// 項目數（含墓碑）。
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }

    /// 實際存在的項目數（不含墓碑）。
    pub fn live_len(&self) -> usize {
        self.len() - self.dead
    }

    /// 墓碑數。
    pub fn dead_count(&self) -> usize {
        self.dead
    }

    /// 大約佔用的記憶體（位元組）。
    pub fn memory_bytes(&self) -> usize {
        self.lower.capacity()
            + self.orig.capacity()
            + self.cjk_keys.capacity()
            + (self.lower_off.capacity() + self.orig_idx.capacity() + self.orig_off.capacity() + self.parent.capacity()) * 4
            + (self.cjk_ids.capacity() + self.cjk_off.capacity()) * 4
            + self.cjk_mask.capacity() * 8
            + self.depth.capacity() * 2
            + self.flags.capacity()
            + (self.size.capacity() + self.mtime.capacity()) * 8
            + self.frn.capacity() * 8
            + (self.by_record.capacity() + self.children.capacity()) * 4
    }

    pub fn lower_name(&self, id: u32) -> &[u8] {
        let i = id as usize;
        &self.lower[self.lower_off[i] as usize..self.lower_off[i + 1] as usize - 1]
    }

    pub fn lower_str(&self, id: u32) -> &str {
        std::str::from_utf8(self.lower_name(id)).unwrap_or("")
    }

    /// 原始大小寫的名稱。
    pub fn name(&self, id: u32) -> &str {
        match self.orig_idx[id as usize] {
            NONE => self.lower_str(id),
            k => {
                let k = k as usize;
                std::str::from_utf8(&self.orig[self.orig_off[k] as usize..self.orig_off[k + 1] as usize]).unwrap_or("")
            }
        }
    }

    pub fn parent(&self, id: u32) -> u32 {
        self.parent[id as usize]
    }

    /// 根目錄底下的項目深度為 1。
    pub fn depth(&self, id: u32) -> u16 {
        self.depth[id as usize]
    }

    fn flag(&self, id: u32, bit: u8) -> bool {
        self.flags[id as usize].load(Ordering::Relaxed) & bit != 0
    }

    pub fn is_dir(&self, id: u32) -> bool {
        self.flag(id, FLAG_DIR)
    }

    pub fn is_hidden(&self, id: u32) -> bool {
        self.flag(id, FLAG_HIDDEN)
    }

    /// 已刪除（墓碑）。
    pub fn is_dead(&self, id: u32) -> bool {
        self.flag(id, FLAG_DEAD)
    }

    /// 完整路徑。
    pub fn path(&self, id: u32) -> String {
        let mut chain = Vec::with_capacity(self.depth(id) as usize);
        let mut cur = id;
        while cur != NONE && chain.len() <= u16::MAX as usize {
            chain.push(cur);
            cur = self.parent(cur);
        }
        let mut out = String::with_capacity(self.root.len() + chain.len() * 16);
        out.push_str(&self.root);
        for (i, &c) in chain.iter().rev().enumerate() {
            if i > 0 || !out.ends_with(self.sep) {
                out.push(self.sep);
            }
            out.push_str(self.name(c));
        }
        out
    }

    /// 所在資料夾的路徑。
    pub fn folder(&self, id: u32) -> String {
        match self.parent(id) {
            NONE => self.root.clone(),
            p => self.path(p),
        }
    }

    /// `id` 是否就是 `ancestor` 或在它底下。
    pub fn is_under(&self, mut id: u32, ancestor: u32) -> bool {
        let target = self.depth(ancestor);
        while id != NONE && self.depth(id) > target {
            id = self.parent(id);
        }
        id == ancestor
    }

    /// 只看已知的大小與修改時間，不讀檔案系統。
    pub fn known_meta(&self, id: u32) -> Option<(Option<u64>, Option<i64>)> {
        let i = id as usize;
        if self.flags[i].load(Ordering::Acquire) & FLAG_META == 0 {
            return None;
        }
        let size = self.size[i].load(Ordering::Relaxed);
        let time = self.mtime[i].load(Ordering::Relaxed);
        Some(((size != NO_SIZE).then_some(size), (time != NO_TIME).then_some(time)))
    }

    /// 大小與修改時間；索引裡沒有時讀一次檔案系統並記下來。
    pub fn meta(&self, id: u32) -> (Option<u64>, Option<i64>) {
        if let Some(meta) = self.known_meta(id) {
            return meta;
        }
        let (size, time) = match std::fs::symlink_metadata(self.path(id)) {
            Ok(m) => (
                (!m.is_dir()).then_some(m.len()),
                m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64),
            ),
            Err(_) => (None, None),
        };
        self.set_meta(id, size, time);
        (size, time)
    }

    /// 記下大小與修改時間。
    pub fn set_meta(&self, id: u32, size: Option<u64>, modified: Option<i64>) {
        let i = id as usize;
        self.size[i].store(size.unwrap_or(NO_SIZE), Ordering::Relaxed);
        self.mtime[i].store(modified.unwrap_or(NO_TIME), Ordering::Relaxed);
        self.flags[i].fetch_or(FLAG_META, Ordering::Release);
    }

    /// 內容變了：忘掉記下的大小與時間，下次需要時重讀。
    pub fn invalidate_meta(&self, id: u32) {
        self.flags[id as usize].fetch_and(!FLAG_META, Ordering::Release);
    }

    pub fn set_hidden(&self, id: u32, hidden: bool) {
        let f = &self.flags[id as usize];
        if hidden {
            f.fetch_or(FLAG_HIDDEN, Ordering::Relaxed);
        } else {
            f.fetch_and(!FLAG_HIDDEN, Ordering::Relaxed);
        }
    }

    /// 拼音鍵（只有含中文的名稱才有）。
    pub fn pinyin_key(&self, id: u32) -> Option<&[u8]> {
        self.pinyin_entry(id).map(|(key, _)| key)
    }

    /// 拼音鍵與它的字元遮罩。
    pub(crate) fn pinyin_entry(&self, id: u32) -> Option<(&[u8], u64)> {
        let k = self.cjk_ids.binary_search(&id).ok()?;
        Some((self.cjk_key_at(k), self.cjk_mask[k]))
    }

    pub(crate) fn cjk_key_at(&self, k: usize) -> &[u8] {
        &self.cjk_keys[self.cjk_off[k] as usize..self.cjk_off[k + 1] as usize]
    }

    /// 找父項目底下名稱（不分大小寫）完全相同的項目（不含墓碑）。
    pub fn find_child(&self, parent: u32, name: &str) -> Option<u32> {
        if self.children.is_empty() {
            return None;
        }
        let lower = lowercase(name);
        let lower = lower.as_bytes();
        let mask = self.children.len() - 1;
        let mut i = self.slot_of(child_hash(parent, lower));
        loop {
            match self.children[i] {
                NONE => return None,
                GONE => {}
                id => {
                    if self.parent[id as usize] == parent && !self.is_dead(id) && self.lower_name(id) == lower {
                        return Some(id);
                    }
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// 名稱池位置所屬的項目。
    pub(crate) fn entry_at(&self, pos: usize) -> u32 {
        (self.lower_off.partition_point(|&o| o as usize <= pos) - 1) as u32
    }

    /// 把路徑對應到索引：`Some(None)` 是根目錄本身，`Some(Some(id))` 是某個項目，
    /// `None` 表示不在這個索引裡。比對不分大小寫。
    pub fn locate(&self, path: &str) -> Option<Option<u32>> {
        let rest = strip_root(&self.root, path)?;
        let mut cur = NONE;
        for part in rest.split(['/', '\\']).filter(|p| !p.is_empty()) {
            cur = self.find_child(cur, part)?;
        }
        Some((cur != NONE).then_some(cur))
    }

    /// 用 NTFS 檔案參照編號找項目（序號也要相同，不含墓碑）。
    pub fn by_frn(&self, frn: u64) -> Option<u32> {
        let id = *self.by_record.get((frn & RECORD_MASK) as usize)?;
        (id != NONE && self.frn.get(id as usize) == Some(&frn) && !self.is_dead(id)).then_some(id)
    }

    /// 資料夾底下（含更深層）所有檔案大小的總和。`id` 為 None 表示整個根目錄。
    /// 有任何檔案的大小還不知道（例如 MFT 建立的索引）時回傳 None。
    pub fn subtree_size(&self, id: Option<u32>) -> Option<u64> {
        let under = id.map(|id| self.under_mask(&[id]));
        let mut total = 0u64;
        for i in 0..self.len() {
            let i32_ = i as u32;
            if self.is_dead(i32_) || self.is_dir(i32_) || under.as_ref().is_some_and(|m| m[i] != 1) || Some(i32_) == id
            {
                continue;
            }
            let (size, _) = self.known_meta(i32_)?;
            total = total.saturating_add(size?);
        }
        Some(total)
    }

    // ---- 增量更新 ----

    /// 新增一個項目（含拼音鍵與查詢表）並回傳編號；名稱池滿了回傳 [`NONE`]。
    /// `frn` 只對 MFT 索引有意義。
    pub fn insert(&mut self, parent: u32, entry: &NewEntry, frn: Option<u64>) -> u32 {
        let id = self.append(parent, entry);
        if id == NONE {
            return NONE;
        }
        if self.method == BuildMethod::Mft {
            let frn = frn.unwrap_or(0);
            self.frn.push(frn);
            if frn != 0 {
                self.record_set(frn, id);
            }
        }
        let name = self.lower_name(id);
        if !name.is_ascii() {
            if let Some(key) = std::str::from_utf8(name).ok().and_then(pinyin_key::build) {
                // 新項目的編號比既有的都大，接在最後仍然是排序好的。
                self.cjk_ids.push(id);
                self.cjk_mask.push(pinyin_key::key_mask(&key));
                self.cjk_keys.extend_from_slice(&key);
                self.cjk_off.push(self.cjk_keys.len() as u32);
            }
        }
        self.table_insert(id);
        id
    }

    /// 刪除項目（做墓碑記號）。資料夾的子孫在 [`RootIndex::settle`] 時一起刪除。
    pub fn remove(&mut self, id: u32) {
        if self.kill(id) && self.is_dir(id) {
            self.pending_removals.push(id);
        }
    }

    /// 把已經是墓碑的資料夾排進 [`RootIndex::settle`]，刪除它底下還活著的項目。
    pub(crate) fn queue_subtree_removal(&mut self, id: u32) {
        self.pending_removals.push(id);
    }

    /// 只把這一筆標成墓碑；已經是墓碑時回傳 false。
    fn kill(&mut self, id: u32) -> bool {
        if self.is_dead(id) {
            return false;
        }
        self.table_remove(id);
        self.flags[id as usize].fetch_or(FLAG_DEAD, Ordering::Relaxed);
        self.dead += 1;
        if let Some(&frn) = self.frn.get(id as usize) {
            if let Some(slot) = self.by_record.get_mut((frn & RECORD_MASK) as usize) {
                if *slot == id {
                    *slot = NONE;
                }
            }
        }
        true
    }

    /// 搬家或改名。只換父資料夾時編號不變；名稱改變時舊編號變成墓碑、回傳新編號，
    /// 資料夾的子項目會改掛到新編號底下。無法處理時（例如搬進自己底下）刪除並回傳 [`NONE`]。
    pub fn relocate(&mut self, id: u32, new_parent: u32, name: &str) -> u32 {
        if self.is_dead(id) {
            return NONE;
        }
        if new_parent != NONE && (self.is_dead(new_parent) || self.is_under(new_parent, id)) {
            self.remove(id);
            return NONE;
        }
        let is_dir = self.is_dir(id);
        let new_depth = if new_parent == NONE { 1 } else { self.depth(new_parent).saturating_add(1) };
        if self.name(id) == name {
            if self.parent(id) != new_parent {
                self.table_remove(id);
                self.parent[id as usize] = new_parent;
                self.table_insert(id);
            }
            if self.depth(id) != new_depth {
                self.depth[id as usize] = new_depth;
                self.depth_dirty |= is_dir;
            }
            return id;
        }
        let i = id as usize;
        let flags = self.flags[i].load(Ordering::Relaxed);
        let size = self.size[i].load(Ordering::Relaxed);
        let time = self.mtime[i].load(Ordering::Relaxed);
        let entry = NewEntry {
            name,
            is_dir,
            hidden: flags & FLAG_HIDDEN != 0,
            meta_known: flags & FLAG_META != 0,
            size: (size != NO_SIZE).then_some(size),
            modified: (time != NO_TIME).then_some(time),
        };
        let frn = self.frn.get(i).copied();
        self.kill(id);
        let new = self.insert(new_parent, &entry, frn);
        if is_dir {
            if new == NONE {
                self.pending_removals.push(id);
                return NONE;
            }
            for c in 0..self.len() as u32 {
                if self.parent[c as usize] == id && !self.is_dead(c) {
                    self.table_remove(c);
                    self.parent[c as usize] = new;
                    self.table_insert(c);
                }
            }
            if self.depth(new) != self.depth(id) {
                self.depth_dirty = true;
            }
        }
        new
    }

    /// 完成一批更新：刪除已刪資料夾的子孫、重算搬家後的深度。
    pub fn settle(&mut self) {
        if !self.pending_removals.is_empty() {
            let mut gone = std::mem::take(&mut self.pending_removals);
            gone.sort_unstable();
            gone.dedup();
            let orphans =
                (0..self.len()).any(|i| !self.is_dead(i as u32) && gone.binary_search(&self.parent[i]).is_ok());
            if orphans {
                let under = self.under_mask(&gone);
                for (i, &u) in under.iter().enumerate() {
                    if u == 1 {
                        self.kill(i as u32);
                    }
                }
            }
        }
        if self.depth_dirty {
            if let Some(depth) = compute_depths(&self.parent) {
                self.depth = depth;
            }
            self.depth_dirty = false;
        }
    }

    /// 墓碑多到值得整理了。
    pub fn should_compact(&self) -> bool {
        self.dead >= 1000 && (self.dead * 5 >= self.len() || self.dead >= 250_000)
    }

    /// 去掉墓碑後的新索引（編號會重排）。呼叫前要先 [`RootIndex::settle`]。
    pub fn compacted(&self) -> RootIndex {
        let n = self.len();
        let mut remap = vec![NONE; n];
        let mut live = 0u32;
        for (i, slot) in remap.iter_mut().enumerate() {
            if !self.is_dead(i as u32) {
                *slot = live;
                live += 1;
            }
        }
        let mut out = RootIndex::empty(&self.root, self.sep, self.method);
        out.build_ms = self.build_ms;
        out.built_at = self.built_at;
        out.truncated = self.truncated;
        out.journal = self.journal;
        let live = live as usize;
        out.lower.reserve(self.lower.len());
        out.lower_off.reserve(live);
        out.orig_idx.reserve(live);
        out.parent.reserve(live);
        out.depth.reserve(live);
        out.flags.reserve(live);
        out.size.reserve(live);
        out.mtime.reserve(live);
        let has_frn = self.frn.len() == n && n > 0;
        if has_frn {
            out.frn.reserve(live);
        }
        for i in 0..n {
            let id = i as u32;
            if self.is_dead(id) {
                continue;
            }
            out.lower.extend_from_slice(self.lower_name(id));
            out.lower.push(0);
            out.lower_off.push(out.lower.len() as u32);
            match self.orig_idx[i] {
                NONE => out.orig_idx.push(NONE),
                _ => {
                    out.orig_idx.push((out.orig_off.len() - 1) as u32);
                    out.orig.extend_from_slice(self.name(id).as_bytes());
                    out.orig_off.push(out.orig.len() as u32);
                }
            }
            let p = self.parent[i];
            out.parent.push(if p == NONE { NONE } else { remap[p as usize] });
            out.depth.push(self.depth[i]);
            out.flags.push(AtomicU8::new(self.flags[i].load(Ordering::Relaxed)));
            out.size.push(AtomicU64::new(self.size[i].load(Ordering::Relaxed)));
            out.mtime.push(AtomicI64::new(self.mtime[i].load(Ordering::Relaxed)));
            if has_frn {
                out.frn.push(self.frn[i]);
            }
        }
        for k in 0..self.cjk_ids.len() {
            let new = remap[self.cjk_ids[k] as usize];
            if new != NONE {
                out.cjk_ids.push(new);
                out.cjk_mask.push(self.cjk_mask[k]);
                out.cjk_keys.extend_from_slice(self.cjk_key_at(k));
                out.cjk_off.push(out.cjk_keys.len() as u32);
            }
        }
        out.rebuild_lookups();
        out
    }

    /// 重建「父項目 + 名稱」查詢表與 MFT 記錄對照（建立、載入、整理後呼叫）。
    pub(crate) fn rebuild_lookups(&mut self) {
        self.rebuild_children(self.live_len());
        self.by_record.clear();
        if self.method == BuildMethod::Mft && self.frn.len() == self.len() {
            let max = (0..self.len()).filter(|&i| !self.is_dead(i as u32)).map(|i| self.frn[i] & RECORD_MASK).max();
            if let Some(max) = max.filter(|&m| m < 1 << 31) {
                self.by_record = vec![NONE; max as usize + 1];
                for i in 0..self.len() {
                    if !self.is_dead(i as u32) && self.frn[i] != 0 {
                        self.by_record[(self.frn[i] & RECORD_MASK) as usize] = i as u32;
                    }
                }
            }
        }
    }

    fn record_set(&mut self, frn: u64, id: u32) {
        let r = frn & RECORD_MASK;
        if r >= 1 << 31 {
            return;
        }
        let r = r as usize;
        if r >= self.by_record.len() {
            let grow = (r + 1).max(self.by_record.len() + self.by_record.len() / 8);
            self.by_record.resize(grow, NONE);
        }
        self.by_record[r] = id;
    }

    fn slot_of(&self, hash: u64) -> usize {
        let bits = self.children.len().trailing_zeros();
        (hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - bits)) as usize
    }

    /// 依目前的項目重建查詢表，容量是 `live` 的兩倍以上（2 的次方）。
    fn rebuild_children(&mut self, live: usize) {
        let cap = (live * 2 + 2).next_power_of_two().max(16);
        let hashes: Vec<u64> = (0..self.len() as u32)
            .into_par_iter()
            .map(|id| if self.is_dead(id) { 0 } else { child_hash(self.parent(id), self.lower_name(id)) })
            .collect();
        self.children = vec![NONE; cap];
        self.child_used = 0;
        let mask = cap - 1;
        for (id, &h) in hashes.iter().enumerate() {
            if self.is_dead(id as u32) {
                continue;
            }
            let mut i = self.slot_of(h);
            while self.children[i] != NONE {
                i = (i + 1) & mask;
            }
            self.children[i] = id as u32;
            self.child_used += 1;
        }
    }

    fn table_insert(&mut self, id: u32) {
        if (self.child_used + 1) * 10 > self.children.len() * 7 {
            // 重建時已經放進所有存活的項目（包括這一筆）。
            self.rebuild_children(self.live_len() + 1);
            return;
        }
        let mask = self.children.len() - 1;
        let mut i = self.slot_of(child_hash(self.parent(id), self.lower_name(id)));
        loop {
            match self.children[i] {
                NONE => {
                    self.children[i] = id;
                    self.child_used += 1;
                    return;
                }
                GONE => {
                    self.children[i] = id;
                    return;
                }
                _ => i = (i + 1) & mask,
            }
        }
    }

    fn table_remove(&mut self, id: u32) {
        if self.children.is_empty() {
            return;
        }
        let mask = self.children.len() - 1;
        let mut i = self.slot_of(child_hash(self.parent(id), self.lower_name(id)));
        loop {
            match self.children[i] {
                NONE => return,
                s if s == id => {
                    self.children[i] = GONE;
                    return;
                }
                _ => i = (i + 1) & mask,
            }
        }
    }

    /// 每個項目是否在 `targets`（已排序）之一底下：1 是（含目標本身）、2 不是。
    fn under_mask(&self, targets: &[u32]) -> Vec<u8> {
        let n = self.len();
        let mut state = vec![0u8; n];
        for &t in targets {
            if (t as usize) < n {
                state[t as usize] = 1;
            }
        }
        let mut chain = Vec::new();
        for i in 0..n {
            let mut cur = i as u32;
            while cur != NONE && state[cur as usize] == 0 && chain.len() <= u16::MAX as usize {
                chain.push(cur);
                cur = self.parent[cur as usize];
            }
            let v = if cur == NONE || chain.len() > u16::MAX as usize { 2 } else { state[cur as usize] };
            for c in chain.drain(..) {
                state[c as usize] = v;
            }
        }
        state
    }

    /// 加入名稱與固定欄位（不含拼音鍵、查詢表），建立與增量更新共用。
    fn append(&mut self, parent: u32, entry: &NewEntry) -> u32 {
        let name = if entry.name.contains('\0') { entry.name.replace('\0', "") } else { entry.name.to_string() };
        let lower = lowercase(&name);
        if self.lower.len() + lower.len() + 1 >= u32::MAX as usize || self.orig.len() + name.len() >= u32::MAX as usize
        {
            self.truncated = true;
            return NONE;
        }
        let id = self.parent.len() as u32;
        self.lower.extend_from_slice(lower.as_bytes());
        self.lower.push(0);
        self.lower_off.push(self.lower.len() as u32);
        if lower == name {
            self.orig_idx.push(NONE);
        } else {
            self.orig_idx.push((self.orig_off.len() - 1) as u32);
            self.orig.extend_from_slice(name.as_bytes());
            self.orig_off.push(self.orig.len() as u32);
        }
        self.parent.push(parent);
        self.depth.push(if parent == NONE { 1 } else { self.depth[parent as usize].saturating_add(1) });
        let mut flags = 0;
        if entry.is_dir {
            flags |= FLAG_DIR;
        }
        if entry.hidden {
            flags |= FLAG_HIDDEN;
        }
        if entry.meta_known {
            flags |= FLAG_META;
        }
        self.flags.push(AtomicU8::new(flags));
        self.size.push(AtomicU64::new(entry.size.unwrap_or(NO_SIZE)));
        self.mtime.push(AtomicI64::new(entry.modified.unwrap_or(NO_TIME)));
        id
    }
}

/// 由父項目編號算出每個項目的深度；有循環或父項目編號超出範圍時回傳 None。
pub(crate) fn compute_depths(parent: &[u32]) -> Option<Vec<u16>> {
    let n = parent.len();
    let mut depth = vec![0u16; n];
    // 0 未處理、1 處理中（在目前這條鏈上）、2 完成
    let mut state = vec![0u8; n];
    let mut chain = Vec::new();
    for i in 0..n {
        let mut cur = i as u32;
        while cur != NONE {
            let c = cur as usize;
            if c >= n {
                return None;
            }
            match state[c] {
                2 => break,
                1 => return None,
                _ => {
                    state[c] = 1;
                    chain.push(cur);
                    cur = parent[c];
                }
            }
        }
        let mut d = if cur == NONE { 0 } else { depth[cur as usize] };
        while let Some(c) = chain.pop() {
            d = d.saturating_add(1);
            depth[c as usize] = d;
            state[c as usize] = 2;
        }
    }
    Some(depth)
}

/// 查詢表用的雜湊：父項目編號 + 小寫名稱，每次處理 8 個位元組。
fn child_hash(parent: u32, name: &[u8]) -> u64 {
    const K: u64 = 0x517C_C1B7_2722_0A95;
    let mut h = (parent as u64 ^ 0xA076_1D64_78BD_642F).wrapping_mul(K);
    let (chunks, rest) = name.as_chunks::<8>();
    for c in chunks {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*c)).wrapping_mul(K);
    }
    let mut b = [0u8; 8];
    b[..rest.len()].copy_from_slice(rest);
    h = (h.rotate_left(5) ^ u64::from_le_bytes(b) ^ (name.len() as u64) << 56).wrapping_mul(K);
    h ^ (h >> 31)
}

/// `path` 在 `root` 底下時回傳剩下的部分（不分大小寫，分隔符號 / 與 \ 視為相同）。
pub(crate) fn strip_root<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    let root = root.trim_end_matches(['/', '\\']);
    if path.len() < root.len() || !path.is_char_boundary(root.len()) {
        return None;
    }
    let (head, rest) = path.split_at(root.len());
    let same = head.chars().zip(root.chars()).all(|(a, b)| {
        let slash = |c: char| c == '/' || c == '\\';
        (slash(a) && slash(b)) || a.to_lowercase().eq(b.to_lowercase())
    });
    if !same || !(rest.is_empty() || rest.starts_with(['/', '\\'])) {
        return None;
    }
    Some(rest)
}

/// 逐筆加入項目，最後 [`IndexBuilder::finish`] 產生索引。父項目必須先加入。
pub struct IndexBuilder {
    idx: RootIndex,
}

impl IndexBuilder {
    /// `root` 是根目錄的完整路徑（例如 `C:\` 或 `/home/perry`），`sep` 是路徑分隔符號。
    pub fn new(root: &str, sep: char) -> Self {
        Self { idx: RootIndex::empty(root, sep, BuildMethod::Walk) }
    }

    pub fn len(&self) -> usize {
        self.idx.len()
    }

    pub fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    pub fn reserve(&mut self, entries: usize, name_bytes: usize) {
        let i = &mut self.idx;
        i.lower.reserve(name_bytes + entries);
        i.lower_off.reserve(entries);
        i.orig_idx.reserve(entries);
        i.parent.reserve(entries);
        i.depth.reserve(entries);
        i.flags.reserve(entries);
        i.size.reserve(entries);
        i.mtime.reserve(entries);
    }

    /// 加入一個項目並回傳它的編號；名稱池滿了（超過 4 GB）回傳 [`NONE`]。
    /// 名稱裡的 `\0` 會被去掉（檔案系統不允許，只是保險）。
    pub fn push(&mut self, parent: u32, entry: &NewEntry) -> u32 {
        self.idx.append(parent, entry)
    }

    /// 同 [`IndexBuilder::push`]，另外記下 NTFS 檔案參照編號（MFT 索引用）。
    pub fn push_frn(&mut self, parent: u32, entry: &NewEntry, frn: u64) -> u32 {
        let id = self.idx.append(parent, entry);
        if id != NONE {
            self.idx.frn.push(frn);
        }
        id
    }

    pub fn is_dir(&self, id: u32) -> bool {
        self.idx.is_dir(id)
    }

    /// 完成索引：為含中文的名稱計算拼音鍵（平行處理）、建立查詢表。
    pub fn finish(self, method: BuildMethod) -> RootIndex {
        let mut idx = self.idx;
        idx.method = method;
        idx.built_at = now_ms();
        if method != BuildMethod::Mft || idx.frn.len() != idx.len() {
            idx.frn = Vec::new();
        }
        let keys: Vec<(u32, Vec<u8>)> = (0..idx.len() as u32)
            .into_par_iter()
            .filter_map(|id| {
                let name = idx.lower_name(id);
                if name.is_ascii() {
                    return None;
                }
                pinyin_key::build(std::str::from_utf8(name).ok()?).map(|k| (id, k))
            })
            .collect();
        idx.cjk_ids.reserve_exact(keys.len());
        idx.cjk_mask.reserve_exact(keys.len());
        idx.cjk_off.reserve_exact(keys.len());
        idx.cjk_keys.reserve_exact(keys.iter().map(|(_, k)| k.len()).sum());
        for (id, key) in keys {
            idx.cjk_ids.push(id);
            idx.cjk_mask.push(pinyin_key::key_mask(&key));
            idx.cjk_keys.extend_from_slice(&key);
            idx.cjk_off.push(idx.cjk_keys.len() as u32);
        }
        idx.lower.shrink_to_fit();
        idx.orig.shrink_to_fit();
        idx.frn.shrink_to_fit();
        idx.rebuild_lookups();
        idx
    }
}

/// 不分大小寫比對用的小寫名稱；ASCII 走快速路徑。
pub fn lowercase(s: &str) -> String {
    if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        s.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> NewEntry<'_> {
        NewEntry { name, is_dir, meta_known: true, size: (!is_dir).then_some(10), modified: Some(1000), ..Default::default() }
    }

    fn sample() -> RootIndex {
        let mut b = IndexBuilder::new("C:\\", '\\');
        let users = b.push(NONE, &entry("Users", true));
        let perry = b.push(users, &entry("perry", true));
        b.push(perry, &entry("報告.docx", false));
        b.push(perry, &entry("README.md", false));
        b.push(NONE, &entry("pagefile.sys", false));
        b.finish(BuildMethod::Walk)
    }

    #[test]
    fn paths_are_rebuilt_from_parent_chain() {
        let idx = sample();
        assert_eq!(idx.len(), 5);
        assert_eq!(idx.path(0), "C:\\Users");
        assert_eq!(idx.path(2), "C:\\Users\\perry\\報告.docx");
        assert_eq!(idx.folder(2), "C:\\Users\\perry");
        assert_eq!(idx.folder(4), "C:\\");
        assert_eq!(idx.depth(2), 3);
        assert_eq!(idx.name(3), "README.md");
        assert_eq!(idx.lower_name(3), b"readme.md");
        assert!(idx.is_dir(1) && !idx.is_dir(3));
    }

    #[test]
    fn root_without_trailing_separator() {
        let mut b = IndexBuilder::new("/home/perry", '/');
        let docs = b.push(NONE, &entry("docs", true));
        let f = b.push(docs, &entry("a.txt", false));
        let idx = b.finish(BuildMethod::Walk);
        assert_eq!(idx.path(f), "/home/perry/docs/a.txt");
        assert_eq!(idx.folder(docs), "/home/perry");
    }

    #[test]
    fn locate_and_is_under() {
        let idx = sample();
        assert_eq!(idx.locate("C:\\"), Some(None));
        assert_eq!(idx.locate("c:\\users\\PERRY"), Some(Some(1)));
        assert_eq!(idx.locate("C:/Users/perry/"), Some(Some(1)));
        assert_eq!(idx.locate("C:\\Users\\nobody"), None);
        assert_eq!(idx.locate("D:\\Users"), None);
        assert!(idx.is_under(2, 0));
        assert!(idx.is_under(1, 1));
        assert!(!idx.is_under(4, 0));
    }

    #[test]
    fn strip_root_needs_separator_boundary() {
        assert_eq!(strip_root("/home/perry", "/home/perry2/x"), None);
        assert_eq!(strip_root("/home/perry", "/home/perry/x"), Some("/x"));
        assert_eq!(strip_root("/home/perry", "/HOME/perry"), Some(""));
        assert_eq!(strip_root("/", "/etc"), Some("/etc"));
        assert_eq!(strip_root("C:\\", "c:\\Windows"), Some("\\Windows"));
        assert_eq!(strip_root("C:\\", "D:\\Windows"), None);
    }

    #[test]
    fn pinyin_keys_only_for_cjk_names() {
        let idx = sample();
        assert_eq!(idx.cjk_ids, vec![2]);
        assert!(idx.pinyin_key(2).is_some());
        assert!(idx.pinyin_key(3).is_none());
    }

    #[test]
    fn lazy_meta_reads_file_system_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.bin"), [0u8; 42]).unwrap();
        let mut b = IndexBuilder::new(&dir.path().to_string_lossy(), std::path::MAIN_SEPARATOR);
        let id = b.push(NONE, &NewEntry { name: "x.bin", ..Default::default() });
        let missing = b.push(NONE, &NewEntry { name: "gone.bin", ..Default::default() });
        let idx = b.finish(BuildMethod::Mft);
        assert_eq!(idx.known_meta(id), None);
        let (size, time) = idx.meta(id);
        assert_eq!(size, Some(42));
        assert!(time.is_some());
        assert_eq!(idx.known_meta(id), Some((Some(42), time)));
        assert_eq!(idx.meta(missing), (None, None));
        assert!(idx.known_meta(missing).is_some());
    }

    fn live_paths(idx: &RootIndex) -> Vec<String> {
        let mut v: Vec<String> = (0..idx.len() as u32).filter(|&i| !idx.is_dead(i)).map(|i| idx.path(i)).collect();
        v.sort();
        v
    }

    #[test]
    fn tombstones_and_compaction() {
        let mut idx = sample();
        let perry = idx.locate("C:\\Users\\perry").unwrap().unwrap();
        for i in 0..50 {
            idx.insert(perry, &entry(&format!("報表{i}.xlsx"), false), None);
        }
        let docx = idx.locate("C:\\Users\\perry\\報告.docx").unwrap().unwrap();
        idx.remove(docx);
        for i in 0..50 {
            if i % 2 == 0 {
                let id = idx.locate(&format!("C:\\Users\\perry\\報表{i}.xlsx")).unwrap().unwrap();
                idx.remove(id);
            }
        }
        idx.settle();
        assert_eq!(idx.dead_count(), 26);
        assert_eq!(idx.live_len(), 5 + 50 - 26);
        assert_eq!(idx.locate("C:\\Users\\perry\\報告.docx"), None, "墓碑查不到");
        let before = live_paths(&idx);

        let compact = idx.compacted();
        assert_eq!(compact.len(), compact.live_len());
        assert_eq!(compact.dead_count(), 0);
        assert_eq!(live_paths(&compact), before);
        // 拼音鍵跟著搬過去（只剩活著的），查詢表也重建了。
        assert_eq!(compact.cjk_ids.len(), 25);
        let id = compact.locate("c:\\users\\PERRY\\報表7.XLSX").unwrap().unwrap();
        assert!(compact.pinyin_key(id).is_some());
        assert_eq!(compact.depth(id), 3);
        assert!(compact.cjk_ids.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn removing_a_folder_removes_descendants_on_settle() {
        let mut idx = sample();
        let users = idx.locate("C:\\Users").unwrap().unwrap();
        idx.remove(users);
        idx.settle();
        assert_eq!(live_paths(&idx), vec!["C:\\pagefile.sys"]);
        assert_eq!(idx.locate("C:\\Users\\perry"), None);
    }

    #[test]
    fn relocate_keeps_children_and_rejects_cycles() {
        let mut idx = sample();
        let users = idx.locate("C:\\Users").unwrap().unwrap();
        let perry = idx.locate("C:\\Users\\perry").unwrap().unwrap();
        // 改名：新編號，子項目改掛到新編號。
        let renamed = idx.relocate(perry, NONE, "Perry2");
        assert_ne!(renamed, perry);
        idx.settle();
        assert_eq!(idx.path(idx.locate("C:\\Perry2\\README.md").unwrap().unwrap()), "C:\\Perry2\\README.md");
        assert_eq!(idx.depth(idx.locate("C:\\Perry2\\README.md").unwrap().unwrap()), 2);
        // 只換父資料夾：編號不變。
        assert_eq!(idx.relocate(renamed, users, "Perry2"), renamed);
        idx.settle();
        assert_eq!(idx.depth(idx.locate("C:\\Users\\Perry2\\README.md").unwrap().unwrap()), 3);
        // 搬進自己底下不可能發生，當成已刪除。
        assert_eq!(idx.relocate(users, renamed, "Users"), NONE);
        idx.settle();
        assert_eq!(live_paths(&idx), vec!["C:\\pagefile.sys"]);
    }

    #[test]
    fn lookup_table_grows() {
        let mut b = IndexBuilder::new("/r", '/');
        let d = b.push(NONE, &entry("d", true));
        let mut idx = b.finish(BuildMethod::Walk);
        for i in 0..20_000 {
            idx.insert(d, &entry(&format!("file{i}"), false), None);
        }
        for i in (0..20_000).step_by(997) {
            assert_eq!(idx.find_child(d, &format!("FILE{i}")), Some(i as u32 + 1));
        }
        assert_eq!(idx.find_child(d, "file20000"), None);
        assert_eq!(idx.find_child(NONE, "file1"), None, "父項目不同");
    }

    #[test]
    fn subtree_size_sums_known_file_sizes() {
        let idx = sample();
        assert_eq!(idx.subtree_size(None), Some(30));
        let users = idx.locate("C:\\Users").unwrap().unwrap();
        assert_eq!(idx.subtree_size(Some(users)), Some(20));
        let mut b = IndexBuilder::new("C:\\", '\\');
        let d = b.push(NONE, &entry("d", true));
        b.push(d, &NewEntry { name: "unknown.bin", ..Default::default() });
        let idx = b.finish(BuildMethod::Mft);
        assert_eq!(idx.subtree_size(Some(d)), None, "有大小未知的檔案");
    }
}
