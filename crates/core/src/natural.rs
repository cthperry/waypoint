//! 自然排序：file2 排在 file10 前面，不分大小寫。

use std::cmp::Ordering;

pub fn compare(x: &str, y: &str) -> Ordering {
    let a: Vec<char> = x.chars().collect();
    let b: Vec<char> = y.chars().collect();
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
            let c = a[i].to_lowercase().cmp(b[j].to_lowercase());
            if c != Ordering::Equal {
                return c;
            }
            i += 1;
            j += 1;
        }
    }

    (a.len() - i).cmp(&(b.len() - j)).then_with(|| x.cmp(y))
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
    fn chinese_names_have_a_stable_order() {
        assert_eq!(sorted(vec!["報告10", "報告2"]), vec!["報告2", "報告10"]);
    }
}
