//! 索引存檔與載入。
//!
//! 自訂的二進位格式（全部小端序，各區段對齊 8 位元組）。載入時依序把每個區段
//! 直接讀進最後要用的陣列（一個區段一次讀取），不會為每個項目各配置一次記憶體：
//!
//! ```text
//! 0   "PRYIDX\r\n"           魔術字（\r\n 可以抓到被當成文字檔改過換行的情況）
//! 8   u32 版本                目前是 FORMAT_VERSION，不同就拒絕（重建）
//! 12  u32 標頭長度            從位移 16 起算，8 的倍數
//! 16  標頭                    建立方式、根目錄、各數量、建立時間、NTFS 磁碟區序號與變更日誌位置
//!     u64 × 區段數            每個區段的位元組數
//! …   區段                    名稱池、位移、父項目、深度、旗標、大小、時間、拼音鍵、檔案參照編號、查詢表
//! 尾  u32 CRC-32 + "PEND"     CRC 涵蓋前面所有位元組
//! ```
//!
//! 「父項目 + 名稱」查詢表與 MFT 記錄對照也一起存，載入時不必重算；
//! 深度也存，載入時檢查「每個項目的深度 = 父項目 + 1」，同時證明父項目沒有循環。
//! 寫入時先寫暫存檔再改名，寫到一半當機也不會留下壞掉的索引檔。

use super::index::{compute_depths, BuildMethod, JournalState, RootIndex, FLAG_DEAD, GONE, NONE};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicU8, Ordering};

const MAGIC: &[u8; 8] = b"PRYIDX\r\n";
const TAIL: &[u8; 4] = b"PEND";
/// 格式版本；欄位或雜湊方式改變時加一，舊檔案會被拒絕並重建。
pub const FORMAT_VERSION: u32 = 1;

/// 載入失敗的原因。除了讀檔錯誤，其他都表示要重建索引。
#[derive(Debug)]
pub enum LoadError {
    Io(io::Error),
    /// 不是索引檔。
    BadMagic,
    /// 其他版本的格式。
    Version(u32),
    /// 檢查碼不符（檔案損壞或沒寫完）。
    Checksum,
    /// 內容不合理。
    Corrupt(&'static str),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "無法讀取索引檔：{e}"),
            LoadError::BadMagic => write!(f, "不是索引檔"),
            LoadError::Version(v) => write!(f, "索引檔版本 {v} 與目前的 {FORMAT_VERSION} 不同"),
            LoadError::Checksum => write!(f, "索引檔檢查碼不符"),
            LoadError::Corrupt(what) => write!(f, "索引檔內容有誤：{what}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<io::Error> for LoadError {
    fn from(e: io::Error) -> Self {
        LoadError::Io(e)
    }
}

/// 根目錄對應的索引檔名（路徑不分大小寫的雜湊）。
pub fn file_name(root: &str) -> String {
    let key = super::index::lowercase(root).replace('/', "\\");
    let digest = Sha256::digest(key.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("{hex}.idx")
}

/// 存檔（先寫暫存檔再改名）。呼叫前索引要先 [`RootIndex::settle`]。
pub fn save(idx: &RootIndex, path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = tmp_path(path);
    let result = (|| {
        let file = File::create(&tmp)?;
        let mut w =
            CrcWriter { inner: BufWriter::with_capacity(1 << 20, file), crc: crc32fast::Hasher::new(), written: 0 };
        write_index(idx, &mut w)?;
        let crc = w.crc.clone().finalize();
        w.inner.write_all(&crc.to_le_bytes())?;
        w.inner.write_all(TAIL)?;
        let file = w.inner.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => std::fs::rename(&tmp, path),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

/// 載入索引檔。
pub fn load(path: &Path) -> Result<RootIndex, LoadError> {
    let file = File::open(path)?;
    let total = file.metadata()?.len();
    read_index(file, total)
}

struct CrcWriter<W: Write> {
    inner: W,
    crc: crc32fast::Hasher,
    written: u64,
}

impl<W: Write> Write for CrcWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.crc.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write> CrcWriter<W> {
    fn pad(&mut self) -> io::Result<()> {
        let rem = (self.written % 8) as usize;
        if rem != 0 {
            self.write_all(&[0u8; 8][..8 - rem])?;
        }
        Ok(())
    }

    /// 寫入一個數值陣列區段（小端序；小端序的機器直接寫記憶體內容）。
    fn put<T: bytemuck::Pod + ToLe>(&mut self, items: &[T]) -> io::Result<()> {
        if cfg!(target_endian = "little") {
            self.write_all(bytemuck::cast_slice(items))?;
        } else {
            let swapped: Vec<T> = items.iter().map(|x| x.to_le()).collect();
            self.write_all(bytemuck::cast_slice(&swapped))?;
        }
        self.pad()
    }

    /// 寫入原子變數陣列的目前值（經過小緩衝區）。
    fn put_with<const N: usize>(&mut self, items: impl Iterator<Item = [u8; N]>) -> io::Result<()> {
        let mut buf = Vec::with_capacity(1 << 16);
        for item in items {
            buf.extend_from_slice(&item);
            if buf.len() >= (1 << 16) - N {
                self.write_all(&buf)?;
                buf.clear();
            }
        }
        self.write_all(&buf)?;
        self.pad()
    }
}

/// 數值與小端序互換（小端序的機器上什麼都不做）。
trait ToLe: Copy {
    fn to_le(self) -> Self;
}

impl ToLe for u8 {
    fn to_le(self) -> Self {
        self
    }
}
impl ToLe for u16 {
    fn to_le(self) -> Self {
        u16::to_le(self)
    }
}
impl ToLe for u32 {
    fn to_le(self) -> Self {
        u32::to_le(self)
    }
}
impl ToLe for u64 {
    fn to_le(self) -> Self {
        u64::to_le(self)
    }
}

fn method_code(m: BuildMethod) -> u8 {
    match m {
        BuildMethod::Mft => 1,
        BuildMethod::Walk => 2,
    }
}

/// 區段依序是：小寫名稱池、名稱位移、原始名稱編號、原始名稱池、原始名稱位移、父項目、深度、
/// 旗標、大小、修改時間、拼音編號、拼音遮罩、拼音位移、拼音鍵、檔案參照編號、查詢表、MFT 記錄對照。
const SECTIONS: usize = 17;

fn write_index<W: Write>(idx: &RootIndex, w: &mut CrcWriter<W>) -> io::Result<()> {
    let n = idx.len();
    let has_frn = idx.method == BuildMethod::Mft && idx.frn.len() == n;
    let frn: &[u64] = if has_frn { &idx.frn } else { &[] };
    let by_record: &[u32] = if has_frn { &idx.by_record } else { &[] };
    let recomputed;
    let depth: &[u16] = if idx.depth_dirty {
        recomputed = compute_depths(&idx.parent).unwrap_or_else(|| idx.depth.clone());
        &recomputed
    } else {
        &idx.depth
    };
    let journal = idx.journal.unwrap_or_default();
    let lens: [u64; SECTIONS] = [
        idx.lower.len() as u64,
        idx.lower_off.len() as u64 * 4,
        idx.orig_idx.len() as u64 * 4,
        idx.orig.len() as u64,
        idx.orig_off.len() as u64 * 4,
        n as u64 * 4,
        n as u64 * 2,
        n as u64,
        n as u64 * 8,
        n as u64 * 8,
        idx.cjk_ids.len() as u64 * 4,
        idx.cjk_mask.len() as u64 * 8,
        idx.cjk_off.len() as u64 * 4,
        idx.cjk_keys.len() as u64,
        frn.len() as u64 * 8,
        idx.children.len() as u64 * 4,
        by_record.len() as u64 * 4,
    ];

    let mut header = Vec::with_capacity(256);
    header.push(method_code(idx.method));
    header.push(idx.truncated as u8);
    header.push(idx.journal.is_some() as u8);
    header.push(0);
    header.extend_from_slice(&(idx.sep as u32).to_le_bytes());
    for v in [n as u64, idx.cjk_ids.len() as u64, (idx.orig_off.len() - 1) as u64, idx.build_ms] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&idx.built_at.to_le_bytes());
    header.extend_from_slice(&journal.volume_serial.to_le_bytes());
    header.extend_from_slice(&journal.journal_id.to_le_bytes());
    header.extend_from_slice(&journal.next_usn.to_le_bytes());
    header.extend_from_slice(&(idx.root.len() as u32).to_le_bytes());
    header.extend_from_slice(&(SECTIONS as u32).to_le_bytes());
    header.extend_from_slice(idx.root.as_bytes());
    while header.len() % 8 != 0 {
        header.push(0);
    }
    for len in lens {
        header.extend_from_slice(&len.to_le_bytes());
    }

    w.write_all(MAGIC)?;
    w.write_all(&FORMAT_VERSION.to_le_bytes())?;
    w.write_all(&(header.len() as u32).to_le_bytes())?;
    w.write_all(&header)?;

    w.put(&idx.lower)?;
    w.put(&idx.lower_off)?;
    w.put(&idx.orig_idx)?;
    w.put(&idx.orig)?;
    w.put(&idx.orig_off)?;
    w.put(&idx.parent)?;
    w.put(depth)?;
    w.put_with(idx.flags.iter().map(|x| [x.load(Ordering::Relaxed)]))?;
    w.put_with(idx.size.iter().map(|x| x.load(Ordering::Relaxed).to_le_bytes()))?;
    w.put_with(idx.mtime.iter().map(|x| x.load(Ordering::Relaxed).to_le_bytes()))?;
    w.put(&idx.cjk_ids)?;
    w.put(&idx.cjk_mask)?;
    w.put(&idx.cjk_off)?;
    w.put(&idx.cjk_keys)?;
    w.put(frn)?;
    w.put(&idx.children)?;
    w.put(by_record)?;
    Ok(())
}

/// 依序讀取並同時計算檢查碼。
struct CrcReader<R: Read> {
    inner: R,
    crc: crc32fast::Hasher,
    at: u64,
}

impl<R: Read> CrcReader<R> {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), LoadError> {
        self.inner.read_exact(buf).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => LoadError::Checksum,
            _ => LoadError::Io(e),
        })?;
        self.crc.update(buf);
        self.at += buf.len() as u64;
        Ok(())
    }

    fn skip_pad(&mut self) -> Result<(), LoadError> {
        let rem = (self.at % 8) as usize;
        if rem != 0 {
            let mut pad = [0u8; 8];
            self.fill(&mut pad[..8 - rem])?;
        }
        Ok(())
    }

    /// 讀一個數值陣列區段，直接讀進最後要用的陣列（不另外複製）。
    fn vec<T: bytemuck::Pod + ToLe>(&mut self, bytes: u64) -> Result<Vec<T>, LoadError> {
        let size = std::mem::size_of::<T>();
        let count = usize::try_from(bytes / size as u64).map_err(|_| LoadError::Corrupt("區段太大"))?;
        let mut v = vec![T::zeroed(); count];
        self.fill(bytemuck::cast_slice_mut(&mut v))?;
        if cfg!(target_endian = "big") {
            for x in &mut v {
                *x = x.to_le();
            }
        }
        self.skip_pad()?;
        Ok(v)
    }
}

/// 標頭的欄位。
struct Fields<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LoadError> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).ok_or(LoadError::Corrupt("標頭"))?;
        let out = &self.b[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, LoadError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, LoadError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, LoadError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn usize(&mut self) -> Result<usize, LoadError> {
        usize::try_from(self.u64()?).map_err(|_| LoadError::Corrupt("數量"))
    }
}

fn expect(ok: bool, what: &'static str) -> Result<(), LoadError> {
    if ok {
        Ok(())
    } else {
        Err(LoadError::Corrupt(what))
    }
}

/// 位移陣列：開頭是 `first`、遞增（`strict` 時嚴格遞增）、結尾等於池的長度。
fn check_offsets(off: &[u32], first: u32, pool: usize, strict: bool, what: &'static str) -> Result<(), LoadError> {
    expect(off.first() == Some(&first) && off.last().map(|&l| l as usize) == Some(pool), what)?;
    expect(off.windows(2).all(|w| if strict { w[0] < w[1] } else { w[0] <= w[1] }), what)
}

/// 從記憶體中的檔案內容還原索引。
pub fn decode(bytes: &[u8]) -> Result<RootIndex, LoadError> {
    read_index(bytes, bytes.len() as u64)
}

/// 從 `src` 讀出總長 `total` 位元組的索引檔。
fn read_index<R: Read>(src: R, total: u64) -> Result<RootIndex, LoadError> {
    let mut r = CrcReader { inner: src, crc: crc32fast::Hasher::new(), at: 0 };
    let mut head = [0u8; 16];
    if total < 16 + 8 {
        return Err(LoadError::BadMagic);
    }
    r.fill(&mut head).map_err(|e| match e {
        LoadError::Checksum => LoadError::BadMagic,
        e => e,
    })?;
    if &head[..8] != MAGIC {
        return Err(LoadError::BadMagic);
    }
    let version = u32::from_le_bytes(head[8..12].try_into().unwrap());
    if version != FORMAT_VERSION {
        return Err(LoadError::Version(version));
    }
    let header_len = u32::from_le_bytes(head[12..16].try_into().unwrap()) as u64;
    // 長度對不上就是沒寫完或被截斷，與檢查碼錯誤同樣處理。
    if !header_len.is_multiple_of(8) || 16 + header_len + 8 > total || header_len > 1 << 20 {
        return Err(LoadError::Checksum);
    }
    let mut header = vec![0u8; header_len as usize];
    r.fill(&mut header)?;

    let mut h = Fields { b: &header, at: 0 };
    let method = match h.u8()? {
        1 => BuildMethod::Mft,
        2 => BuildMethod::Walk,
        _ => return Err(LoadError::Corrupt("建立方式")),
    };
    let truncated = h.u8()? != 0;
    let has_journal = h.u8()? != 0;
    h.u8()?;
    let sep = char::from_u32(h.u32()?).ok_or(LoadError::Corrupt("分隔符號"))?;
    let n = h.usize()?;
    let cjk = h.usize()?;
    let origs = h.usize()?;
    let build_ms = h.u64()?;
    let built_at = h.u64()? as i64;
    let journal = JournalState { volume_serial: h.u64()?, journal_id: h.u64()?, next_usn: h.u64()? as i64 };
    let root_len = h.u32()? as usize;
    let sections = h.u32()? as usize;
    expect(sections == SECTIONS && n < GONE as usize, "區段數")?;
    let root = std::str::from_utf8(h.take(root_len)?).map_err(|_| LoadError::Corrupt("根目錄"))?.to_string();
    h.take((8 - h.at % 8) % 8)?;
    let mut lens = [0u64; SECTIONS];
    for len in &mut lens {
        *len = h.u64()?;
    }
    expect(h.at == header.len(), "標頭長度")?;

    let n = n as u64;
    let has_frn = method == BuildMethod::Mft && n > 0;
    let expected: [Option<u64>; SECTIONS] = [
        None,
        Some(n * 4 + 4),
        Some(n * 4),
        None,
        Some(origs as u64 * 4 + 4),
        Some(n * 4),
        Some(n * 2),
        Some(n),
        Some(n * 8),
        Some(n * 8),
        Some(cjk as u64 * 4),
        Some(cjk as u64 * 8),
        Some(cjk as u64 * 4 + 4),
        None,
        Some(if has_frn { n * 8 } else { 0 }),
        None,
        None,
    ];
    let mut body = 0u64;
    for (len, want) in lens.iter().zip(expected) {
        expect(want.is_none_or(|w| w == *len), "區段長度")?;
        body = body.checked_add(len.div_ceil(8) * 8).ok_or(LoadError::Corrupt("區段長度"))?;
    }
    expect(lens[15] % 4 == 0 && lens[16] % 4 == 0, "區段長度")?;
    // 先確認長度合理才配置記憶體。
    if 16 + header_len + body + 8 != total {
        return Err(LoadError::Checksum);
    }

    let lower: Vec<u8> = r.vec(lens[0])?;
    let lower_off: Vec<u32> = r.vec(lens[1])?;
    let orig_idx: Vec<u32> = r.vec(lens[2])?;
    let orig: Vec<u8> = r.vec(lens[3])?;
    let orig_off: Vec<u32> = r.vec(lens[4])?;
    let parent: Vec<u32> = r.vec(lens[5])?;
    let depth: Vec<u16> = r.vec(lens[6])?;
    let flags: Vec<u8> = r.vec(lens[7])?;
    let size: Vec<u64> = r.vec(lens[8])?;
    let mtime: Vec<u64> = r.vec(lens[9])?;
    let cjk_ids: Vec<u32> = r.vec(lens[10])?;
    let cjk_mask: Vec<u64> = r.vec(lens[11])?;
    let cjk_off: Vec<u32> = r.vec(lens[12])?;
    let cjk_keys: Vec<u8> = r.vec(lens[13])?;
    let frn: Vec<u64> = r.vec(lens[14])?;
    let children: Vec<u32> = r.vec(lens[15])?;
    let by_record: Vec<u32> = r.vec(lens[16])?;
    let crc = r.crc.clone().finalize();
    let mut tail = [0u8; 8];
    r.inner.read_exact(&mut tail).map_err(|_| LoadError::Checksum)?;
    if &tail[4..] != TAIL || u32::from_le_bytes(tail[..4].try_into().unwrap()) != crc {
        return Err(LoadError::Checksum);
    }

    // 檢查碼對了，再確認內容合理（防止程式錯誤寫出的檔案讓查詢越界或繞圈）。
    let n = n as usize;
    expect(lower.first() == Some(&0), "名稱池")?;
    check_offsets(&lower_off, 1, lower.len(), true, "名稱位移")?;
    expect(lower_off[1..].iter().all(|&o| lower[o as usize - 1] == 0), "名稱結尾")?;
    check_offsets(&orig_off, 0, orig.len(), false, "原始名稱位移")?;
    expect(orig_idx.iter().all(|&k| k == NONE || (k as usize) < origs), "原始名稱編號")?;
    check_offsets(&cjk_off, 0, cjk_keys.len(), false, "拼音位移")?;
    expect(cjk_ids.windows(2).all(|w| w[0] < w[1]) && cjk_ids.last().is_none_or(|&l| (l as usize) < n), "拼音編號")?;
    // 深度一定比父項目多一：同時證明父項目編號在範圍內、而且沒有循環。
    let depth_ok = parent.iter().zip(&depth).all(|(&p, &d)| match p {
        NONE => d == 1,
        p => (p as usize) < n && depth[p as usize].checked_add(1) == Some(d),
    });
    expect(depth_ok, "父項目")?;
    let cap = children.len();
    expect(cap >= 16 && cap.is_power_of_two(), "查詢表大小")?;
    expect(children.iter().all(|&c| c == NONE || c == GONE || (c as usize) < n), "查詢表")?;
    expect(by_record.iter().all(|&c| c == NONE || (c as usize) < n), "MFT 記錄對照")?;
    expect(has_frn || by_record.is_empty(), "MFT 記錄對照")?;

    let mut idx = RootIndex::empty(&root, sep, method);
    idx.build_ms = build_ms;
    idx.built_at = built_at;
    idx.truncated = truncated;
    idx.journal = has_journal.then_some(journal);
    idx.lower = lower;
    idx.lower_off = lower_off;
    idx.orig_idx = orig_idx;
    idx.orig = orig;
    idx.orig_off = orig_off;
    idx.parent = parent;
    idx.depth = depth;
    // 同樣大小的型別，標準函式庫會直接沿用原本的記憶體，不會重新配置。
    idx.flags = flags.into_iter().map(AtomicU8::new).collect();
    idx.size = size.into_iter().map(AtomicU64::new).collect();
    idx.mtime = mtime.into_iter().map(|t| AtomicI64::new(t as i64)).collect();
    idx.cjk_ids = cjk_ids;
    idx.cjk_mask = cjk_mask;
    idx.cjk_off = cjk_off;
    idx.cjk_keys = cjk_keys;
    idx.frn = frn;
    idx.child_used = children.iter().filter(|&&c| c != NONE).count();
    idx.children = children;
    idx.by_record = by_record;
    idx.dead = idx.flags.iter().filter(|f| f.load(Ordering::Relaxed) & FLAG_DEAD != 0).count();
    if idx.dead > 0 {
        // 保險：父項目已刪除但自己還活著的項目一起刪掉。
        let orphan_parents: Vec<u32> = (0..n)
            .filter(|&i| !idx.is_dead(i as u32) && idx.parent[i] != NONE && idx.is_dead(idx.parent[i]))
            .map(|i| idx.parent[i])
            .collect();
        for p in orphan_parents {
            idx.queue_subtree_removal(p);
        }
        idx.settle();
    }
    Ok(idx)
}

#[cfg(test)]
mod tests {
    use super::super::index::{IndexBuilder, NewEntry};
    use super::*;

    fn file(name: &str) -> NewEntry<'_> {
        NewEntry {
            name,
            meta_known: true,
            size: Some(name.len() as u64),
            modified: Some(1_700_000_000_000),
            ..Default::default()
        }
    }

    fn dir(name: &str) -> NewEntry<'_> {
        NewEntry { name, is_dir: true, ..Default::default() }
    }

    fn sample() -> RootIndex {
        let mut b = IndexBuilder::new("C:\\", '\\');
        let users = b.push_frn(NONE, &dir("Users"), 0x0001_0000_0000_0020);
        let perry = b.push_frn(users, &dir("Perry"), 0x0001_0000_0000_0021);
        b.push_frn(perry, &file("期末報告.docx"), 0x0001_0000_0000_0022);
        b.push_frn(perry, &file("README.md"), 0x0001_0000_0000_0023);
        b.push_frn(NONE, &NewEntry { name: "pagefile.sys", hidden: true, ..Default::default() }, 0x0001_0000_0000_0024);
        let mut idx = b.finish(BuildMethod::Mft);
        idx.set_build_ms(1234);
        idx.set_journal(Some(JournalState { volume_serial: 0xABCD, journal_id: 77, next_usn: 4096 }));
        idx
    }

    type Row = (String, bool, bool, Option<(Option<u64>, Option<i64>)>, Option<Vec<u8>>);

    fn snapshot(idx: &RootIndex) -> Vec<Row> {
        let mut v: Vec<_> = (0..idx.len() as u32)
            .filter(|&i| !idx.is_dead(i))
            .map(|i| {
                (idx.path(i), idx.is_dir(i), idx.is_hidden(i), idx.known_meta(i), idx.pinyin_key(i).map(|k| k.to_vec()))
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    #[test]
    fn round_trip_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("search").join(file_name("C:\\"));
        let mut idx = sample();
        // 加一點增量變更與墓碑，確認也能存回來。
        let perry = idx.locate("C:\\Users\\Perry").unwrap().unwrap();
        idx.insert(perry, &file("新檔案.txt"), Some(0x0002_0000_0000_0030));
        let readme = idx.locate("C:\\Users\\Perry\\README.md").unwrap().unwrap();
        idx.remove(readme);
        idx.settle();
        save(&idx, &path).unwrap();
        assert!(!tmp_path(&path).exists(), "暫存檔要改名掉");

        let loaded = load(&path).unwrap();
        assert_eq!(snapshot(&loaded), snapshot(&idx));
        assert_eq!(loaded.root(), "C:\\");
        assert_eq!(loaded.method(), BuildMethod::Mft);
        assert_eq!(loaded.build_ms(), 1234);
        assert_eq!(loaded.built_at(), idx.built_at());
        assert_eq!(loaded.journal(), idx.journal());
        assert_eq!(loaded.dead_count(), 1);
        assert_eq!(loaded.live_len(), 5);
        // 查詢表與 MFT 對照都重建了。
        let new = loaded.locate("c:\\users\\perry\\新檔案.TXT").unwrap().unwrap();
        assert_eq!(loaded.by_frn(0x0002_0000_0000_0030), Some(new));
        assert_eq!(loaded.by_frn(0x0001_0000_0000_0023), None, "已刪除");
        assert_eq!(loaded.by_frn(0x0009_0000_0000_0022), None, "序號不同");
        assert_eq!(loaded.depth(new), 3);
    }

    #[test]
    fn walk_index_round_trip() {
        let mut b = IndexBuilder::new("/home/perry", '/');
        let docs = b.push(NONE, &dir("docs"));
        b.push(docs, &file("a.txt"));
        let idx = b.finish(BuildMethod::Walk);
        let bytes = encode(&idx);
        let loaded = decode(&bytes).unwrap();
        assert_eq!(snapshot(&loaded), snapshot(&idx));
        assert_eq!(loaded.journal(), None);
        assert_eq!(loaded.sep(), '/');
    }

    fn encode(idx: &RootIndex) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.idx");
        save(idx, &path).unwrap();
        std::fs::read(&path).unwrap()
    }

    #[test]
    fn corrupt_files_are_rejected() {
        let good = encode(&sample());
        assert!(decode(&good).is_ok());
        // 任何一個位元組被改都會被檢查碼抓到。
        for at in [20, good.len() / 2, good.len() - 9] {
            let mut bad = good.clone();
            bad[at] ^= 0x40;
            assert!(matches!(decode(&bad), Err(LoadError::Checksum)), "位置 {at}");
        }
        // 沒寫完的檔案。
        assert!(matches!(decode(&good[..good.len() - 100]), Err(LoadError::Checksum)));
        assert!(matches!(decode(&good[..10]), Err(LoadError::BadMagic)));
        assert!(matches!(decode(b"hello world, this is not an index"), Err(LoadError::BadMagic)));
        assert!(matches!(decode(&[]), Err(LoadError::BadMagic)));
    }

    /// 檢查碼正確但內容不合理（例如程式錯誤寫出來的）也要拒絕，不能當掉。
    #[test]
    fn inconsistent_content_with_valid_checksum_is_rejected() {
        let good = encode(&sample());
        let reseal = |mut b: Vec<u8>| {
            let body_len = b.len() - 8;
            let crc = crc32fast::hash(&b[..body_len]);
            b[body_len..body_len + 4].copy_from_slice(&crc.to_le_bytes());
            b
        };
        // 標頭裡的項目數（位移 16 + 8）改掉。
        let mut bad = good.clone();
        bad[24] = 99;
        assert!(matches!(decode(&reseal(bad)), Err(LoadError::Corrupt(_))));
        // 建立方式改成不存在的值。
        let mut bad = good.clone();
        bad[16] = 9;
        assert!(matches!(decode(&reseal(bad)), Err(LoadError::Corrupt(_))));
    }

    #[test]
    fn other_versions_are_rejected() {
        let mut bytes = encode(&sample());
        bytes[8..12].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
        assert!(matches!(decode(&bytes), Err(LoadError::Version(v)) if v == FORMAT_VERSION + 1));
        bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
        assert!(matches!(decode(&bytes), Err(LoadError::Version(0))));
    }

    #[test]
    fn missing_file_is_io_error() {
        assert!(matches!(load(Path::new("/definitely/not/here.idx")), Err(LoadError::Io(_))));
    }

    #[test]
    fn file_names_ignore_case_and_separators() {
        assert_eq!(file_name("C:\\"), file_name("c:\\"));
        assert_eq!(file_name("C:\\Users"), file_name("c:/users"));
        assert_ne!(file_name("C:\\"), file_name("D:\\"));
        assert!(file_name("/home/perry").ends_with(".idx"));
    }

    /// 量測 200 萬筆的存檔與載入：
    /// `cargo test --release -p perry-core bench_store_two_million -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_store_two_million() {
        use std::time::Instant;
        for mft in [false, true] {
            let idx = super::super::testutil::synthetic_with(2_000_000, mft);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("x.idx");
            let t = Instant::now();
            save(&idx, &path).unwrap();
            let saved = t.elapsed();
            let size = std::fs::metadata(&path).unwrap().len();
            let t = Instant::now();
            let bytes = std::fs::read(&path).unwrap();
            let read = t.elapsed();
            let t = Instant::now();
            let loaded = decode(&bytes).unwrap();
            let decoded = t.elapsed();
            let t = Instant::now();
            let again = load(&path).unwrap();
            let total = t.elapsed();
            assert_eq!(loaded.len(), idx.len());
            assert_eq!(again.live_len(), idx.live_len());
            println!(
                "{}: {} 筆，檔案 {} MB，存檔 {saved:?}，讀檔 {read:?}，解碼 {decoded:?}，load() 合計 {total:?}，記憶體約 {} MB",
                if mft { "MFT" } else { "列舉" },
                idx.len(),
                size / 1_048_576,
                loaded.memory_bytes() / 1_048_576
            );
        }
    }
}
