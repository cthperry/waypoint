//! NTFS 變更日誌（USN journal）增量更新。
//!
//! 每筆變更記錄有檔案參照編號、父資料夾參照編號、名稱、屬性與原因旗標。套用方式：
//! - 刪除：刪掉這個項目（資料夾連同子孫）。
//! - 改名的「舊名稱」記錄：略過，等「新名稱」那筆。
//! - 其他記錄（新增、改名後、內容變更…）都帶著目前的名稱與位置，所以一律「確保索引與記錄一致」：
//!   不存在就新增、父資料夾不同就搬家、名稱不同就改名；內容變了就忘掉記下的大小與時間。
//!
//! 這樣同一個檔案的多筆記錄重複套用也沒關係，也不需要等關閉記錄。
//! 解析與套用是一般程式碼（任何平台都能測試），讀取日誌的部分限定 Windows。

#![cfg_attr(not(windows), allow(dead_code))]

use super::index::{NewEntry, RootIndex, NONE, RECORD_MASK};

pub const REASON_DATA_OVERWRITE: u32 = 0x0000_0001;
pub const REASON_DATA_EXTEND: u32 = 0x0000_0002;
pub const REASON_DATA_TRUNCATION: u32 = 0x0000_0004;
pub const REASON_FILE_CREATE: u32 = 0x0000_0100;
pub const REASON_FILE_DELETE: u32 = 0x0000_0200;
pub const REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
pub const REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
pub const REASON_BASIC_INFO_CHANGE: u32 = 0x0000_8000;
pub const REASON_CLOSE: u32 = 0x8000_0000;

const DATA_CHANGED: u32 = REASON_DATA_OVERWRITE | REASON_DATA_EXTEND | REASON_DATA_TRUNCATION;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// 根目錄固定是第 5 筆記錄。
const ROOT_RECORD: u64 = 5;
/// 前 16 筆是 NTFS 自己的中繼資料檔。
const FIRST_USER_RECORD: u64 = 16;

/// 一筆變更記錄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsnChange {
    pub usn: i64,
    pub frn: u64,
    pub parent: u64,
    pub reason: u32,
    pub attrs: u32,
    pub name: String,
}

/// 套用結果的統計。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ApplyStats {
    pub added: usize,
    pub removed: usize,
    pub moved: usize,
    pub touched: usize,
}

impl ApplyStats {
    pub fn changed(&self) -> bool {
        self.added + self.removed + self.moved + self.touched > 0
    }

    pub fn merge(&mut self, o: ApplyStats) {
        self.added += o.added;
        self.removed += o.removed;
        self.moved += o.moved;
        self.touched += o.touched;
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// 解析一次 `FSCTL_READ_USN_JOURNAL` 的輸出：開頭 8 位元組是下一次要讀的 USN，
/// 後面是一連串 `USN_RECORD_V2`（其他版本略過）。
pub fn parse_read_output(buf: &[u8], out: &mut Vec<UsnChange>) -> Option<i64> {
    let next = u64_at(buf, 0)? as i64;
    let mut off = 8;
    while off + 60 <= buf.len() {
        let len = u32_at(buf, off)? as usize;
        if len < 60 || off + len > buf.len() {
            break;
        }
        let rec = &buf[off..off + len];
        if u16_at(rec, 4)? == 2 {
            let name_len = u16_at(rec, 56)? as usize;
            let name_off = u16_at(rec, 58)? as usize;
            if let Some(raw) = rec.get(name_off..name_off + name_len) {
                let wide: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                out.push(UsnChange {
                    frn: u64_at(rec, 8)?,
                    parent: u64_at(rec, 16)?,
                    usn: u64_at(rec, 24)? as i64,
                    reason: u32_at(rec, 40)?,
                    attrs: u32_at(rec, 52)?,
                    name: String::from_utf16_lossy(&wide),
                });
            }
        }
        off += len;
    }
    Some(next)
}

/// 父資料夾參照編號對應的項目：根目錄是 `Some(NONE)`，不在索引裡是 None。
fn parent_id(idx: &RootIndex, parent: u64) -> Option<u32> {
    if parent & RECORD_MASK == ROOT_RECORD {
        Some(NONE)
    } else {
        idx.by_frn(parent)
    }
}

/// 依序套用變更記錄，最後整理（刪除已刪資料夾的子孫、重算深度）。
/// `quiet` 資料夾（例如程式自己存索引檔的地方）底下的變更照樣套用，但不算進統計，
/// 免得「存檔 → 偵測到變更 → 又要存檔」一直循環。
pub fn apply(idx: &mut RootIndex, changes: &[UsnChange], quiet: Option<&str>) -> ApplyStats {
    let mut stats = ApplyStats::default();
    let quiet = quiet.and_then(|q| idx.locate(q)).flatten();
    let is_quiet = |idx: &RootIndex, id: u32| quiet.is_some_and(|q| id != NONE && idx.is_under(id, q));
    for c in changes {
        let mut one = ApplyStats::default();
        apply_one(idx, c, &mut one);
        // 刪除後找不到自己，就看父資料夾。
        let id = idx.by_frn(c.frn).or_else(|| parent_id(idx, c.parent));
        if !id.is_some_and(|id| is_quiet(idx, id)) {
            stats.merge(one);
        }
    }
    idx.settle();
    stats
}

fn apply_one(idx: &mut RootIndex, c: &UsnChange, stats: &mut ApplyStats) {
    if c.frn & RECORD_MASK < FIRST_USER_RECORD {
        return;
    }
    let existing = idx.by_frn(c.frn);
    if c.reason & REASON_FILE_DELETE != 0 {
        if let Some(id) = existing {
            idx.remove(id);
            stats.removed += 1;
        }
        return;
    }
    if c.reason & REASON_RENAME_OLD_NAME != 0 && c.reason & REASON_RENAME_NEW_NAME == 0 {
        return;
    }
    let hidden = c.attrs & FILE_ATTRIBUTE_HIDDEN != 0;
    match (existing, parent_id(idx, c.parent)) {
        // 搬到索引看不到的地方（例如 NTFS 的系統資料夾）。
        (Some(id), None) => {
            idx.remove(id);
            stats.removed += 1;
        }
        (Some(id), Some(p)) => {
            let mut id = id;
            if idx.parent(id) != p || idx.name(id) != c.name {
                id = idx.relocate(id, p, &c.name);
                stats.moved += 1;
            }
            if id != NONE {
                if idx.is_hidden(id) != hidden {
                    idx.set_hidden(id, hidden);
                    stats.touched += 1;
                }
                if c.reason & DATA_CHANGED != 0 && idx.known_meta(id).is_some() {
                    idx.invalidate_meta(id);
                    stats.touched += 1;
                }
            }
        }
        (None, Some(p)) => {
            let entry = NewEntry {
                name: &c.name,
                is_dir: c.attrs & FILE_ATTRIBUTE_DIRECTORY != 0,
                hidden,
                ..Default::default()
            };
            if idx.insert(p, &entry, Some(c.frn)) != NONE {
                stats.added += 1;
            }
        }
        (None, None) => {}
    }
}

/// 能不能從存檔記下的位置接著讀：同一個磁碟區、同一份日誌、記下的位置還沒被覆蓋。
pub fn can_resume(
    saved: &super::index::JournalState,
    serial: u64,
    journal_id: u64,
    first_usn: i64,
    next_usn: i64,
) -> bool {
    saved.volume_serial == serial
        && saved.journal_id == journal_id
        && saved.next_usn >= first_usn
        && saved.next_usn <= next_usn
}

#[cfg(windows)]
pub use win::{StopSignal, Volume, VolumeJournal};

#[cfg(windows)]
mod win {
    //! 用重疊式 I/O 讀變更日誌：等待新記錄時同時等「停止」事件，關閉程式或重建索引時能立刻結束。

    use super::{parse_read_output, UsnChange};
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetVolumeInformationW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE};
    use windows_sys::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

    struct Owned(HANDLE);
    // SAFETY: Windows 核心物件代碼可以在任何執行緒使用。
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: 只關閉自己開的有效代碼一次。
            unsafe { CloseHandle(self.0) };
        }
    }

    fn manual_event() -> io::Result<Owned> {
        // SAFETY: 沒有名稱、預設安全性的手動重設事件。
        let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Owned(h))
    }

    /// 通知等待中的讀取停止。
    pub struct StopSignal(Owned);

    impl StopSignal {
        pub fn new() -> io::Result<Self> {
            Ok(Self(manual_event()?))
        }

        pub fn stop(&self) {
            // SAFETY: 有效的事件代碼。
            unsafe { SetEvent(self.0 .0) };
        }
    }

    /// 變更日誌的目前狀態。
    #[derive(Debug, Clone, Copy)]
    pub struct VolumeJournal {
        pub journal_id: u64,
        pub first_usn: i64,
        pub next_usn: i64,
    }

    /// 以重疊式 I/O 開啟的磁碟區。
    pub struct Volume {
        handle: Owned,
        io_event: Owned,
        pub serial: u64,
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// 磁碟區序號；不是 NTFS 時回傳錯誤。
    fn volume_serial(letter: char) -> io::Result<u64> {
        let mut fs_name = [0u16; 32];
        let mut serial = 0u32;
        // SAFETY: 所有指標都指向正確大小的緩衝區或為空。
        let ok = unsafe {
            GetVolumeInformationW(
                wide(&format!("{letter}:\\")).as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };
        let fs_len = fs_name.iter().position(|&c| c == 0).unwrap_or(0);
        if ok == 0 || String::from_utf16_lossy(&fs_name[..fs_len]) != "NTFS" {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "不是 NTFS"));
        }
        Ok(serial as u64)
    }

    impl Volume {
        /// 開啟 `letter:` 磁碟區（需要系統管理員權限）。
        pub fn open(letter: char) -> io::Result<Self> {
            let serial = volume_serial(letter)?;
            // SAFETY: 路徑以 0 結尾，其餘參數為常數或空指標。
            let raw = unsafe {
                CreateFileW(
                    wide(&format!(r"\\.\{letter}:")).as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let handle = Owned(raw);
            Ok(Self { handle, io_event: manual_event()?, serial })
        }

        /// 送出一個控制碼並等它完成；`stop` 先觸發時取消並回傳 `Ok(None)`。
        fn ioctl(
            &self,
            code: u32,
            input: &[u8],
            output: &mut [u8],
            stop: Option<&StopSignal>,
        ) -> io::Result<Option<u32>> {
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = self.io_event.0;
            // SAFETY: 有效的事件代碼。
            unsafe { ResetEvent(self.io_event.0) };
            let mut returned = 0u32;
            // SAFETY: 輸入、輸出緩衝區與 OVERLAPPED 都活到這次呼叫完成（下面一定會等到完成或取消）。
            let ok = unsafe {
                DeviceIoControl(
                    self.handle.0,
                    code,
                    input.as_ptr().cast(),
                    input.len() as u32,
                    output.as_mut_ptr().cast(),
                    output.len() as u32,
                    &mut returned,
                    &mut ov,
                )
            };
            if ok == 0 {
                // SAFETY: 沒有參數。
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                let handles = [self.io_event.0, stop.map_or(self.io_event.0, |s| s.0 .0)];
                let count = if stop.is_some() { 2 } else { 1 };
                // SAFETY: 代碼都有效；INFINITE 表示一直等到其中一個觸發（阻塞式等待，不輪詢）。
                let which = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE) };
                if which != WAIT_OBJECT_0 {
                    // 停止事件（或等待失敗）：取消這次讀取並等它真的結束，緩衝區才能釋放。
                    // SAFETY: 取消的是自己送出的這個 OVERLAPPED。
                    unsafe { CancelIoEx(self.handle.0, &ov) };
                    // SAFETY: bWait = 1，等到 I/O 結束。
                    unsafe { GetOverlappedResult(self.handle.0, &ov, &mut returned, 1) };
                    return Ok(None);
                }
                // SAFETY: I/O 已完成。
                if unsafe { GetOverlappedResult(self.handle.0, &ov, &mut returned, 0) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Some(returned))
        }

        /// 查詢變更日誌的編號與範圍。
        pub fn query(&self) -> io::Result<VolumeJournal> {
            let mut out = [0u8; std::mem::size_of::<USN_JOURNAL_DATA_V0>()];
            self.ioctl(FSCTL_QUERY_USN_JOURNAL, &[], &mut out, None)?
                .ok_or_else(|| io::Error::other("查詢變更日誌失敗"))?;
            // SAFETY: out 的大小就是 USN_JOURNAL_DATA_V0，read_unaligned 不要求對齊。
            let data: USN_JOURNAL_DATA_V0 = unsafe { std::ptr::read_unaligned(out.as_ptr().cast()) };
            Ok(VolumeJournal { journal_id: data.UsnJournalID, first_usn: data.FirstUsn, next_usn: data.NextUsn })
        }

        /// 從 `start` 讀一批記錄。`wait` 為 true 時沒有新記錄就一直等（直到 `stop`）。
        /// 回傳下一次要讀的 USN；停止時回傳 `Ok(None)`。
        pub fn read(
            &self,
            journal_id: u64,
            start: i64,
            wait: bool,
            stop: &StopSignal,
            buf: &mut [u8],
            out: &mut Vec<UsnChange>,
        ) -> io::Result<Option<i64>> {
            let input = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: start,
                ReasonMask: 0xFFFF_FFFF,
                ReturnOnlyOnClose: 0,
                Timeout: 0,
                BytesToWaitFor: if wait { 1 } else { 0 },
                UsnJournalID: journal_id,
            };
            // SAFETY: 把結構當成位元組傳給 DeviceIoControl，大小正確。
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    (&input as *const READ_USN_JOURNAL_DATA_V0).cast::<u8>(),
                    std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>(),
                )
            };
            let Some(n) = self.ioctl(FSCTL_READ_USN_JOURNAL, bytes, buf, Some(stop))? else { return Ok(None) };
            Ok(Some(parse_read_output(&buf[..n as usize], out).unwrap_or(start)))
        }
    }

    /// 日誌已被覆蓋或停用之類，需要完整重建的錯誤碼。
    pub fn needs_rebuild(e: &io::Error) -> bool {
        // ERROR_JOURNAL_DELETE_IN_PROGRESS、ERROR_JOURNAL_NOT_ACTIVE、ERROR_JOURNAL_ENTRY_DELETED
        matches!(e.raw_os_error(), Some(1178 | 1179 | 1181))
    }
}

#[cfg(windows)]
pub use win::needs_rebuild;

#[cfg(test)]
mod tests {
    use super::super::index::{BuildMethod, IndexBuilder};
    use super::*;

    const ROOT: u64 = 0x0005_0000_0000_0005;
    const DIR: u32 = FILE_ATTRIBUTE_DIRECTORY;

    fn frn(n: u64) -> u64 {
        0x0001_0000_0000_0000 | n
    }

    fn change(frn: u64, parent: u64, reason: u32, attrs: u32, name: &str) -> UsnChange {
        UsnChange { usn: 0, frn, parent, reason, attrs, name: name.to_string() }
    }

    /// C:\Docs\{a.txt, Sub\b.txt}、C:\Other
    fn sample() -> RootIndex {
        let mut b = IndexBuilder::new("C:\\", '\\');
        let docs = b.push_frn(NONE, &NewEntry { name: "Docs", is_dir: true, ..Default::default() }, frn(20));
        b.push_frn(docs, &NewEntry { name: "a.txt", meta_known: true, size: Some(5), ..Default::default() }, frn(21));
        let sub = b.push_frn(docs, &NewEntry { name: "Sub", is_dir: true, ..Default::default() }, frn(22));
        b.push_frn(sub, &NewEntry { name: "b.txt", ..Default::default() }, frn(23));
        b.push_frn(NONE, &NewEntry { name: "Other", is_dir: true, ..Default::default() }, frn(30));
        b.finish(BuildMethod::Mft)
    }

    fn paths(idx: &RootIndex) -> Vec<String> {
        let mut v: Vec<String> = (0..idx.len() as u32).filter(|&i| !idx.is_dead(i)).map(|i| idx.path(i)).collect();
        v.sort();
        v
    }

    #[test]
    fn create_rename_move_delete() {
        let mut idx = sample();
        let s = apply(
            &mut idx,
            &[
                // 新增後又收到同一個檔案的其他記錄：只加一次。
                change(frn(40), frn(20), REASON_FILE_CREATE, 0, "新報告.docx"),
                change(frn(40), frn(20), REASON_DATA_EXTEND, 0, "新報告.docx"),
                change(frn(40), frn(20), REASON_DATA_EXTEND | REASON_CLOSE, 0, "新報告.docx"),
                // 改名：舊名稱記錄略過，新名稱記錄生效。
                change(frn(21), frn(20), REASON_RENAME_OLD_NAME, 0, "a.txt"),
                change(frn(21), frn(20), REASON_RENAME_NEW_NAME, FILE_ATTRIBUTE_HIDDEN, "A-renamed.txt"),
                // 檔案搬到另一個資料夾（同名）。
                change(frn(23), frn(30), REASON_RENAME_NEW_NAME, 0, "b.txt"),
                // 根目錄的參照編號序號不同也認得。
                change(frn(41), ROOT, REASON_FILE_CREATE, DIR, "Top"),
                // 父資料夾不在索引裡（NTFS 系統資料夾）的記錄略過。
                change(frn(42), frn(11), REASON_FILE_CREATE, 0, "$UsnJrnl"),
                change(frn(3), ROOT, REASON_FILE_CREATE, 0, "$Volume"),
            ],
            None,
        );
        assert_eq!(s.added, 2);
        assert_eq!(s.moved, 2);
        assert_eq!(
            paths(&idx),
            vec![
                "C:\\Docs",
                "C:\\Docs\\A-renamed.txt",
                "C:\\Docs\\Sub",
                "C:\\Docs\\新報告.docx",
                "C:\\Other",
                "C:\\Other\\b.txt",
                "C:\\Top",
            ]
        );
        let renamed = idx.locate("C:\\Docs\\a-renamed.txt").unwrap().unwrap();
        assert!(idx.is_hidden(renamed));
        assert_eq!(idx.known_meta(renamed), Some((Some(5), None)), "改名保留已知的大小");
        assert!(idx.pinyin_key(idx.locate("C:\\Docs\\新報告.docx").unwrap().unwrap()).is_some());
        assert_eq!(idx.by_frn(frn(21)), Some(renamed));

        let s = apply(&mut idx, &[change(frn(40), frn(20), REASON_FILE_DELETE | REASON_CLOSE, 0, "新報告.docx")], None);
        assert_eq!(s.removed, 1);
        assert_eq!(idx.locate("C:\\Docs\\新報告.docx"), None);
        assert_eq!(idx.by_frn(frn(40)), None);
        // 同一個記錄序號被重複使用（序號不同）是另一個檔案。
        apply(&mut idx, &[change(0x0002_0000_0000_0000 | 40, frn(20), REASON_FILE_CREATE, 0, "again.txt")], None);
        assert!(idx.locate("C:\\Docs\\again.txt").is_some());
    }

    #[test]
    fn folder_move_and_rename_update_descendants() {
        let mut idx = sample();
        // Docs\Sub 搬到 Other 底下：子孫的路徑與深度都要跟著變。
        apply(&mut idx, &[change(frn(22), frn(30), REASON_RENAME_NEW_NAME, DIR, "Sub")], None);
        let b = idx.locate("C:\\Other\\Sub\\b.txt").unwrap().unwrap();
        assert_eq!(idx.depth(b), 3);
        assert_eq!(idx.locate("C:\\Docs\\Sub"), None);
        // 再把 Other 改名成 Archive 並搬進 Docs：孫項目深度變 4。
        apply(&mut idx, &[change(frn(30), frn(20), REASON_RENAME_NEW_NAME, DIR, "Archive")], None);
        assert_eq!(
            paths(&idx),
            vec![
                "C:\\Docs",
                "C:\\Docs\\Archive",
                "C:\\Docs\\Archive\\Sub",
                "C:\\Docs\\Archive\\Sub\\b.txt",
                "C:\\Docs\\a.txt"
            ]
        );
        let b = idx.locate("C:\\Docs\\Archive\\Sub\\b.txt").unwrap().unwrap();
        assert_eq!(idx.depth(b), 4);
        assert_eq!(idx.by_frn(frn(23)), Some(b));
        let archive = idx.by_frn(frn(30)).unwrap();
        assert!(idx.is_under(b, archive));
    }

    #[test]
    fn deleting_a_folder_removes_its_subtree() {
        let mut idx = sample();
        // 一般情況子項目會先各自有刪除記錄，但就算沒有也要一起刪掉。
        let s = apply(&mut idx, &[change(frn(20), ROOT, REASON_FILE_DELETE, DIR, "Docs")], None);
        assert_eq!(s.removed, 1);
        assert_eq!(paths(&idx), vec!["C:\\Other"]);
        assert_eq!(idx.dead_count(), 4);
        assert_eq!(idx.by_frn(frn(23)), None);
        // 刪除後同一批再收到舊子項目的記錄：父資料夾已不在，略過。
        apply(&mut idx, &[change(frn(23), frn(22), REASON_DATA_EXTEND, 0, "b.txt")], None);
        assert_eq!(paths(&idx), vec!["C:\\Other"]);
    }

    #[test]
    fn moving_out_of_view_removes() {
        let mut idx = sample();
        apply(&mut idx, &[change(frn(21), frn(11), REASON_RENAME_NEW_NAME, 0, "a.txt")], None);
        assert_eq!(idx.locate("C:\\Docs\\a.txt"), None);
    }

    #[test]
    fn data_change_forgets_cached_size() {
        let mut idx = sample();
        let a = idx.locate("C:\\Docs\\a.txt").unwrap().unwrap();
        assert!(idx.known_meta(a).is_some());
        apply(&mut idx, &[change(frn(21), frn(20), REASON_DATA_OVERWRITE, 0, "a.txt")], None);
        assert_eq!(idx.known_meta(a), None);
    }

    /// 依 USN_RECORD_V2 格式組出一筆記錄。
    fn record(c: &UsnChange) -> Vec<u8> {
        let wide: Vec<u8> = c.name.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let len = (60 + wide.len()).div_ceil(8) * 8;
        let mut r = vec![0u8; len];
        r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&c.frn.to_le_bytes());
        r[16..24].copy_from_slice(&c.parent.to_le_bytes());
        r[24..32].copy_from_slice(&c.usn.to_le_bytes());
        r[40..44].copy_from_slice(&c.reason.to_le_bytes());
        r[52..56].copy_from_slice(&c.attrs.to_le_bytes());
        r[56..58].copy_from_slice(&(wide.len() as u16).to_le_bytes());
        r[58..60].copy_from_slice(&60u16.to_le_bytes());
        r[60..60 + wide.len()].copy_from_slice(&wide);
        r
    }

    #[test]
    fn parses_read_output() {
        let a = UsnChange { usn: 100, ..change(frn(40), frn(20), REASON_FILE_CREATE, 0, "報告.txt") };
        let b = UsnChange { usn: 200, ..change(frn(41), ROOT, REASON_RENAME_NEW_NAME, DIR, "x") };
        let mut buf = 4096i64.to_le_bytes().to_vec();
        buf.extend(record(&a));
        buf.extend(record(&b));
        buf.extend([0u8; 5]);
        let mut out = Vec::new();
        assert_eq!(parse_read_output(&buf, &mut out), Some(4096));
        assert_eq!(out, vec![a, b]);
        assert_eq!(parse_read_output(&[1, 2, 3], &mut out), None);
    }

    #[test]
    fn resume_rules() {
        let saved = super::super::index::JournalState { volume_serial: 7, journal_id: 9, next_usn: 500 };
        assert!(can_resume(&saved, 7, 9, 100, 900));
        assert!(can_resume(&saved, 7, 9, 500, 500));
        assert!(!can_resume(&saved, 8, 9, 100, 900), "換了磁碟區");
        assert!(!can_resume(&saved, 7, 10, 100, 900), "日誌重建過");
        assert!(!can_resume(&saved, 7, 9, 600, 900), "記下的位置已被覆蓋");
        assert!(!can_resume(&saved, 7, 9, 100, 400), "日誌比記下的還舊");
    }

    /// 量測套用速度：
    /// `cargo test --release -p perry-core bench_usn_apply -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_usn_apply() {
        use std::time::Instant;
        let mut idx = super::super::testutil::synthetic_with(2_000_000, true);
        let dirs: Vec<u64> = (0..idx.len() as u32).filter(|&i| idx.is_dir(i)).map(|i| idx.frn[i as usize]).collect();
        let mut changes = Vec::new();
        for i in 0..100_000u64 {
            let parent = dirs[(i * 7919) as usize % dirs.len()];
            let f = 0x0003_0000_0000_0000 | (3_000_000 + i);
            changes.push(change(f, parent, REASON_FILE_CREATE, 0, &format!("new file {i}.txt")));
            changes.push(change(f, parent, REASON_DATA_EXTEND | REASON_CLOSE, 0, &format!("new file {i}.txt")));
        }
        for i in 0..50_000u64 {
            let f = 0x0003_0000_0000_0000 | (3_000_000 + i);
            let parent = dirs[(i * 7919) as usize % dirs.len()];
            changes.push(change(f, parent, REASON_RENAME_NEW_NAME, 0, &format!("renamed {i}.txt")));
        }
        for i in 0..50_000u64 {
            let f = 0x0003_0000_0000_0000 | (3_050_000 + i);
            changes.push(change(f, 0, REASON_FILE_DELETE, 0, ""));
        }
        let t = Instant::now();
        let s = apply(&mut idx, &changes, None);
        let took = t.elapsed();
        println!(
            "{} 筆記錄套用 {took:?}（每秒約 {:.0} 筆）：{s:?}，墓碑 {}",
            changes.len(),
            changes.len() as f64 / took.as_secs_f64(),
            idx.dead_count()
        );
        let t = Instant::now();
        let compacted = idx.compacted();
        println!("整理 {:?}，{} → {} 筆", t.elapsed(), idx.len(), compacted.len());
        // 資料夾改名（子項目要改掛）的成本。
        let t = Instant::now();
        let mut renames = Vec::new();
        for (k, &d) in dirs.iter().take(100).enumerate() {
            let id = idx.by_frn(d).unwrap();
            let p = idx.parent(id);
            let pf = if p == NONE { ROOT } else { idx.frn[p as usize] };
            renames.push(change(d, pf, REASON_RENAME_NEW_NAME, DIR, &format!("dir renamed {k}")));
        }
        apply(&mut idx, &renames, None);
        println!("100 個資料夾改名 {:?}", t.elapsed());
    }
}
