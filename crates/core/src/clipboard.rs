//! 檔案剪貼簿：Ctrl+C／Ctrl+X 放上去，Ctrl+V 貼上。
//!
//! Windows 上用系統剪貼簿的 CF_HDROP（檔案清單）與「Preferred DropEffect」（複製或剪下），
//! 和檔案總管互通；其他系統只在程式內部保存。

use serde::{Deserialize, Serialize};
use std::io;

/// 剪貼簿上的檔案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipFiles {
    pub paths: Vec<String>,
    /// true 表示剪下（貼上時移動），false 表示複製。
    pub cut: bool,
}

/// DROPFILES 結構的大小：pFiles、pt.x、pt.y、fNC、fWide 各 4 個位元組。
const DROPFILES_SIZE: usize = 20;

pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;

/// 產生 CF_HDROP 的內容：DROPFILES 標頭加上以 NUL 分隔、最後再多一個 NUL 的 UTF-16 路徑清單。
pub fn encode_hdrop(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DROPFILES_SIZE + paths.iter().map(|p| p.len() * 2 + 2).sum::<usize>() + 2);
    out.extend_from_slice(&(DROPFILES_SIZE as u32).to_le_bytes()); // pFiles：清單從哪裡開始
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC
    out.extend_from_slice(&1i32.to_le_bytes()); // fWide：UTF-16
    for path in paths {
        for unit in path.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// 解析 CF_HDROP 的內容。格式不對時回傳 None。
/// 非 UTF-16（fWide 為 0）的舊格式很少見，以 UTF-8（無效的位元組換成替代字元）解讀。
pub fn decode_hdrop(bytes: &[u8]) -> Option<Vec<String>> {
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let offset = u32_at(0)? as usize;
    let wide = u32_at(16)? != 0;
    let list = bytes.get(offset..)?;
    let mut paths = Vec::new();
    if wide {
        let units: Vec<u16> = list.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        for part in units.split(|&u| u == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf16_lossy(part));
        }
    } else {
        for part in list.split(|&b| b == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf8_lossy(part).into_owned());
        }
    }
    Some(paths)
}

/// 「Preferred DropEffect」的內容。檔案總管複製時寫的是「複製＋連結」，剪下時是「移動」。
pub fn encode_drop_effect(cut: bool) -> [u8; 4] {
    let effect = if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK };
    effect.to_le_bytes()
}

/// 只有「移動」而沒有「複製」時才算剪下；沒有這個格式時當成複製。
pub fn decode_drop_effect(bytes: Option<&[u8]>) -> bool {
    match bytes.and_then(|b| b.get(..4)) {
        Some(b) => {
            let effect = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            effect & DROPEFFECT_MOVE != 0 && effect & DROPEFFECT_COPY == 0
        }
        None => false,
    }
}

/// 把檔案放到剪貼簿。`owner` 是視窗代碼（Windows 的 HWND），沒有時傳 0。
pub fn write(files: &ClipFiles, owner: isize) -> io::Result<()> {
    platform::write(files, owner)
}

/// 讀取剪貼簿上的檔案；沒有檔案時回傳 None。
pub fn read(owner: isize) -> io::Result<Option<ClipFiles>> {
    platform::read(owner)
}

/// 剪下的檔案貼上後清空剪貼簿（檔案總管也是這樣），只在剪貼簿還是同一批檔案時才清。
pub fn clear_if_cut(paths: &[String], owner: isize) -> io::Result<()> {
    match read(owner)? {
        Some(current) if current.cut && current.paths == paths => platform::clear(owner),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
mod platform {
    use super::ClipFiles;
    use std::io;
    use std::sync::Mutex;

    static STORE: Mutex<Option<ClipFiles>> = Mutex::new(None);

    pub fn write(files: &ClipFiles, _owner: isize) -> io::Result<()> {
        *STORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(files.clone());
        Ok(())
    }

    pub fn read(_owner: isize) -> io::Result<Option<ClipFiles>> {
        Ok(STORE.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    pub fn clear(_owner: isize) -> io::Result<()> {
        *STORE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::{decode_drop_effect, decode_hdrop, encode_drop_effect, encode_hdrop, ClipFiles};
    use std::io;
    use std::ptr;
    use windows_sys::Win32::Foundation::{GlobalFree, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

    const CF_HDROP: u32 = 15;

    /// 開著的剪貼簿；離開時關閉。
    struct Open;

    impl Open {
        /// 剪貼簿可能正被別的程式開著，稍等幾次再放棄。
        fn new(owner: isize) -> io::Result<Self> {
            for _ in 0..20 {
                // SAFETY：owner 是本程式的視窗代碼或 0。
                if unsafe { OpenClipboard(owner as HWND) } != 0 {
                    return Ok(Open);
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(io::Error::other(format!("剪貼簿正被其他程式使用：{}", io::Error::last_os_error())))
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY：只有 Open::new 成功後才會建立 Open。
            unsafe { CloseClipboard() };
        }
    }

    fn drop_effect_format() -> u32 {
        let name: Vec<u16> = "Preferred DropEffect".encode_utf16().chain([0]).collect();
        // SAFETY：name 是以 NUL 結尾的 UTF-16 字串。
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    fn set(format: u32, bytes: &[u8]) -> io::Result<()> {
        // SAFETY：配置可移動的全域記憶體並在鎖定期間複製資料；交給剪貼簿後由系統負責釋放，失敗時自己釋放。
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let target = GlobalLock(handle) as *mut u8;
            if target.is_null() {
                GlobalFree(handle);
                return Err(io::Error::last_os_error());
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                let error = io::Error::last_os_error();
                GlobalFree(handle);
                return Err(error);
            }
        }
        Ok(())
    }

    fn get(format: u32) -> Option<Vec<u8>> {
        // SAFETY：剪貼簿已開啟；資料只在鎖定期間讀取並複製出來。
        unsafe {
            if IsClipboardFormatAvailable(format) == 0 {
                return None;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return None;
            }
            let size = GlobalSize(handle);
            let source = GlobalLock(handle) as *const u8;
            if source.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(source, size).to_vec();
            GlobalUnlock(handle);
            Some(bytes)
        }
    }

    pub fn write(files: &ClipFiles, owner: isize) -> io::Result<()> {
        let _open = Open::new(owner)?;
        // SAFETY：剪貼簿已開啟。
        if unsafe { EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        set(CF_HDROP, &encode_hdrop(&files.paths))?;
        set(drop_effect_format(), &encode_drop_effect(files.cut))
    }

    pub fn read(owner: isize) -> io::Result<Option<ClipFiles>> {
        let _open = Open::new(owner)?;
        let Some(list) = get(CF_HDROP) else { return Ok(None) };
        let paths = decode_hdrop(&list).unwrap_or_default();
        if paths.is_empty() {
            return Ok(None);
        }
        let cut = decode_drop_effect(get(drop_effect_format()).as_deref());
        Ok(Some(ClipFiles { paths, cut }))
    }

    pub fn clear(owner: isize) -> io::Result<()> {
        let _open = Open::new(owner)?;
        // SAFETY：剪貼簿已開啟。
        if unsafe { EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdrop_bytes_match_the_windows_layout() {
        let bytes = encode_hdrop(&["C:\\a.txt".to_string(), "D:\\報告".to_string()]);
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[4..16], &[0; 12]);
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes());
        // 第一個路徑的開頭與結尾的兩個 NUL
        assert_eq!(&bytes[20..24], &[b'C', 0, b':', 0]);
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
        let expected_len = 20 + ("C:\\a.txt".len() + 1) * 2 + ("D:\\報告".encode_utf16().count() + 1) * 2 + 2;
        assert_eq!(bytes.len(), expected_len);
    }

    #[test]
    fn hdrop_round_trips() {
        let paths = vec!["C:\\Users\\perry\\新增資料夾".to_string(), "\\\\server\\share\\x.pdf".to_string(), "C:\\😀.txt".to_string()];
        assert_eq!(decode_hdrop(&encode_hdrop(&paths)), Some(paths));
        assert_eq!(decode_hdrop(&encode_hdrop(&[])), Some(vec![]));
    }

    #[test]
    fn hdrop_from_other_programs() {
        // 標頭後面還有其他資料、清單位置不是 20 的情況
        let mut bytes = vec![0u8; 28];
        bytes[..4].copy_from_slice(&28u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
        for unit in "C:\\x".encode_utf16().chain([0, 0]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_hdrop(&bytes), Some(vec!["C:\\x".to_string()]));

        // 舊的 ANSI 格式
        let mut ansi = vec![0u8; 20];
        ansi[..4].copy_from_slice(&20u32.to_le_bytes());
        ansi.extend_from_slice(b"C:\\a.txt\0C:\\b.txt\0\0");
        assert_eq!(decode_hdrop(&ansi), Some(vec!["C:\\a.txt".to_string(), "C:\\b.txt".to_string()]));

        // 損壞的資料
        assert_eq!(decode_hdrop(&[1, 2, 3]), None);
        let mut bad = vec![0u8; 20];
        bad[..4].copy_from_slice(&999u32.to_le_bytes());
        assert_eq!(decode_hdrop(&bad), None);
        // 沒有結尾的 NUL 也不會讀超出範圍
        let mut open_ended = encode_hdrop(&["C:\\a".to_string()]);
        open_ended.truncate(open_ended.len() - 4);
        assert_eq!(decode_hdrop(&open_ended), Some(vec!["C:\\a".to_string()]));
    }

    #[test]
    fn drop_effect_tells_copy_from_cut() {
        assert!(decode_drop_effect(Some(&encode_drop_effect(true))));
        assert!(!decode_drop_effect(Some(&encode_drop_effect(false))));
        assert_eq!(encode_drop_effect(false), 5u32.to_le_bytes());
        assert_eq!(encode_drop_effect(true), 2u32.to_le_bytes());
        assert!(!decode_drop_effect(Some(&3u32.to_le_bytes())), "同時允許複製與移動時當成複製");
        assert!(!decode_drop_effect(None));
        assert!(!decode_drop_effect(Some(&[2, 0])));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_internal_clipboard_keeps_the_last_files() {
        let files = ClipFiles { paths: vec!["/tmp/a".into()], cut: true };
        write(&files, 0).unwrap();
        assert_eq!(read(0).unwrap(), Some(files.clone()));
        clear_if_cut(&["/tmp/other".into()], 0).unwrap();
        assert_eq!(read(0).unwrap(), Some(files.clone()));
        clear_if_cut(&files.paths, 0).unwrap();
        assert_eq!(read(0).unwrap(), None);
    }
}
