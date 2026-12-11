//! 批次改名：依規則算出新名稱並先檢查問題；套用時兩段式改名，失敗全部還原，也可以復原。

use crate::paths;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CaseMode {
    #[default]
    Keep,
    Lower,
    Upper,
}

/// 批次改名規則。只改主檔名，副檔名維持不變（資料夾則改整個名稱）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    pub find: String,
    pub replace: String,
    pub use_regex: bool,
    pub prefix: String,
    pub suffix: String,
    pub add_number: bool,
    pub start_number: u64,
    pub number_width: usize,
    pub number_separator: String,
    pub case: CaseMode,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            use_regex: false,
            prefix: String::new(),
            suffix: String::new(),
            add_number: false,
            start_number: 1,
            number_width: 3,
            number_separator: "_".into(),
            case: CaseMode::Keep,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub directory: String,
    pub old_name: String,
    pub new_name: String,
    pub problem: Option<String>,
}

impl PlanItem {
    pub fn old_path(&self) -> PathBuf {
        Path::new(&self.directory).join(&self.old_name)
    }
    pub fn new_path(&self) -> PathBuf {
        Path::new(&self.directory).join(&self.new_name)
    }
    pub fn changed(&self) -> bool {
        self.old_name != self.new_name
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub items: Vec<PlanItem>,
    pub changed: usize,
    pub problems: usize,
    pub can_apply: bool,
}

impl Plan {
    fn new(items: Vec<PlanItem>) -> Self {
        let changed = items.iter().filter(|i| i.changed()).count();
        let problems = items.iter().filter(|i| i.problem.is_some()).count();
        Self { can_apply: changed > 0 && problems == 0, changed, problems, items }
    }
}

/// 已完成的改名紀錄，用來復原。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub applied: Vec<PlanItem>,
}

const INVALID_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

fn name_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

fn path_key(path: &Path) -> String {
    name_key(&paths::to_string(path))
}

/// Windows 保留的裝置名稱（CON、NUL、COM1 等），不論後面接什麼副檔名都不能用。
pub fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|rest| {
                matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            })
        })
}

/// 檢查單一名稱本身是否能用（空白、非法字元、結尾句點或空白、保留的裝置名稱）。
pub fn name_problem(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        Some("名稱不能空白")
    } else if name.chars().any(|c| INVALID_CHARS.contains(&c) || (c as u32) < 32) {
        Some("含有不允許的字元")
    } else if name.ends_with('.') || name.ends_with(' ') {
        Some("名稱結尾不能是句點或空白")
    } else if is_reserved_device_name(name) {
        Some("是 Windows 保留的裝置名稱")
    } else {
        None
    }
}

/// 單一項目改名（清單上直接改名用）。名稱有問題或已有同名項目時拒絕；只改大小寫可以。
/// 回傳改名後的紀錄，供復原使用；名稱沒變時回傳 None。
pub fn rename_one(path: &Path, new_name: &str) -> io::Result<Option<PlanItem>> {
    let full = paths::normalize(path);
    let old_name = full.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| io::Error::other("不能改名磁碟根目錄。"))?;
    let directory = full.parent().map(paths::to_string).unwrap_or_default();
    if !paths::exists(&full) {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("找不到「{old_name}」，可能已被移動或刪除。")));
    }
    if new_name == old_name {
        return Ok(None);
    }
    if let Some(problem) = name_problem(new_name) {
        let message = if new_name.trim().is_empty() { problem.to_string() } else { format!("{problem}：「{new_name}」") };
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    }
    let item = PlanItem { directory, old_name, new_name: new_name.to_string(), problem: None };
    let case_only = name_key(&item.old_name) == name_key(new_name);
    if !case_only && paths::exists(&item.new_path()) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("已有名為「{new_name}」的項目。")));
    }
    execute(vec![(item.old_path(), item.new_path())])?;
    Ok(Some(item))
}

/// 依規則算出每個項目的新名稱，並標出空白、非法字元、重複或與現有檔案同名的問題。
pub fn plan(sources: &[String], rules: &Rules) -> Plan {
    let mut rule_problem = None;
    let regex = if rules.use_regex && !rules.find.is_empty() {
        match Regex::new(&rules.find) {
            Ok(r) => Some(r),
            Err(_) => {
                rule_problem = Some("規則運算式格式不正確".to_string());
                None
            }
        }
    } else {
        None
    };

    let items = sources
        .iter()
        .enumerate()
        .map(|(i, source)| {
            let full = paths::normalize(Path::new(source));
            let directory = full.parent().map(paths::to_string).unwrap_or_default();
            let old_name = full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let is_dir = full.is_dir();
            let (stem, ext) = if is_dir { (old_name.as_str(), "") } else { paths::split_extension(&old_name) };

            let mut stem = stem.to_string();
            if rule_problem.is_none() && !rules.find.is_empty() {
                stem = match &regex {
                    Some(r) => r.replace_all(&stem, rules.replace.as_str()).into_owned(),
                    None => stem.replace(&rules.find, &rules.replace),
                };
            }
            stem = match rules.case {
                CaseMode::Lower => stem.to_lowercase(),
                CaseMode::Upper => stem.to_uppercase(),
                CaseMode::Keep => stem,
            };
            stem = format!("{}{}{}", rules.prefix, stem, rules.suffix);
            if rules.add_number {
                let number = rules.start_number + i as u64;
                let width = rules.number_width.max(1);
                stem = format!("{stem}{}{number:0width$}", rules.number_separator);
            }

            // 主檔名被清空時（例如 a.txt 變成 .txt）也當成空白名稱，避免意外產生隱藏檔。
            let problem = rule_problem.clone().or_else(|| stem.trim().is_empty().then(|| "名稱不能空白".to_string()));
            PlanItem { directory, new_name: format!("{stem}{ext}"), old_name, problem }
        })
        .collect();

    Plan::new(validate(items))
}

fn validate(items: Vec<PlanItem>) -> Vec<PlanItem> {
    let batch_old: HashSet<String> = items.iter().map(|i| path_key(&i.old_path())).collect();
    let mut new_counts: HashMap<String, usize> = HashMap::new();
    for item in &items {
        *new_counts.entry(path_key(&item.new_path())).or_default() += 1;
    }

    items
        .into_iter()
        .map(|mut item| {
            if item.problem.is_some() {
                return item;
            }
            let name = &item.new_name;
            item.problem = if let Some(problem) = name_problem(name) {
                Some(problem)
            } else if new_counts[&path_key(&item.new_path())] > 1 {
                Some("與其他新名稱重複")
            } else if item.changed()
                && path_key(&item.old_path()) != path_key(&item.new_path())
                && paths::exists(&item.new_path())
                && !batch_old.contains(&path_key(&item.new_path()))
            {
                Some("與現有項目同名")
            } else {
                None
            }
            .map(str::to_string);
            item
        })
        .collect()
}

/// 執行改名。先全部改成暫時名稱再改成新名稱，所以互換名稱（a→b、b→a）也能成功；中途失敗會全部還原。
pub fn apply(plan: &Plan) -> io::Result<Journal> {
    if !plan.can_apply {
        return Err(io::Error::other("改名計畫有問題或沒有變更，不能套用。"));
    }
    let changed: Vec<PlanItem> = plan.items.iter().filter(|i| i.changed()).cloned().collect();
    execute(changed.iter().map(|i| (i.old_path(), i.new_path())).collect())?;
    Ok(Journal { applied: changed })
}

/// 把上一次的改名換回原名。
pub fn undo(journal: &Journal) -> io::Result<()> {
    execute(journal.applied.iter().map(|i| (i.new_path(), i.old_path())).collect())
}

pub(crate) fn execute(moves: Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    let mut staged: Vec<(PathBuf, &PathBuf, &PathBuf)> = Vec::new();
    let mut finished: Vec<(PathBuf, &PathBuf, &PathBuf)> = Vec::new();

    let result = (|| -> io::Result<()> {
        for (from, to) in &moves {
            let dir = from.parent().unwrap_or(Path::new("."));
            let temp = dir.join(format!(".pfm-rename-{}", uuid::Uuid::new_v4().simple()));
            fs::rename(from, &temp)?;
            staged.push((temp, from, to));
        }
        for (temp, from, to) in &staged {
            if paths::exists(to) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("「{}」已存在。", paths::to_string(to))));
            }
            fs::rename(temp, to)?;
            finished.push((temp.clone(), from, to));
        }
        Ok(())
    })();

    if result.is_err() {
        for (temp, _, to) in &finished {
            let _ = fs::rename(to, temp);
        }
        for (temp, from, _) in &staged {
            if paths::exists(temp) {
                let _ = fs::rename(temp, from);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path, names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                fs::write(&p, n).unwrap();
                paths::to_string(&p)
            })
            .collect()
    }

    fn new_names(plan: &Plan) -> Vec<&str> {
        plan.items.iter().map(|i| i.new_name.as_str()).collect()
    }

    #[test]
    fn find_replace_keeps_the_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["photo.jpg.txt"]);
        let p = plan(&src, &Rules { find: "jpg".into(), replace: "png".into(), ..Default::default() });
        assert_eq!(new_names(&p), ["photo.png.txt"]);
        assert!(p.can_apply);
    }

    #[test]
    fn prefix_suffix_numbers_and_case() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["a.txt", "b.txt"]);
        let rules = Rules {
            prefix: "x_".into(),
            suffix: "_y".into(),
            add_number: true,
            start_number: 9,
            number_width: 2,
            case: CaseMode::Upper,
            ..Default::default()
        };
        assert_eq!(new_names(&plan(&src, &rules)), ["x_A_y_09.txt", "x_B_y_10.txt"]);
    }

    #[test]
    fn regex_groups_can_be_reused() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["2026-12-09 report.pdf"]);
        let rules = Rules { find: r"(\d{4})-(\d{2})-(\d{2}) (.+)".into(), replace: "${4}_${1}${2}${3}".into(), use_regex: true, ..Default::default() };
        assert_eq!(new_names(&plan(&src, &rules)), ["report_20261209.pdf"]);
    }

    #[test]
    fn a_bad_regex_marks_every_item() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["a.txt", "b.txt"]);
        let p = plan(&src, &Rules { find: "(".into(), use_regex: true, ..Default::default() });
        assert!(p.items.iter().all(|i| i.problem.as_deref() == Some("規則運算式格式不正確")));
        assert!(!p.can_apply);
    }

    #[test]
    fn a_pathological_regex_finishes_quickly() {
        let tmp = tempfile::tempdir().unwrap();
        let name = format!("{}!.txt", "a".repeat(40));
        let src = files(tmp.path(), &[&name]);
        let started = std::time::Instant::now();
        let p = plan(&src, &Rules { find: "(a+)+$".into(), replace: "b".into(), use_regex: true, ..Default::default() });
        assert!(started.elapsed().as_secs() < 2);
        assert!(p.items[0].problem.is_none());
    }

    #[test]
    fn problems_are_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["a.txt"]);
        let problem = |rules: Rules| plan(&src, &rules).items[0].problem.clone();
        assert_eq!(problem(Rules { find: "a".into(), ..Default::default() }).as_deref(), Some("名稱不能空白"));
        assert_eq!(problem(Rules { prefix: "x/".into(), ..Default::default() }).as_deref(), Some("含有不允許的字元"));
        assert_eq!(problem(Rules { find: "a".into(), replace: "con".into(), ..Default::default() }).as_deref(), Some("是 Windows 保留的裝置名稱"));
        assert_eq!(problem(Rules { find: "a".into(), replace: "console".into(), ..Default::default() }), None);
    }

    #[test]
    fn trailing_dot_and_space_are_rejected_for_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("folder");
        fs::create_dir(&dir).unwrap();
        let p = plan(&[paths::to_string(&dir)], &Rules { suffix: ".".into(), ..Default::default() });
        assert_eq!(p.items[0].problem.as_deref(), Some("名稱結尾不能是句點或空白"));
    }

    #[test]
    fn duplicates_and_existing_names_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["a1.txt", "a2.txt"]);
        files(tmp.path(), &["c.txt"]);
        let dup = plan(&src, &Rules { find: r"\d".into(), replace: "".into(), use_regex: true, ..Default::default() });
        assert!(dup.items.iter().all(|i| i.problem.as_deref() == Some("與其他新名稱重複")));
        let clash = plan(&src[..1], &Rules { find: "a1".into(), replace: "c".into(), ..Default::default() });
        assert_eq!(clash.items[0].problem.as_deref(), Some("與現有項目同名"));
    }

    #[test]
    fn nothing_changed_cannot_be_applied() {
        let tmp = tempfile::tempdir().unwrap();
        let src = files(tmp.path(), &["a.txt"]);
        let p = plan(&src, &Rules::default());
        assert_eq!(p.changed, 0);
        assert!(!p.can_apply);
        assert!(apply(&p).is_err());
    }

    #[test]
    fn apply_swaps_names_and_undo_restores_them() {
        let tmp = tempfile::tempdir().unwrap();
        files(tmp.path(), &["a.txt", "b.txt"]);
        let dir = paths::to_string(tmp.path());
        let item = |o: &str, n: &str| PlanItem { directory: dir.clone(), old_name: o.into(), new_name: n.into(), problem: None };
        let p = Plan::new(vec![item("a.txt", "b.txt"), item("b.txt", "a.txt")]);

        let journal = apply(&p).unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "b.txt");
        assert_eq!(fs::read_to_string(tmp.path().join("b.txt")).unwrap(), "a.txt");

        undo(&journal).unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "a.txt");
        assert_eq!(fs::read_to_string(tmp.path().join("b.txt")).unwrap(), "b.txt");
    }

    #[test]
    fn single_rename_validates_the_name() {
        let tmp = tempfile::tempdir().unwrap();
        files(tmp.path(), &["a.txt", "b.txt"]);
        let a = tmp.path().join("a.txt");
        for bad in ["", "  ", "x?.txt", "c:d", "con.txt", "LPT1", "trail.", "trail "] {
            let err = rename_one(&a, bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        assert_eq!(rename_one(&a, "b.txt").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(rename_one(&a, "a.txt").unwrap().is_none());

        let done = rename_one(&a, "新名稱.txt").unwrap().unwrap();
        assert_eq!(done.old_name, "a.txt");
        assert_eq!(fs::read_to_string(tmp.path().join("新名稱.txt")).unwrap(), "a.txt");
        assert!(!a.exists());

        // 只改大小寫
        let done = rename_one(&tmp.path().join("b.txt"), "B.txt").unwrap().unwrap();
        assert_eq!(done.new_name, "B.txt");
        let names: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.contains(&"B.txt".to_string()), "{names:?}");
        assert!(rename_one(&tmp.path().join("missing"), "x").is_err());
    }

    #[test]
    fn a_failure_midway_rolls_everything_back() {
        let tmp = tempfile::tempdir().unwrap();
        files(tmp.path(), &["a.txt", "b.txt"]);
        let dir = paths::to_string(tmp.path());
        let item = |o: &str, n: &str| PlanItem { directory: dir.clone(), old_name: o.into(), new_name: n.into(), problem: None };
        // 第二項的來源不存在，套用到一半會失敗。
        let p = Plan::new(vec![item("a.txt", "x.txt"), item("missing.txt", "y.txt")]);

        assert!(apply(&p).is_err());
        let mut names: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["a.txt", "b.txt"]);
    }
}
