//! NTFS 快速路徑：用 `FSCTL_ENUM_USN_DATA` 一次列出整個磁碟區的檔案記錄
//! （檔案參照編號、父資料夾參照編號、屬性、名稱），再依父子關係組成索引。
//!
//! 需要開啟磁碟區（`\\.\C:`），一般要系統管理員權限；拿不到時呼叫端改用逐一列舉。
//! 這個方法拿不到大小與修改時間，索引裡標為「未知」，查詢或顯示需要時才讀檔案系統。
//! 每個項目另外記下檔案參照編號，並記下列舉當下的變更日誌位置，之後由 [`super::usn`] 增量更新。
//!
//! 記錄解析與組樹是一般程式碼（可在任何平台測試），只有呼叫 Windows API 的部分限定 Windows。

// 解析與組樹只有 Windows 的 build 會用到，其他平台只在測試裡執行。
#![cfg_attr(not(windows), allow(dead_code))]

use super::index::{BuildMethod, IndexBuilder, NewEntry, RootIndex, NONE};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// 檔案參照編號的低 48 位元是 MFT 記錄序號。
const INDEX_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
/// 根目錄固定是第 5 筆記錄。
const ROOT_RECORD: u64 = 5;
/// 前 16 筆是 NTFS 自己的中繼資料檔（$MFT、$Extend…）。
const FIRST_USER_RECORD: u64 = 16;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Record {
    pub frn: u64,
    pub parent: u64,
    pub attrs: u32,
    name_off: u32,
    name_len: u32,
}

/// 收集到的記錄；名稱集中放在一個字串裡。
#[derive(Debug, Default)]
pub(crate) struct Records {
    pub list: Vec<Record>,
    names: String,
}

impl Records {
    pub fn push(&mut self, frn: u64, parent: u64, attrs: u32, name: &str) {
        let name_off = self.names.len() as u32;
        self.names.push_str(name);
        self.list.push(Record { frn, parent, attrs, name_off, name_len: name.len() as u32 });
    }

    pub fn name(&self, r: &Record) -> &str {
        &self.names[r.name_off as usize..(r.name_off + r.name_len) as usize]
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

/// 解析一次 `FSCTL_ENUM_USN_DATA` 的輸出：開頭 8 位元組是下一次的起始編號，
/// 後面是一連串 `USN_RECORD_V2`。回傳下一次的起始編號與這次讀到的筆數。
pub(crate) fn parse_enum_output(buf: &[u8], out: &mut Records) -> Option<(u64, usize)> {
    let next = u64_at(buf, 0)?;
    let mut off = 8;
    let mut count = 0;
    while off + 60 <= buf.len() {
        let len = u32_at(buf, off)? as usize;
        if len < 60 || off + len > buf.len() {
            break;
        }
        let rec = &buf[off..off + len];
        if u16_at(rec, 4)? == 2 {
            let frn = u64_at(rec, 8)?;
            let parent = u64_at(rec, 16)?;
            let attrs = u32_at(rec, 52)?;
            let name_len = u16_at(rec, 56)? as usize;
            let name_off = u16_at(rec, 58)? as usize;
            if let Some(raw) = rec.get(name_off..name_off + name_len) {
                let wide: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                out.push(frn, parent, attrs, &String::from_utf16_lossy(&wide));
                count += 1;
            }
        }
        off += len;
    }
    Some((next, count))
}

/// 依父子關係把記錄組成索引：從根目錄（第 5 筆記錄）開始廣度優先，
/// 接不回根目錄的記錄（NTFS 中繼資料、孤兒）會被略過。
pub(crate) fn assemble(records: Records, root: &str, sep: char, cancel: &AtomicBool) -> RootIndex {
    let mut builder = IndexBuilder::new(root, sep);
    let Some(root_frn) = records.list.iter().map(|r| r.parent).find(|p| p & INDEX_MASK == ROOT_RECORD) else {
        return builder.finish(BuildMethod::Mft);
    };
    let mut by_parent: Vec<u32> = (0..records.list.len() as u32)
        .filter(|&i| records.list[i as usize].frn & INDEX_MASK >= FIRST_USER_RECORD)
        .collect();
    by_parent.par_sort_unstable_by_key(|&i| records.list[i as usize].parent);
    builder.reserve(by_parent.len(), records.names.len());

    let mut queue = std::collections::VecDeque::new();
    queue.push_back((root_frn, NONE));
    while let Some((frn, id)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let start = by_parent.partition_point(|&i| records.list[i as usize].parent < frn);
        for &i in by_parent[start..].iter().take_while(|&&i| records.list[i as usize].parent == frn) {
            let r = &records.list[i as usize];
            let is_dir = r.attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
            let child = builder.push_frn(
                id,
                &NewEntry {
                    name: records.name(r),
                    is_dir,
                    hidden: r.attrs & FILE_ATTRIBUTE_HIDDEN != 0,
                    ..Default::default()
                },
                r.frn,
            );
            if child == NONE {
                break;
            }
            if is_dir {
                queue.push_back((r.frn, child));
            }
        }
    }
    builder.finish(BuildMethod::Mft)
}

/// 讀取磁碟區的 MFT 建立索引。`root` 必須是磁碟根目錄（例如 `C:\`）且為 NTFS。
#[cfg(windows)]
pub fn build(root: &std::path::Path, progress: &std::sync::atomic::AtomicU64, cancel: &AtomicBool) -> std::io::Result<RootIndex> {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetVolumeInformationW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, MFT_ENUM_DATA_V0, USN_JOURNAL_DATA_V0,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: 只關閉自己開的有效代碼一次。
            unsafe { CloseHandle(self.0) };
        }
    }

    let text = root.to_string_lossy();
    let bytes = text.as_bytes();
    if !(bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/')) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "不是磁碟根目錄"));
    }
    let letter = bytes[0] as char;
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect() };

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

    // SAFETY: 路徑以 0 結尾，其餘參數為常數或空指標。
    let raw = unsafe {
        CreateFileW(
            wide(&format!(r"\\.\{letter}:")).as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let volume = Handle(raw);

    let mut journal: USN_JOURNAL_DATA_V0 = unsafe { std::mem::zeroed() };
    let mut returned = 0u32;
    // SAFETY: 輸出緩衝區是 journal 本身。
    let has_journal = unsafe {
        DeviceIoControl(
            volume.0,
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            (&mut journal as *mut USN_JOURNAL_DATA_V0).cast(),
            std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    } != 0;

    let mut input = MFT_ENUM_DATA_V0 {
        StartFileReferenceNumber: 0,
        LowUsn: 0,
        HighUsn: if has_journal { journal.NextUsn } else { i64::MAX },
    };
    let mut buf = vec![0u8; 1 << 20];
    let mut records = Records::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        // SAFETY: 輸入是 MFT_ENUM_DATA_V0，輸出是 buf，大小都正確。
        let ok = unsafe {
            DeviceIoControl(
                volume.0,
                FSCTL_ENUM_USN_DATA,
                (&input as *const MFT_ENUM_DATA_V0).cast(),
                std::mem::size_of::<MFT_ENUM_DATA_V0>() as u32,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            // ERROR_HANDLE_EOF：列舉完畢。
            if err.raw_os_error() == Some(38) {
                break;
            }
            return Err(err);
        }
        let Some((next, count)) = parse_enum_output(&buf[..returned as usize], &mut records) else { break };
        progress.fetch_add(count as u64, Ordering::Relaxed);
        if count == 0 && next == input.StartFileReferenceNumber {
            break;
        }
        input.StartFileReferenceNumber = next;
    }
    drop(volume);
    let mut idx = assemble(records, &format!("{letter}:\\"), '\\', cancel);
    // 記下列舉時的日誌位置：之後從這裡接著讀，列舉期間的變更也會補上（重複套用沒關係）。
    if has_journal {
        idx.set_journal(Some(super::index::JournalState {
            volume_serial: serial as u64,
            journal_id: journal.UsnJournalID,
            next_usn: journal.NextUsn,
        }));
    }
    Ok(idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u64 = 0x0005_0000_0000_0005;

    /// 依 USN_RECORD_V2 格式組出一筆記錄。
    fn record(frn: u64, parent: u64, attrs: u32, name: &str) -> Vec<u8> {
        let wide: Vec<u8> = name.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let len = (60 + wide.len()).div_ceil(8) * 8;
        let mut r = vec![0u8; len];
        r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&frn.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[52..56].copy_from_slice(&attrs.to_le_bytes());
        r[56..58].copy_from_slice(&(wide.len() as u16).to_le_bytes());
        r[58..60].copy_from_slice(&60u16.to_le_bytes());
        r[60..60 + wide.len()].copy_from_slice(&wide);
        r
    }

    #[test]
    fn parses_usn_records() {
        let mut buf = 777u64.to_le_bytes().to_vec();
        buf.extend(record(100, ROOT, FILE_ATTRIBUTE_DIRECTORY, "Users"));
        buf.extend(record(101, 100, FILE_ATTRIBUTE_HIDDEN, "報告.docx"));
        buf.extend([0u8; 7]); // 不完整的尾巴要忽略
        let mut recs = Records::default();
        assert_eq!(parse_enum_output(&buf, &mut recs), Some((777, 2)));
        assert_eq!(recs.list.len(), 2);
        assert_eq!(recs.name(&recs.list[1]), "報告.docx");
        assert_eq!(recs.list[1].parent, 100);
        assert_eq!(parse_enum_output(&[1, 2], &mut recs), None);
    }

    #[test]
    fn assembles_tree_from_root_and_drops_orphans() {
        let mut recs = Records::default();
        // 子項目可能比父資料夾先出現。
        recs.push(0x0001_0000_0000_0040, 0x0001_0000_0000_0020, 0, "a.txt");
        recs.push(0x0001_0000_0000_0020, ROOT, FILE_ATTRIBUTE_DIRECTORY, "Docs");
        recs.push(0x0001_0000_0000_0030, ROOT, FILE_ATTRIBUTE_HIDDEN, "pagefile.sys");
        recs.push(0x0001_0000_0000_0050, 0x0001_0000_0000_0999, 0, "orphan.txt");
        recs.push(0x000B_0000_0000_000B, ROOT, FILE_ATTRIBUTE_DIRECTORY, "$Extend");
        recs.push(0x0001_0000_0000_0060, 0x000B_0000_0000_000B, 0, "$UsnJrnl");

        let idx = assemble(recs, "C:\\", '\\', &AtomicBool::new(false));
        assert_eq!(idx.method(), BuildMethod::Mft);
        let mut paths: Vec<String> = (0..idx.len() as u32).map(|i| idx.path(i)).collect();
        paths.sort();
        assert_eq!(paths, vec!["C:\\Docs", "C:\\Docs\\a.txt", "C:\\pagefile.sys"]);
        let page = (0..idx.len() as u32).find(|&i| idx.name(i) == "pagefile.sys").unwrap();
        assert!(idx.is_hidden(page));
        assert_eq!(idx.known_meta(page), None, "MFT 路徑沒有大小，要查詢時才讀");
    }

    #[test]
    fn empty_records_give_empty_index() {
        let idx = assemble(Records::default(), "C:\\", '\\', &AtomicBool::new(false));
        assert!(idx.is_empty());
    }
}
