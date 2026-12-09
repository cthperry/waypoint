//! 搜尋語法。
//!
//! - 以空白分隔的多個詞，全部都要符合（AND）；用引號包起來可含空白：`"期末 報告"`。
//! - 一般詞：名稱包含（不分大小寫），中文名稱也可用拼音全拼或首字母。
//! - 含 `*` 或 `?`：萬用字元，比對整個名稱，例如 `*.pdf`、`img_????.jpg`。
//! - 開頭加 `!`：排除，例如 `!node_modules`。
//! - `ext:pdf`、`ext:jpg;png`：副檔名（只比對檔案）。
//! - `type:dir`／`type:file`（也接受 folder、資料夾、檔案）。
//! - `size:>10mb`、`size:<=1kb`、`size:1mb..5mb`、`size:empty`；不加比較符號視為「至少」。
//! - `dm:2026-01-01`（這天之後修改，含當天）、`dm:>`、`dm:<`、`dm:a..b`、`dm:today`、`dm:yesterday`。

use super::index::lowercase;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// 小寫。
    pub text: String,
    pub negate: bool,
    pub wildcard: bool,
}

impl Term {
    /// 名稱一定要包含的最長一段文字（萬用字元詞取最長的字面片段）。
    pub fn required_literal(&self) -> &str {
        if !self.wildcard {
            return &self.text;
        }
        self.text.split(['*', '?']).max_by_key(|s| s.len()).unwrap_or("")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
}

/// 閉區間；None 表示不限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds<T> {
    pub min: Option<T>,
    pub max: Option<T>,
}

impl<T: PartialOrd + Copy> Bounds<T> {
    pub fn contains(&self, v: T) -> bool {
        self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub terms: Vec<Term>,
    /// 小寫、不含點。
    pub exts: Vec<String>,
    pub kind: Option<Kind>,
    pub size: Option<Bounds<u64>>,
    /// Unix 毫秒。
    pub modified: Option<Bounds<i64>>,
}

impl Query {
    /// 什麼條件都沒有。
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.exts.is_empty() && self.kind.is_none() && self.size.is_none() && self.modified.is_none()
    }

    pub fn needs_meta(&self) -> bool {
        self.size.is_some() || self.modified.is_some()
    }
}

/// 解析日期用的時間資訊。
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    /// 現在（Unix 毫秒），給 today／yesterday 用。
    pub now_ms: i64,
    /// 當地時間與 UTC 的差（分鐘），台灣是 +480。
    pub utc_offset_minutes: i32,
}

/// 解析查詢；條件格式錯誤時回傳說明。
pub fn parse(input: &str, clock: Clock) -> Result<Query, String> {
    let mut q = Query::default();
    for token in tokenize(input) {
        let (negate, body) = match token.strip_prefix('!') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, token.as_str()),
        };
        if !negate {
            if let Some((key, value)) = body.split_once(':') {
                let key = key.to_ascii_lowercase();
                match key.as_str() {
                    "ext" => {
                        q.exts.extend(
                            value
                                .split([';', ',', '|'])
                                .map(|e| lowercase(e.trim().trim_start_matches("*.").trim_start_matches('.')))
                                .filter(|e| !e.is_empty()),
                        );
                        continue;
                    }
                    "type" => {
                        q.kind = Some(match lowercase(value).as_str() {
                            "dir" | "folder" | "d" | "資料夾" => Kind::Dir,
                            "file" | "f" | "檔案" => Kind::File,
                            _ => return Err(format!("type: 只接受 dir 或 file，收到「{value}」")),
                        });
                        continue;
                    }
                    "size" => {
                        q.size = Some(parse_size(value).ok_or_else(|| format!("看不懂大小條件「{value}」，例如 size:>10mb"))?);
                        continue;
                    }
                    "dm" | "datemodified" => {
                        q.modified =
                            Some(parse_date(value, clock).ok_or_else(|| format!("看不懂日期條件「{value}」，例如 dm:2026-01-01"))?);
                        continue;
                    }
                    _ => {}
                }
            }
        }
        let text = lowercase(body);
        let wildcard = text.contains(['*', '?']);
        if wildcard && text.chars().all(|c| c == '*') && !negate {
            continue; // 單獨的 * 等於沒有條件
        }
        q.terms.push(Term { text, negate, wildcard });
    }
    Ok(q)
}

/// 依空白切開，雙引號內的空白保留。
fn tokenize(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in input.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 比較符號與後面的值。
fn split_op(value: &str) -> (&str, &str) {
    for op in [">=", "<=", ">", "<", "="] {
        if let Some(rest) = value.strip_prefix(op) {
            return (op, rest.trim());
        }
    }
    ("", value.trim())
}

fn parse_size(value: &str) -> Option<Bounds<u64>> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("empty") {
        return Some(Bounds { min: Some(0), max: Some(0) });
    }
    if let Some((a, b)) = value.split_once("..") {
        return Some(Bounds { min: Some(size_value(a)?), max: Some(size_value(b)?) });
    }
    let (op, rest) = split_op(value);
    let n = size_value(rest)?;
    Some(match op {
        ">" => Bounds { min: Some(n.saturating_add(1)), max: None },
        "<" => Bounds { min: None, max: Some(n.checked_sub(1)?) },
        "<=" => Bounds { min: None, max: Some(n) },
        "=" => Bounds { min: Some(n), max: Some(n) },
        _ => Bounds { min: Some(n), max: None },
    })
}

/// `10mb`、`1.5 GB`、`2048` 之類 → 位元組（1024 進位）。
fn size_value(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let num: f64 = num.parse().ok()?;
    let mul: u64 = match unit.trim() {
        "" | "b" => 1,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "t" | "tb" => 1 << 40,
        _ => return None,
    };
    (num >= 0.0).then(|| (num * mul as f64).round() as u64)
}

const DAY_MS: i64 = 86_400_000;

fn parse_date(value: &str, clock: Clock) -> Option<Bounds<i64>> {
    let offset = clock.utc_offset_minutes as i64 * 60_000;
    let start = |day: i64| day * DAY_MS - offset;
    if let Some((a, b)) = value.split_once("..") {
        let (a, b) = (day_value(a, clock)?, day_value(b, clock)?);
        return Some(Bounds { min: Some(start(a)), max: Some(start(b + 1) - 1) });
    }
    let (op, rest) = split_op(value);
    let day = day_value(rest, clock)?;
    Some(match op {
        ">" => Bounds { min: Some(start(day + 1)), max: None },
        "<" => Bounds { min: None, max: Some(start(day) - 1) },
        "<=" => Bounds { min: None, max: Some(start(day + 1) - 1) },
        "=" => Bounds { min: Some(start(day)), max: Some(start(day + 1) - 1) },
        _ => Bounds { min: Some(start(day)), max: None },
    })
}

/// 日期 → 從 1970-01-01 起算的當地日數。
fn day_value(s: &str, clock: Clock) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let today = (clock.now_ms + clock.utc_offset_minutes as i64 * 60_000).div_euclid(DAY_MS);
    match s.as_str() {
        "today" | "今天" => return Some(today),
        "yesterday" | "昨天" => return Some(today - 1),
        _ => {}
    }
    let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
    let [y, m, d] = parts.as_slice() else { return None };
    let (y, m, d): (i64, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1601..=9999).contains(&y) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// 公曆日期 → 1970-01-01 起的日數（Howard Hinnant 的演算法）。
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 萬用字元比對整個字串：`*` 任意長度、`?` 一個字元。
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: &[u8] = pattern.as_bytes();
    let t: &[u8] = text.as_bytes();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && p[pi] == b'?' {
            pi += 1;
            ti += char_len(t[ti]);
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            let next = st + char_len(t[st]);
            star = Some((sp, next));
            ti = next;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

fn char_len(b: u8) -> usize {
    match b {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: Clock = Clock { now_ms: 1_780_000_000_000, utc_offset_minutes: 480 };

    fn p(s: &str) -> Query {
        parse(s, CLOCK).unwrap()
    }

    #[test]
    fn terms_are_lowercased_and_split() {
        let q = p("  Report  2026 ");
        assert_eq!(q.terms.len(), 2);
        assert_eq!(q.terms[0], Term { text: "report".into(), negate: false, wildcard: false });
        assert_eq!(q.terms[1].text, "2026");
    }

    #[test]
    fn quotes_negation_and_wildcards() {
        let q = p("\"期末 報告\" !Draft *.PDF");
        assert_eq!(q.terms[0].text, "期末 報告");
        assert!(q.terms[1].negate && q.terms[1].text == "draft");
        assert!(q.terms[2].wildcard && q.terms[2].text == "*.pdf");
        assert_eq!(q.terms[2].required_literal(), ".pdf");
        assert!(p("*").is_empty());
    }

    #[test]
    fn filters() {
        let q = p("ext:PDF;.docx type:file");
        assert_eq!(q.exts, vec!["pdf", "docx"]);
        assert_eq!(q.kind, Some(Kind::File));
        assert_eq!(p("type:資料夾").kind, Some(Kind::Dir));
        assert!(parse("type:xyz", CLOCK).is_err());
        assert!(q.terms.is_empty());
        // 不認得的 key 當一般文字
        assert_eq!(p("foo:bar").terms[0].text, "foo:bar");
    }

    #[test]
    fn sizes() {
        assert_eq!(p("size:>10mb").size, Some(Bounds { min: Some(10 * 1024 * 1024 + 1), max: None }));
        assert_eq!(p("size:10mb").size, Some(Bounds { min: Some(10 << 20), max: None }));
        assert_eq!(p("size:<1kb").size, Some(Bounds { min: None, max: Some(1023) }));
        assert_eq!(p("size:1.5k..2k").size, Some(Bounds { min: Some(1536), max: Some(2048) }));
        assert_eq!(p("size:empty").size, Some(Bounds { min: Some(0), max: Some(0) }));
        assert!(parse("size:>lots", CLOCK).is_err());
        assert!(parse("size:10qb", CLOCK).is_err());
    }

    #[test]
    fn dates_use_local_midnight() {
        let jan1 = days_from_civil(2026, 1, 1) * DAY_MS - 480 * 60_000;
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(p("dm:2026-01-01").modified, Some(Bounds { min: Some(jan1), max: None }));
        assert_eq!(p("dm:2026/1/1").modified, Some(Bounds { min: Some(jan1), max: None }));
        assert_eq!(p("dm:>2026-01-01").modified, Some(Bounds { min: Some(jan1 + DAY_MS), max: None }));
        assert_eq!(p("dm:<2026-01-01").modified, Some(Bounds { min: None, max: Some(jan1 - 1) }));
        assert_eq!(
            p("dm:2026-01-01..2026-01-02").modified,
            Some(Bounds { min: Some(jan1), max: Some(jan1 + 2 * DAY_MS - 1) })
        );
        let today = p("dm:today").modified.unwrap().min.unwrap();
        assert!(today <= CLOCK.now_ms && CLOCK.now_ms - today < DAY_MS);
        assert!(parse("dm:2026-13-01", CLOCK).is_err());
        assert!(parse("dm:soon", CLOCK).is_err());
    }

    #[test]
    fn glob_matching() {
        assert!(glob("*.pdf", "report.pdf"));
        assert!(!glob("*.pdf", "report.pdf.bak"));
        assert!(glob("img_????.jpg", "img_1234.jpg"));
        assert!(!glob("img_????.jpg", "img_123.jpg"));
        assert!(glob("報?.txt", "報告.txt"));
        assert!(glob("a*b*c", "axxbyyc"));
        assert!(glob("*", ""));
        assert!(!glob("a*b", "ac"));
    }
}
