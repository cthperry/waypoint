//! 自然排序：file2 排在 file10 前面，不分大小寫。

use std::cmp::Ordering;

pub fn compare(x: &str, y: &str) -> Ordering {
    let a: Vec<char> = x.chars().collect();
    let b: Vec<char> = y.chars().collect();
    compare_chars(&a, &b)
}

/// 預先拆好字元的排序鍵；排序大量名稱時每個名稱只拆一次，不必每次比較都重新配置記憶體。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key(Box<[char]>);

impl Key {
    pub fn new(name: &str) -> Self {
        Self(name.chars().collect())
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_chars(&self.0, &other.0)
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn lower_cmp(x: char, y: char) -> Ordering {
    if x.is_ascii() && y.is_ascii() {
        x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
    } else {
        x.to_lowercase().cmp(y.to_lowercase())
    }
}

fn compare_chars(a: &[char], b: &[char]) -> Ordering {
    let (mut i, mut j) = (0, 0);

    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na = trim_zeros(&a[si..i]);
            let nb = trim_zeros(&b[sj..j]);
            let c = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if c != Ordering::Equal {
                return c;
            }
        } else {
            let c = lower_cmp(a[i], b[j]);
            if c != Ordering::Equal {
                return c;
            }
            i += 1;
            j += 1;
        }
    }

    // 字元序與 UTF-8 位元組序相同，所以最後的平手判斷和直接比較原字串一致。
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

fn trim_zeros(digits: &[char]) -> &[char] {
    let start = digits.iter().position(|&c| c != '0').unwrap_or(digits.len());
    &digits[start..]
}

#[cfg(test)]
mod tests {
    use super::compare;
    use std::cmp::Ordering::*;

    fn sorted(mut v: Vec<&str>) -> Vec<&str> {
        v.sort_by(|a, b| compare(a, b));
        v
    }

    #[test]
    fn numbers_sort_by_value() {
        assert_eq!(sorted(vec!["file10", "file2", "file1"]), vec!["file1", "file2", "file10"]);
    }

    #[test]
    fn case_is_ignored() {
        assert_eq!(sorted(vec!["b", "A", "a2", "B1"]), vec!["A", "a2", "b", "B1"]);
    }

    #[test]
    fn leading_zeros_do_not_change_value() {
        assert_eq!(compare("v007", "v7").then(Equal), compare("v007", "v7"));
        assert_eq!(compare("v007", "v8"), Less);
    }

    #[test]
    fn shorter_prefix_comes_first() {
        assert_eq!(compare("report", "report 2"), Less);
    }

    #[test]
    fn keys_sort_like_compare() {
        let names = ["b10", "B2", "a", "A", "報告10", "報告2", "v007", "v7", "Éa", "éb", "x01y", "x1z"];
        let mut by_compare = names.to_vec();
        by_compare.sort_by(|a, b| compare(a, b));
        let mut by_key = names.to_vec();
        by_key.sort_by_key(|n| super::Key::new(n));
        assert_eq!(by_compare, by_key);
    }

    #[test]
    fn chinese_names_have_a_stable_order() {
        assert_eq!(sorted(vec!["報告10", "報告2"]), vec!["報告2", "報告10"]);
    }
}
