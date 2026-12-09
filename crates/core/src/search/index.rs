//! 記憶體中的檔名索引。
//!
//! 每個項目只存固定大小的欄位（父項目編號、深度、旗標、大小、修改時間），
//! 名稱集中放在一條字串池裡，完整路徑由父項目一路往上組回來。
//!
//! 小寫名稱池的格式是 `\0name\0name\0…`：前後都有 `\0`，
//! 所以整池可以直接用 memmem 找子字串，也能用 `\0名稱\0` 找完全相同的名稱。
//! 原始大小寫只在和小寫不同時另外存一份，省下大部分全小寫名稱的空間。

use super::pinyin_key;
use rayon::prelude::*;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::time::UNIX_EPOCH;

/// 沒有父項目（直接在根目錄底下）或沒有對應資料。
pub const NONE: u32 = u32::MAX;

const FLAG_DIR: u8 = 1;
const FLAG_HIDDEN: u8 = 2;
/// 大小與修改時間已確定（建立時就有，或事後補查過）。
const FLAG_META: u8 = 4;

const NO_SIZE: u64 = u64::MAX;
const NO_TIME: i64 = i64::MIN;

/// 索引是怎麼建立的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BuildMethod {
    /// 直接讀 NTFS 主檔案表（需要系統管理員權限）。
    Mft,
    /// 逐一列舉資料夾。
    Walk,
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

/// 單一根目錄（磁碟或資料夾）的索引，建好之後不再變動（補查的中繼資料除外）。
pub struct RootIndex {
    root: String,
    sep: char,
    method: BuildMethod,
    build_ms: u64,
    truncated: bool,

    pub(crate) lower: Vec<u8>,
    /// 第 i 個項目小寫名稱的開頭；最後多一個哨兵，名稱結尾是 `lower_off[i + 1] - 1`。
    pub(crate) lower_off: Vec<u32>,
    orig_idx: Vec<u32>,
    orig: Vec<u8>,
    orig_off: Vec<u32>,
    parent: Vec<u32>,
    depth: Vec<u16>,
    flags: Vec<AtomicU8>,
    size: Vec<AtomicU64>,
    mtime: Vec<AtomicI64>,

    /// 含中文的名稱才有拼音鍵，依項目編號排序。
    pub(crate) cjk_ids: Vec<u32>,
    /// 每個拼音鍵可能比對到的字元（見 [`pinyin_key::key_mask`]）。
    pub(crate) cjk_mask: Vec<u64>,
    cjk_off: Vec<u32>,
    cjk_keys: Vec<u8>,
}

impl RootIndex {
    pub fn root(&self) -> &str {
        &self.root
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

    /// 名稱池超過 4 GB 時停止加入，這時為 true。
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn len(&self) -> usize {
        self.parent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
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

    pub fn is_dir(&self, id: u32) -> bool {
        self.flags[id as usize].load(Ordering::Relaxed) & FLAG_DIR != 0
    }

    pub fn is_hidden(&self, id: u32) -> bool {
        self.flags[id as usize].load(Ordering::Relaxed) & FLAG_HIDDEN != 0
    }

    /// 完整路徑。
    pub fn path(&self, id: u32) -> String {
        let mut chain = Vec::with_capacity(self.depth(id) as usize);
        let mut cur = id;
        while cur != NONE {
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
        let i = id as usize;
        self.size[i].store(size.unwrap_or(NO_SIZE), Ordering::Relaxed);
        self.mtime[i].store(time.unwrap_or(NO_TIME), Ordering::Relaxed);
        self.flags[i].fetch_or(FLAG_META, Ordering::Release);
        (size, time)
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

    /// 找父項目底下名稱（不分大小寫）完全相同的項目。
    pub fn find_child(&self, parent: u32, name: &str) -> Option<u32> {
        let mut needle = Vec::with_capacity(name.len() + 2);
        needle.push(0);
        needle.extend_from_slice(name.to_lowercase().as_bytes());
        needle.push(0);
        memchr::memmem::find_iter(&self.lower, &needle)
            .map(|pos| self.entry_at(pos + 1))
            .find(|&id| self.parent(id) == parent)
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
        Self {
            idx: RootIndex {
                root: root.to_string(),
                sep,
                method: BuildMethod::Walk,
                build_ms: 0,
                truncated: false,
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
            },
        }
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
        let i = &mut self.idx;
        let name = if entry.name.contains('\0') { entry.name.replace('\0', "") } else { entry.name.to_string() };
        let lower = lowercase(&name);
        if i.lower.len() + lower.len() + 1 >= u32::MAX as usize || i.orig.len() + name.len() >= u32::MAX as usize {
            i.truncated = true;
            return NONE;
        }
        let id = i.parent.len() as u32;
        i.lower.extend_from_slice(lower.as_bytes());
        i.lower.push(0);
        i.lower_off.push(i.lower.len() as u32);
        if lower == name {
            i.orig_idx.push(NONE);
        } else {
            i.orig_idx.push((i.orig_off.len() - 1) as u32);
            i.orig.extend_from_slice(name.as_bytes());
            i.orig_off.push(i.orig.len() as u32);
        }
        i.parent.push(parent);
        i.depth.push(if parent == NONE { 1 } else { i.depth[parent as usize].saturating_add(1) });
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
        i.flags.push(AtomicU8::new(flags));
        i.size.push(AtomicU64::new(entry.size.unwrap_or(NO_SIZE)));
        i.mtime.push(AtomicI64::new(entry.modified.unwrap_or(NO_TIME)));
        id
    }

    pub fn is_dir(&self, id: u32) -> bool {
        self.idx.is_dir(id)
    }

    /// 完成索引：為含中文的名稱計算拼音鍵（平行處理）。
    pub fn finish(self, method: BuildMethod) -> RootIndex {
        let mut idx = self.idx;
        idx.method = method;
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
}
