//! 找出正在使用某個檔案的程式（Windows 的 Restart Manager），刪除失敗時告訴使用者是誰鎖住了檔案。

use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Holder {
    pub pid: u32,
    /// 程式名稱（例如「Microsoft Word」）。
    pub name: String,
}

/// 正在使用這個檔案的程式；查不到或不是 Windows 時回傳空清單。
pub fn holders(path: &Path) -> Vec<Holder> {
    platform::holders(path)
}

#[cfg(not(windows))]
mod platform {
    use super::Holder;
    use std::path::Path;

    pub fn holders(_path: &Path) -> Vec<Holder> {
        Vec::new()
    }
}

#[cfg(windows)]
mod platform {
    use super::Holder;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::RestartManager::{
        RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY, RM_PROCESS_INFO,
    };

    /// 開著的 Restart Manager 工作階段；離開時結束。
    struct Session(u32);

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY：只在 RmStartSession 成功後建立。
            unsafe { RmEndSession(self.0) };
        }
    }

    pub fn holders(path: &Path) -> Vec<Holder> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut handle = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // SAFETY：key 的長度符合 CCH_RM_SESSION_KEY + 1 的要求。
        if unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) } != ERROR_SUCCESS {
            return Vec::new();
        }
        let session = Session(handle);
        let files = [wide.as_ptr()];
        // SAFETY：files 指向以 NUL 結尾的路徑，在呼叫期間有效。
        if unsafe { RmRegisterResources(session.0, 1, files.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) } != ERROR_SUCCESS {
            return Vec::new();
        }

        let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
        for _ in 0..3 {
            let mut needed = 0u32;
            let mut count = infos.len() as u32;
            let mut reasons = 0u32;
            // SAFETY：infos 的長度等於 count；系統最多寫入 count 筆。
            let result = unsafe { RmGetList(session.0, &mut needed, &mut count, infos.as_mut_ptr(), &mut reasons) };
            match result {
                ERROR_SUCCESS => {
                    infos.truncate(count as usize);
                    return infos.iter().map(to_holder).collect();
                }
                ERROR_MORE_DATA => infos.resize_with(needed as usize, RM_PROCESS_INFO::default),
                _ => return Vec::new(),
            }
        }
        Vec::new()
    }

    fn to_holder(info: &RM_PROCESS_INFO) -> Holder {
        let len = info.strAppName.iter().position(|&c| c == 0).unwrap_or(info.strAppName.len());
        Holder { pid: info.Process.dwProcessId, name: String::from_utf16_lossy(&info.strAppName[..len]) }
    }
}
