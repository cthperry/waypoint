//! 列出可以切換的磁碟（Windows 的 A:～Z:；其他平台給根目錄與家目錄）。

use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// 根路徑，例如 `C:\`。
    pub path: String,
    /// 磁碟標籤；沒有或讀不到時為空字串。
    pub label: String,
    /// fixed、removable、network、cdrom、ram 或 other。
    pub kind: &'static str,
    /// 總容量與可用空間（位元組）；沒有放入媒體時為 None。
    pub total: Option<u64>,
    pub free: Option<u64>,
}

/// 依字母順序列出磁碟。
pub fn list() -> Vec<Drive> {
    #[cfg(windows)]
    {
        let found = windows::list();
        if !found.is_empty() {
            return found;
        }
    }
    let mut out = vec![Drive { path: "/".into(), label: String::new(), kind: "fixed", total: None, free: None }];
    if let Some(home) = crate::paths::home_dir() {
        let home = crate::paths::to_string(&home);
        if home != "/" && Path::new(&home).is_dir() {
            out.push(Drive { path: home, label: "家目錄".into(), kind: "fixed", total: None, free: None });
        }
    }
    out
}

#[cfg(windows)]
mod windows {
    use super::Drive;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows_sys::Win32::System::WindowsProgramming::{
        DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn list() -> Vec<Drive> {
        // SAFETY: 沒有參數。
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| {
                let path = format!("{}:\\", (b'A' + i) as char);
                let root = wide(&path);
                // SAFETY: root 以 0 結尾。
                let kind = match unsafe { GetDriveTypeW(root.as_ptr()) } {
                    DRIVE_FIXED => "fixed",
                    DRIVE_REMOVABLE => "removable",
                    DRIVE_REMOTE => "network",
                    DRIVE_CDROM => "cdrom",
                    DRIVE_RAMDISK => "ram",
                    _ => "other",
                };
                let (mut free, mut total) = (0u64, 0u64);
                // SAFETY: 輸出指標指向本地變數；沒有媒體時回傳 0。
                let ready = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) } != 0;
                let mut label = String::new();
                if ready {
                    let mut buf = [0u16; 261];
                    // SAFETY: buf 長度如實傳入，其他輸出可為 null。
                    let ok = unsafe {
                        GetVolumeInformationW(
                            root.as_ptr(),
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            0,
                        )
                    } != 0;
                    if ok {
                        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                        label = String::from_utf16_lossy(&buf[..end]);
                    }
                }
                Drive { path, label, kind, total: ready.then_some(total), free: ready.then_some(free) }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_at_least_one_existing_root() {
        let drives = list();
        assert!(!drives.is_empty());
        for d in &drives {
            assert!(Path::new(&d.path).is_dir(), "{} 應該存在", d.path);
        }
        #[cfg(windows)]
        assert!(drives.iter().any(|d| d.path.eq_ignore_ascii_case("C:\\") && d.total.is_some()));
    }
}
