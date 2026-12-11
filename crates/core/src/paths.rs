//! 路徑處理：正規化、上一層、麵包屑、同名判斷、不重複名稱、輸入展開。

use serde::Serialize;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

/// 轉成絕對路徑並去掉 `.`、`..` 與結尾的分隔符號（只做字面處理，不解開連結）。
pub fn normalize(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 上一層資料夾；已在磁碟根目錄時回傳 None。
pub fn parent(path: &Path) -> Option<PathBuf> {
    normalize(path).parent().map(Path::to_path_buf)
}

/// 路徑列用的麵包屑，從根目錄排到目前資料夾。
pub fn breadcrumbs(path: &Path) -> Vec<Crumb> {
    let full = normalize(path);
    let mut crumbs: Vec<Crumb> = full
        .ancestors()
        .map(|p| Crumb {
            label: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| to_string(p)),
            path: to_string(p),
        })
        .collect();
    crumbs.reverse();
    crumbs
}

/// 是否為磁碟根目錄（或 Unix 的 /）。
pub fn is_root(path: &Path) -> bool {
    normalize(path).parent().is_none()
}

/// 分頁標題用的名稱：資料夾名稱，根目錄則用整個路徑。
pub fn display_name(path: &Path) -> String {
    let full = normalize(path);
    full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| to_string(&full))
}

fn key(path: &Path) -> String {
    let s = to_string(&normalize(path));
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// 兩個路徑是否指向同一個位置（Windows 不分大小寫）。
pub fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// child 是否等於 parent 或位於 parent 之下。
pub fn is_same_or_inside(child: &Path, parent: &Path) -> bool {
    let c = key(child);
    let mut p = key(parent);
    if c == p {
        return true;
    }
    if !p.ends_with(std::path::MAIN_SEPARATOR) {
        p.push(std::path::MAIN_SEPARATOR);
    }
    c.starts_with(&p)
}

/// 和 is_same_or_inside 相同，但也把連結資料夾（junction / symlink）解成實際位置再比一次，
/// 避免透過別名把資料夾放進自己裡面。
pub fn is_same_or_inside_resolved(child: &Path, parent: &Path) -> bool {
    if is_same_or_inside(child, parent) {
        return true;
    }
    match (dunce::canonicalize(child), dunce::canonicalize(parent)) {
        (Ok(c), Ok(p)) => is_same_or_inside(&c, &p),
        _ => false,
    }
}

/// 項目是否存在；壞掉的連結也算存在，避免覆蓋。
pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 目的地已有同名項目時，產生「名稱 - 複本」、「名稱 - 複本 (2)」…這類不重複的名稱。
pub fn unique_name(directory: &Path, name: &str, is_dir: bool) -> String {
    if !exists(&directory.join(name)) {
        return name.to_string();
    }
    let (stem, ext) = if is_dir { (name, "") } else { split_extension(name) };
    let mut candidate = format!("{stem} - 複本{ext}");
    let mut n = 2;
    while exists(&directory.join(&candidate)) {
        candidate = format!("{stem} - 複本 ({n}){ext}");
        n += 1;
    }
    candidate
}

/// 把檔名拆成主檔名與副檔名（含句點）。開頭的句點不算副檔名，例如 `.gitignore`。
pub fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// 路徑列輸入：去掉引號與空白，展開 %VAR% 與開頭的 ~。
pub fn expand_input(input: &str) -> PathBuf {
    let trimmed = input.trim().trim_matches('"').trim();
    let mut out = String::new();
    let mut rest = trimmed;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);

    if out == "~" || out.starts_with("~/") || out.starts_with("~\\") {
        if let Some(home) = home_dir() {
            return home.join(out[1..].trim_start_matches(['/', '\\']));
        }
    }
    PathBuf::from(out)
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn normalize_removes_dot_segments() {
        let base = std::env::temp_dir();
        let messy = base.join("a").join(".").join("b").join("..").join("c");
        assert_eq!(normalize(&messy), normalize(&base.join("a").join("c")));
    }

    #[test]
    fn breadcrumbs_run_from_root_to_folder() {
        let base = normalize(&std::env::temp_dir()).join("x").join("y");
        let crumbs = breadcrumbs(&base);
        assert_eq!(crumbs.last().unwrap().label, "y");
        assert_eq!(crumbs[crumbs.len() - 2].label, "x");
        assert!(parent(Path::new(&crumbs[0].path)).is_none());
    }

    #[test]
    fn inside_check_does_not_match_sibling_prefixes() {
        let base = std::env::temp_dir();
        assert!(is_same_or_inside(&base.join("a").join("b"), &base.join("a")));
        assert!(is_same_or_inside(&base.join("a"), &base.join("a")));
        assert!(!is_same_or_inside(&base.join("ab"), &base.join("a")));
    }

    #[test]
    fn unique_name_adds_copy_suffix() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "").unwrap();
        assert_eq!(unique_name(tmp.path(), "a.txt", false), "a - 複本.txt");
        fs::write(tmp.path().join("a - 複本.txt"), "").unwrap();
        assert_eq!(unique_name(tmp.path(), "a.txt", false), "a - 複本 (2).txt");
        assert_eq!(unique_name(tmp.path(), "b.txt", false), "b.txt");
        fs::create_dir(tmp.path().join("v1.0")).unwrap();
        assert_eq!(unique_name(tmp.path(), "v1.0", true), "v1.0 - 複本");
    }

    #[test]
    fn split_extension_keeps_dotfiles_whole() {
        assert_eq!(split_extension("report.final.pdf"), ("report.final", ".pdf"));
        assert_eq!(split_extension(".gitignore"), (".gitignore", ""));
        assert_eq!(split_extension("README"), ("README", ""));
    }

    #[test]
    fn expand_input_handles_variables_quotes_and_home() {
        std::env::set_var("PFM_TEST_DIR", "/data");
        assert_eq!(expand_input(" \"%PFM_TEST_DIR%/logs\" "), PathBuf::from("/data/logs"));
        assert_eq!(expand_input("%NOPE_NOT_SET%/x"), PathBuf::from("%NOPE_NOT_SET%/x"));
        assert_eq!(expand_input("100%"), PathBuf::from("100%"));
        if let Some(home) = home_dir() {
            assert_eq!(expand_input("~/docs"), home.join("docs"));
        }
    }
}
