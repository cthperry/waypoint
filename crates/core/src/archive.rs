//! ZIP 壓縮檔：當成唯讀資料夾瀏覽、預覽清單、把裡面的項目解壓縮出來。
//!
//! 路徑寫法：壓縮檔路徑後面直接接內部路徑，例如 `C:\a\b.zip\inner\dir`。
//! 這樣麵包屑、上一層、路徑列都能照一般資料夾的方式運作。
//!
//! 安全原則：
//! - 壓縮檔內的名稱一律拆成單層名稱再組合，含 `..`、磁碟代號或絕對路徑的項目直接略過，
//!   解壓縮不會寫到目的地以外的地方。
//! - 解壓縮先寫到暫存名稱，全部成功才換成正式名稱；覆蓋時舊項目最後才被取代。
//! - 名稱不是 UTF-8 時改用 Big5（CP950）解讀，台灣常見的壓縮檔不會變成亂碼。

use crate::listing::{FileEntry, Listing};
use crate::transfer::{Job, Kind, Outcome, Policy, Progress};
use crate::{listing, paths};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const READ_ONLY: &str = "壓縮檔內為唯讀";

type Zip = zip::ZipArchive<BufReader<File>>;

/// 檔名是否為可以瀏覽的壓縮檔。
pub fn is_archive_name(name: &str) -> bool {
    name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".zip")
}

/// 路徑在壓縮檔中的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// 壓縮檔本身。
    pub archive: PathBuf,
    /// 壓縮檔內的路徑，一層一個名稱；空的表示壓縮檔根目錄。
    pub inner: Vec<String>,
}

/// 判斷路徑是否位於壓縮檔內（或就是壓縮檔本身）。一般存在的資料夾回傳 None。
pub fn locate(path: &Path) -> Option<Location> {
    let full = paths::normalize(path);
    if full.is_dir() {
        return None;
    }
    for ancestor in full.ancestors() {
        let Some(name) = ancestor.file_name() else { continue };
        if is_archive_name(&name.to_string_lossy()) && ancestor.is_file() {
            let rest = full.strip_prefix(ancestor).ok()?;
            let inner = rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return Some(Location { archive: ancestor.to_path_buf(), inner });
        }
    }
    None
}

/// 位於壓縮檔「內」的項目（不含壓縮檔本身）。
pub fn locate_inside(path: &Path) -> Option<Location> {
    locate(path).filter(|l| !l.inner.is_empty())
}

fn virtual_path(archive: &Path, parts: &[String]) -> PathBuf {
    let mut p = archive.to_path_buf();
    for part in parts {
        p.push(part);
    }
    p
}

/// 壓縮檔中的一個項目（已整理過名稱）。
#[derive(Debug, Clone)]
struct Item {
    index: usize,
    parts: Vec<String>,
    is_dir: bool,
    size: u64,
    compressed: u64,
    modified: Option<i64>,
    encrypted: bool,
}

fn open(archive: &Path) -> io::Result<Zip> {
    let file = File::open(archive)?;
    zip::ZipArchive::new(BufReader::new(file)).map_err(|e| io::Error::other(format!("無法讀取壓縮檔：{e}")))
}

fn zip_err(e: zip::result::ZipError) -> io::Error {
    io::Error::other(e.to_string())
}

/// 名稱是 UTF-8 就直接用，否則用 Big5（CP950）解讀。
fn decode_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::BIG5.decode_without_bom_handling(raw).0.into_owned(),
    }
}

/// 拆成單層名稱；不安全的名稱（`..`、絕對路徑、磁碟代號、NUL）回傳 None。
fn split_name(name: &str) -> Option<Vec<String>> {
    if name.contains('\0') || name.starts_with('/') || name.starts_with('\\') {
        return None;
    }
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains(':') => return None,
            p => parts.push(p.to_string()),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

/// ZIP 的時間沒有時區，視為本機時間。
fn zip_time(dt: zip::DateTime) -> Option<i64> {
    let month = time::Month::try_from(dt.month()).ok()?;
    let date = time::Date::from_calendar_date(dt.year() as i32, month, dt.day()).ok()?;
    let clock = time::Time::from_hms(dt.hour(), dt.minute(), dt.second()).ok()?;
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let stamp = time::PrimitiveDateTime::new(date, clock).assume_offset(offset);
    Some(stamp.unix_timestamp() * 1000)
}

fn read_items(zip: &Zip) -> Vec<Item> {
    let mut items = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let Ok(entry) = zip.by_index_data(index) else { continue };
        let raw = entry.name_raw();
        let Some(parts) = split_name(&decode_name(raw)) else { continue };
        let is_dir = entry.is_dir() || raw.ends_with(b"/") || raw.ends_with(b"\\");
        items.push(Item {
            index,
            parts,
            is_dir,
            size: if is_dir { 0 } else { entry.size() },
            compressed: if is_dir { 0 } else { entry.compressed_size() },
            modified: entry.last_modified().and_then(zip_time),
            encrypted: entry.encrypted(),
        });
    }
    items
}

fn starts_with(parts: &[String], prefix: &[String]) -> bool {
    parts.len() >= prefix.len() && parts[..prefix.len()] == *prefix
}

/// 壓縮檔內某個路徑是檔案、資料夾或不存在。
enum Node<'a> {
    File(&'a Item),
    Dir,
}

fn find<'a>(items: &'a [Item], inner: &[String]) -> Option<Node<'a>> {
    if inner.is_empty() {
        return Some(Node::Dir);
    }
    if let Some(file) = items.iter().find(|i| !i.is_dir && i.parts == inner) {
        return Some(Node::File(file));
    }
    items
        .iter()
        .any(|i| starts_with(&i.parts, inner) && (i.is_dir || i.parts.len() > inner.len()))
        .then_some(Node::Dir)
}

/// 列出壓縮檔內某一層，格式和一般資料夾相同。
pub fn list(location: &Location) -> io::Result<Listing> {
    let zip = open(&location.archive)?;
    let items = read_items(&zip);
    match find(&items, &location.inner) {
        Some(Node::Dir) => {}
        Some(Node::File(_)) => return Err(io::Error::new(io::ErrorKind::NotADirectory, "這不是資料夾")),
        None => return Err(io::Error::new(io::ErrorKind::NotFound, "壓縮檔內找不到這個資料夾")),
    }

    let depth = location.inner.len();
    let mut children: BTreeMap<String, FileEntry> = BTreeMap::new();
    for item in items.iter().filter(|i| i.parts.len() > depth && starts_with(&i.parts, &location.inner)) {
        let name = item.parts[depth].clone();
        let is_dir = item.is_dir || item.parts.len() > depth + 1;
        let direct = item.parts.len() == depth + 1;
        let existing = children.get(&name);
        // 已有同名資料夾時不讓檔案蓋掉；明確的資料夾項目可補上時間。
        if existing.is_some_and(|e| e.is_dir && (!is_dir || !direct)) {
            continue;
        }
        let path = virtual_path(&location.archive, &item.parts[..=depth]);
        children.insert(
            name.clone(),
            FileEntry {
                name,
                path: paths::to_string(&path),
                is_dir,
                is_link: false,
                hidden: false,
                size: if is_dir { None } else { Some(item.size) },
                modified: if direct { item.modified } else { None },
            },
        );
    }

    let mut entries: Vec<FileEntry> = children.into_values().collect();
    listing::sort(&mut entries);
    let full = virtual_path(&location.archive, &location.inner);
    Ok(Listing {
        path: paths::to_string(&full),
        parent: paths::parent(&full).map(|p| paths::to_string(&p)),
        crumbs: paths::breadcrumbs(&full),
        entries,
        archive: Some(paths::to_string(&location.archive)),
    })
}

/// 預覽用的壓縮檔內容清單。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub entries: Vec<SummaryEntry>,
    pub total_entries: usize,
    pub total_size: u64,
    pub total_compressed: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryEntry {
    /// 以 `/` 分隔的完整內部路徑。
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub compressed_size: u64,
    pub modified: Option<i64>,
}

pub fn summary(archive: &Path, limit: usize) -> io::Result<Summary> {
    let zip = open(archive)?;
    let items = read_items(&zip);
    let mut out = Summary {
        entries: Vec::new(),
        total_entries: items.len(),
        total_size: 0,
        total_compressed: 0,
        truncated: items.len() > limit,
    };
    for item in &items {
        out.total_size += item.size;
        out.total_compressed += item.compressed;
    }
    out.entries = items
        .iter()
        .take(limit)
        .map(|i| SummaryEntry {
            name: i.parts.join("/"),
            is_dir: i.is_dir,
            size: i.size,
            compressed_size: i.compressed,
            modified: i.modified,
        })
        .collect();
    Ok(out)
}

/// 壓縮檔內一個檔案的基本資料。
#[derive(Debug, Clone, Copy)]
pub struct EntryInfo {
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<i64>,
}

/// 查詢壓縮檔內的項目；資料夾回傳 size 0。
pub fn entry_info(location: &Location) -> io::Result<EntryInfo> {
    let zip = open(&location.archive)?;
    let items = read_items(&zip);
    match find(&items, &location.inner) {
        Some(Node::File(i)) => Ok(EntryInfo { is_dir: false, size: i.size, modified: i.modified }),
        Some(Node::Dir) => {
            let modified = items.iter().find(|i| i.is_dir && i.parts == location.inner).and_then(|i| i.modified);
            Ok(EntryInfo { is_dir: true, size: 0, modified })
        }
        None => Err(io::Error::new(io::ErrorKind::NotFound, "壓縮檔內找不到這個項目")),
    }
}

/// 讀取壓縮檔內檔案的開頭最多 cap 位元組。回傳內容與檔案完整大小。
pub fn read_prefix(location: &Location, cap: usize) -> io::Result<(Vec<u8>, u64)> {
    let mut zip = open(&location.archive)?;
    let items = read_items(&zip);
    let Some(Node::File(item)) = find(&items, &location.inner) else {
        return Err(io::Error::new(io::ErrorKind::NotFound, "壓縮檔內找不到這個檔案"));
    };
    if item.encrypted {
        return Err(io::Error::other("加密的項目無法預覽"));
    }
    let entry = zip.by_index(item.index).map_err(zip_err)?;
    let mut buf = Vec::with_capacity(cap.min(item.size as usize));
    entry.take(cap as u64).read_to_end(&mut buf)?;
    Ok((buf, item.size))
}

/// 把壓縮檔內的一個檔案解壓縮到 dir 底下（保留原檔名），回傳寫出的路徑。
/// 檔案超過 max_size 時回傳錯誤，避免預覽時意外寫出巨大的檔案。
pub fn extract_file_to(location: &Location, dir: &Path, max_size: u64) -> io::Result<PathBuf> {
    let mut zip = open(&location.archive)?;
    let items = read_items(&zip);
    let Some(Node::File(item)) = find(&items, &location.inner) else {
        return Err(io::Error::new(io::ErrorKind::NotFound, "壓縮檔內找不到這個檔案"));
    };
    if item.size > max_size {
        return Err(io::Error::other("檔案太大，請先解壓縮再開啟"));
    }
    let item = item.clone();
    fs::create_dir_all(dir)?;
    let target = dir.join(item.parts.last().expect("名稱不會是空的"));
    write_item(&mut zip, &item, &target, &AtomicBool::new(false))?;
    Ok(target)
}

fn write_item(zip: &mut Zip, item: &Item, target: &Path, cancel: &AtomicBool) -> io::Result<()> {
    if item.encrypted {
        return Err(io::Error::other(format!("{} 有加密，無法解壓縮", item.parts.join("/"))));
    }
    let mut entry = zip.by_index(item.index).map_err(zip_err)?;
    let mut out = File::create(target)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
        }
        let n = entry.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
    }
    if let Some(ms) = item.modified {
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms.max(0) as u64);
        let _ = out.set_modified(when);
    }
    Ok(())
}

/// 把 prefix 底下的所有項目解壓縮到 out_dir（out_dir 對應 prefix 本身）。
fn extract_tree(zip: &mut Zip, items: &[Item], prefix: &[String], out_dir: &Path, cancel: &AtomicBool) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    for item in items.iter().filter(|i| i.parts.len() > prefix.len() && starts_with(&i.parts, prefix)) {
        let mut target = out_dir.to_path_buf();
        for part in &item.parts[prefix.len()..] {
            target.push(part);
        }
        if item.is_dir {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            write_item(zip, item, &target, cancel)?;
        }
    }
    Ok(())
}

fn staging_name(dest: &Path) -> PathBuf {
    dest.join(format!(".pfm-extract-{}", uuid::Uuid::new_v4().simple()))
}

fn remove_any(path: &Path) {
    let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
}

/// 把暫存結果放到 target；overwrite 時先把舊項目改名備份，成功後才刪除。
fn put_in_place(staging: &Path, target: &Path, overwrite: bool) -> io::Result<()> {
    if overwrite && paths::exists(target) {
        let backup = target.with_file_name(format!(".pfm-backup-{}", uuid::Uuid::new_v4().simple()));
        fs::rename(target, &backup)?;
        if let Err(e) = fs::rename(staging, target) {
            let _ = fs::rename(&backup, target);
            return Err(e);
        }
        remove_any(&backup);
        Ok(())
    } else {
        fs::rename(staging, target)
    }
}

/// 檢查複製／移動作業是否牽涉壓縮檔。
/// 回傳 Ok(true) 表示要從壓縮檔解壓縮；Err 是不允許的操作（例如放進壓縮檔、從壓縮檔移出）。
pub fn classify(job: &Job) -> Result<bool, String> {
    if locate(Path::new(&job.destination)).is_some() {
        return Err(format!("{READ_ONLY}，無法放入檔案"));
    }
    let inside = job.sources.iter().filter(|s| locate_inside(Path::new(s)).is_some()).count();
    if inside == 0 {
        return Ok(false);
    }
    if job.kind == Kind::Move {
        return Err(format!("{READ_ONLY}，只能用複製（F5）解壓縮出來"));
    }
    if inside != job.sources.len() {
        return Err("無法同時複製壓縮檔內外的項目".into());
    }
    Ok(true)
}

/// 從壓縮檔複製時，目的地已有幾個同名項目。
pub fn count_conflicts(job: &Job) -> usize {
    let dest = Path::new(&job.destination);
    job.sources
        .iter()
        .filter_map(|s| locate_inside(Path::new(s)))
        .filter(|l| paths::exists(&dest.join(l.inner.last().expect("壓縮檔內的路徑不會是空的"))))
        .count()
}

/// 把壓縮檔內的項目複製（解壓縮）到 job.destination，衝突處理方式和一般複製相同。
pub fn run(job: &Job, mut progress: impl FnMut(Progress), cancel: &AtomicBool) -> Outcome {
    let mut outcome = Outcome::default();
    let dest = paths::normalize(Path::new(&job.destination));
    let total = job.sources.len();
    let mut cache: Option<(PathBuf, Zip, Vec<Item>)> = None;

    for (done, raw) in job.sources.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        let Some(location) = locate_inside(Path::new(raw)) else {
            outcome.errors.push(format!("{raw}：不在壓縮檔內"));
            continue;
        };
        let name = location.inner.last().expect("壓縮檔內的路徑不會是空的").clone();
        progress(Progress { done, total, current: Some(name.clone()) });

        if cache.as_ref().is_none_or(|(p, _, _)| *p != location.archive) {
            match open(&location.archive) {
                Ok(zip) => {
                    let items = read_items(&zip);
                    cache = Some((location.archive.clone(), zip, items));
                }
                Err(e) => {
                    outcome.errors.push(format!("{name}：{e}"));
                    continue;
                }
            }
        }
        let (_, zip, items) = cache.as_mut().expect("剛剛已開啟");

        match extract_one(zip, items, &location.inner, &dest, &name, job.policy, cancel) {
            Ok(true) => outcome.succeeded += 1,
            Ok(false) => outcome.skipped += 1,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                outcome.cancelled = true;
                break;
            }
            Err(e) => outcome.errors.push(format!("{name}：{e}")),
        }
    }

    progress(Progress { done: total, total, current: None });
    outcome
}

fn extract_one(
    zip: &mut Zip,
    items: &[Item],
    inner: &[String],
    dest: &Path,
    name: &str,
    policy: Policy,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    let node = find(items, inner).ok_or_else(|| io::Error::other("壓縮檔內找不到這個項目。"))?;
    let is_dir = matches!(node, Node::Dir);
    let mut target = dest.join(name);
    let mut overwrite = false;
    if paths::exists(&target) {
        match policy {
            Policy::Skip => return Ok(false),
            Policy::KeepBoth => target = dest.join(paths::unique_name(dest, name, is_dir)),
            Policy::Overwrite => overwrite = true,
        }
    }

    let staging = staging_name(dest);
    let result = match node {
        Node::File(item) => write_item(zip, item, &staging, cancel),
        Node::Dir => extract_tree(zip, items, inner, &staging, cancel),
    }
    .and_then(|()| put_in_place(&staging, &target, overwrite));
    if result.is_err() {
        remove_any(&staging);
    }
    result.map(|()| true)
}

/// 「解壓縮到另一側」：把整個壓縮檔解到 dest 底下以壓縮檔名稱命名的新資料夾，回傳資料夾名稱。
pub fn extract_all(archive: &Path, dest: &Path, cancel: &AtomicBool) -> io::Result<String> {
    if locate(dest).is_some() {
        return Err(io::Error::other(format!("{READ_ONLY}，無法放入檔案")));
    }
    let mut zip = open(archive)?;
    let items = read_items(&zip);
    let file_name = paths::display_name(archive);
    let stem = paths::split_extension(&file_name).0.to_string();
    let staging = staging_name(dest);
    let result = extract_tree(&mut zip, &items, &[], &staging, cancel).and_then(|()| {
        let folder = paths::unique_name(dest, &stem, true);
        fs::rename(&staging, dest.join(&folder)).map(|()| folder)
    });
    if result.is_err() {
        remove_any(&staging);
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    /// 建立測試用壓縮檔：名稱結尾是 `/` 的視為資料夾項目。
    pub(crate) fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(File::create(path).unwrap());
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).unwrap());
        for (name, data) in files {
            if name.ends_with('/') {
                writer.add_directory(*name, options).unwrap();
            } else {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap();
    }

    fn sample(dir: &Path) -> PathBuf {
        let zip = dir.join("sample.zip");
        make_zip(
            &zip,
            &[
                ("readme.txt", b"hello"),
                ("docs/", b""),
                ("docs/a.md", b"# A"),
                ("docs/deep/b.txt", b"bbb"),
                ("src/main.rs", b"fn main() {}"),
                ("../evil.txt", b"nope"),
            ],
        );
        zip
    }

    fn names(listing: &Listing) -> Vec<&str> {
        listing.entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn archive_names_are_recognised() {
        assert!(is_archive_name("a.zip"));
        assert!(is_archive_name("A.ZIP"));
        assert!(!is_archive_name(".zip"));
        assert!(!is_archive_name("zip"));
        assert!(!is_archive_name("a.zip.txt"));
        assert!(!is_archive_name("壓.zi"));
    }

    #[test]
    fn locate_splits_archive_and_inner_path() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        assert_eq!(locate(tmp.path()), None);
        assert_eq!(locate(&tmp.path().join("plain.txt")), None);
        let root = locate(&zip).unwrap();
        assert!(root.inner.is_empty());
        assert!(locate_inside(&zip).is_none());
        let inner = locate(&zip.join("docs").join("deep")).unwrap();
        assert_eq!(paths::normalize(&inner.archive), paths::normalize(&zip));
        assert_eq!(inner.inner, ["docs", "deep"]);
        // 名稱是 .zip 的真正資料夾不算壓縮檔。
        fs::create_dir(tmp.path().join("folder.zip")).unwrap();
        assert_eq!(locate(&tmp.path().join("folder.zip").join("x")), None);
    }

    #[test]
    fn lists_archive_levels_like_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let root = listing::list(&zip, false).unwrap();
        assert_eq!(names(&root), ["docs", "src", "readme.txt"]);
        assert!(root.archive.is_some());
        assert_eq!(root.entries[2].size, Some(5));
        assert!(root.entries[2].modified.is_some());
        assert_eq!(root.parent.as_deref(), Some(paths::to_string(&paths::normalize(tmp.path())).as_str()));
        assert_eq!(root.crumbs.last().unwrap().label, "sample.zip");

        let docs = listing::list(&zip.join("docs"), false).unwrap();
        assert_eq!(names(&docs), ["deep", "a.md"]);
        assert_eq!(docs.entries[1].path, paths::to_string(&paths::normalize(&zip.join("docs").join("a.md"))));
        assert_eq!(docs.crumbs.last().unwrap().label, "docs");
        assert_eq!(docs.parent.as_deref(), Some(paths::to_string(&paths::normalize(&zip)).as_str()));

        assert!(listing::list(&zip.join("missing"), false).is_err());
        assert!(listing::list(&zip.join("readme.txt"), false).is_err());
    }

    #[test]
    fn unsafe_names_are_ignored() {
        assert_eq!(split_name("../x"), None);
        assert_eq!(split_name("/etc/passwd"), None);
        assert_eq!(split_name("C:\\x"), None);
        assert_eq!(split_name("a\\b/./c"), Some(vec!["a".into(), "b".into(), "c".into()]));
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        assert_eq!(summary(&zip, 100).unwrap().total_entries, 5);
    }

    #[test]
    fn big5_names_are_decoded() {
        let (bytes, _, _) = encoding_rs::BIG5.encode("報告.txt");
        assert_eq!(decode_name(&bytes), "報告.txt");
        assert_eq!(decode_name("中文.txt".as_bytes()), "中文.txt");
    }

    #[test]
    fn summary_reports_sizes_and_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let s = summary(&zip, 2).unwrap();
        assert_eq!(s.entries.len(), 2);
        assert!(s.truncated);
        assert_eq!(s.total_size, 5 + 3 + 3 + 12);
        assert_eq!(s.entries[0].name, "readme.txt");
        assert!(s.entries[1].is_dir);
    }

    #[test]
    fn reads_prefix_and_extracts_single_file() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let loc = locate(&zip.join("src").join("main.rs")).unwrap();
        let (bytes, size) = read_prefix(&loc, 4).unwrap();
        assert_eq!(bytes, b"fn m");
        assert_eq!(size, 12);
        let out = extract_file_to(&loc, &tmp.path().join("cache"), 1024).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"fn main() {}");
        assert!(extract_file_to(&loc, &tmp.path().join("cache2"), 3).is_err());
        let info = entry_info(&locate(&zip.join("docs")).unwrap()).unwrap();
        assert!(info.is_dir);
    }

    fn job(kind: Kind, sources: Vec<PathBuf>, dest: &Path, policy: Policy) -> Job {
        Job {
            kind,
            sources: sources.iter().map(|p| paths::to_string(p)).collect(),
            destination: paths::to_string(dest),
            policy,
            verify: false,
        }
    }

    #[test]
    fn classify_allows_copy_out_only() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        let inside = zip.join("readme.txt");
        assert_eq!(classify(&job(Kind::Copy, vec![inside.clone()], &out, Policy::KeepBoth)), Ok(true));
        assert!(classify(&job(Kind::Move, vec![inside.clone()], &out, Policy::KeepBoth)).is_err());
        assert!(classify(&job(Kind::Copy, vec![out.clone()], &zip.join("docs"), Policy::KeepBoth)).is_err());
        // 複製壓縮檔本身是一般複製。
        assert_eq!(classify(&job(Kind::Copy, vec![zip.clone()], &out, Policy::KeepBoth)), Ok(false));
    }

    #[test]
    fn copies_files_and_folders_out_of_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        let j = job(Kind::Copy, vec![zip.join("readme.txt"), zip.join("docs")], &out, Policy::KeepBoth);
        let result = run(&j, |_| {}, &AtomicBool::new(false));
        assert_eq!(result.succeeded, 2, "{:?}", result.errors);
        assert_eq!(fs::read(out.join("readme.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(out.join("docs").join("a.md")).unwrap(), b"# A");
        assert_eq!(fs::read(out.join("docs").join("deep").join("b.txt")).unwrap(), b"bbb");
        assert!(!tmp.path().join("evil.txt").exists());
        let leftovers: Vec<_> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 2, "沒有留下暫存資料夾：{leftovers:?}");

        // 衝突：保留兩者、略過、覆蓋。
        assert_eq!(count_conflicts(&j), 2);
        let again = run(&j, |_| {}, &AtomicBool::new(false));
        assert_eq!(again.succeeded, 2);
        assert!(out.join("readme - 複本.txt").exists());
        assert!(out.join("docs - 複本").join("a.md").exists());

        fs::write(out.join("readme.txt"), "old").unwrap();
        let skip = job(Kind::Copy, vec![zip.join("readme.txt")], &out, Policy::Skip);
        assert_eq!(run(&skip, |_| {}, &AtomicBool::new(false)).skipped, 1);
        assert_eq!(fs::read(out.join("readme.txt")).unwrap(), b"old");
        let overwrite = job(Kind::Copy, vec![zip.join("readme.txt")], &out, Policy::Overwrite);
        assert_eq!(run(&overwrite, |_| {}, &AtomicBool::new(false)).succeeded, 1);
        assert_eq!(fs::read(out.join("readme.txt")).unwrap(), b"hello");
    }

    #[test]
    fn cancelled_extraction_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        let j = job(Kind::Copy, vec![zip.join("docs")], &out, Policy::KeepBoth);
        let result = run(&j, |_| {}, &AtomicBool::new(true));
        assert!(result.cancelled);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn extract_all_creates_folder_named_after_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = sample(tmp.path());
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        let folder = extract_all(&zip, &out, &AtomicBool::new(false)).unwrap();
        assert_eq!(folder, "sample");
        assert_eq!(fs::read(out.join("sample").join("src").join("main.rs")).unwrap(), b"fn main() {}");
        assert_eq!(extract_all(&zip, &out, &AtomicBool::new(false)).unwrap(), "sample - 複本");
        assert!(extract_all(&zip, &zip, &AtomicBool::new(false)).is_err());
    }
}
