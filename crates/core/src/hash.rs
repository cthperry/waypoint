//! SHA-256 雜湊：計算單一檔案、比對兩個檔案或資料夾的內容是否完全相同。
//!
//! 每讀一塊就檢查是否已取消，大檔案也能很快停下來；進度以位元組回報。

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 1024 * 1024;

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "已取消")
}

/// 計算檔案的 SHA-256，回傳小寫十六進位字串。`on_bytes` 每讀一塊就收到該塊的位元組數。
pub fn sha256_file(path: &Path, cancel: &AtomicBool, mut on_bytes: impl FnMut(u64)) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        on_bytes(n as u64);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// 兩個項目的內容是否完全相同：檔案比對雜湊，資料夾逐一比對裡面的每個項目（名稱也要一致）。
/// 連結資料夾只比對連結目標，不跟進去。
pub fn same_content(a: &Path, b: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let ma = fs::symlink_metadata(a)?;
    let mb = fs::symlink_metadata(b)?;
    if ma.file_type().is_symlink() || mb.file_type().is_symlink() {
        if ma.file_type().is_symlink() && mb.file_type().is_symlink() {
            return Ok(fs::read_link(a)? == fs::read_link(b)?);
        }
        // 一邊是連結、另一邊不是：跟著連結比對實際內容。
        return same_resolved(a, b, cancel);
    }
    if ma.is_dir() != mb.is_dir() {
        return Ok(false);
    }
    if !ma.is_dir() {
        if ma.len() != mb.len() {
            return Ok(false);
        }
        return Ok(sha256_file(a, cancel, |_| {})? == sha256_file(b, cancel, |_| {})?);
    }
    let names = |dir: &Path| -> io::Result<Vec<std::ffi::OsString>> {
        let mut v: Vec<_> = fs::read_dir(dir)?.map(|e| e.map(|e| e.file_name())).collect::<io::Result<_>>()?;
        v.sort();
        Ok(v)
    };
    let (na, nb) = (names(a)?, names(b)?);
    if na != nb {
        return Ok(false);
    }
    for name in na {
        if !same_content(&a.join(&name), &b.join(&name), cancel)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_resolved(a: &Path, b: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let (ma, mb) = (fs::metadata(a)?, fs::metadata(b)?);
    if ma.is_dir() || mb.is_dir() {
        return Ok(ma.is_dir() && mb.is_dir() && fs::canonicalize(a)? == fs::canonicalize(b)?);
    }
    Ok(ma.len() == mb.len() && sha256_file(a, cancel, |_| {})? == sha256_file(b, cancel, |_| {})?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn known_digests() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty");
        let abc = tmp.path().join("abc");
        fs::write(&empty, "").unwrap();
        fs::write(&abc, "abc").unwrap();
        assert_eq!(
            sha256_file(&empty, &no_cancel(), |_| {}).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_file(&abc, &no_cancel(), |_| {}).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn progress_adds_up_and_cancel_stops() {
        let tmp = tempfile::tempdir().unwrap();
        let big = tmp.path().join("big");
        fs::write(&big, vec![7u8; CHUNK * 2 + 10]).unwrap();
        let mut seen = 0;
        sha256_file(&big, &no_cancel(), |n| seen += n).unwrap();
        assert_eq!(seen, (CHUNK * 2 + 10) as u64);
        let err = sha256_file(&big, &AtomicBool::new(true), |_| {}).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn compares_files_and_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        for d in [&a, &b] {
            fs::create_dir_all(d.join("sub")).unwrap();
            fs::write(d.join("x.txt"), "same").unwrap();
            fs::write(d.join("sub").join("y.txt"), "same too").unwrap();
        }
        assert!(same_content(&a, &b, &no_cancel()).unwrap());
        assert!(same_content(&a.join("x.txt"), &b.join("x.txt"), &no_cancel()).unwrap());

        fs::write(b.join("sub").join("y.txt"), "SAME TOO").unwrap();
        assert!(!same_content(&a, &b, &no_cancel()).unwrap());

        fs::write(b.join("sub").join("y.txt"), "same too").unwrap();
        fs::write(b.join("extra.txt"), "").unwrap();
        assert!(!same_content(&a, &b, &no_cancel()).unwrap());
        assert!(!same_content(&a.join("x.txt"), &b, &no_cancel()).unwrap());
    }
}
