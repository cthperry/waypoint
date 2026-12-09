//! 中文檔名的拼音／注音比對。
//!
//! 每個含中文的名稱在建索引時轉成一串「單位」：
//! - 一般字元：原樣（小寫）的 UTF-8；
//! - 中文字：`UNIT`、字本身、讀音數，接著每個讀音的拼音（無聲調，ü 寫成 v）與注音首字。
//!
//! 比對時，查詢字串必須由連續的單位依序吃完：中文字可以用字本身、
//! 任一讀音的開頭幾個字母（所以 `bg`、`baog`、`baogao` 都能找到「報告」），
//! 或啟用注音時用注音首字（`ㄅㄍ`）。多音字的每個讀音都算。

use pinyin::ToPinyinMulti;

const UNIT: u8 = 0x01;
/// 一個字最多記幾個讀音。
const MAX_READINGS: usize = 4;

/// 產生拼音鍵；名稱裡沒有任何有拼音的字時回傳 None。`lower` 應是小寫名稱。
pub fn build(lower: &str) -> Option<Vec<u8>> {
    let mut key = Vec::with_capacity(lower.len() * 4);
    let mut any = false;
    for c in lower.chars() {
        let readings = readings(c);
        if readings.is_empty() {
            if (c as u32) >= 0x20 {
                let mut buf = [0u8; 4];
                key.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
            continue;
        }
        any = true;
        key.push(UNIT);
        let mut buf = [0u8; 4];
        key.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        key.push(readings.len() as u8);
        for r in &readings {
            key.push(r.len() as u8);
            key.extend_from_slice(r.as_bytes());
            match zhuyin_initial(r) {
                Some(z) => {
                    let mut buf = [0u8; 4];
                    let s = z.encode_utf8(&mut buf);
                    key.push(s.len() as u8);
                    key.extend_from_slice(s.as_bytes());
                }
                None => key.push(0),
            }
        }
    }
    any.then_some(key)
}

/// 一個字的拼音讀音（去重、最多 [`MAX_READINGS`] 個），ü 改寫成 v。
fn readings(c: char) -> Vec<String> {
    let Some(multi) = c.to_pinyin_multi() else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for i in 0..multi.count() {
        let plain = multi.get(i).plain().replace('ü', "v");
        if !plain.is_empty() && plain.is_ascii() && plain.len() < 16 && !out.contains(&plain) {
            out.push(plain);
            if out.len() == MAX_READINGS {
                break;
            }
        }
    }
    out
}

/// 拼音音節對應的注音第一個符號。
pub fn zhuyin_initial(py: &str) -> Option<char> {
    for (prefix, z) in [("zh", 'ㄓ'), ("ch", 'ㄔ'), ("sh", 'ㄕ')] {
        if py.starts_with(prefix) {
            return Some(z);
        }
    }
    let z = match py.as_bytes().first()? {
        b'b' => 'ㄅ',
        b'p' => 'ㄆ',
        b'm' => 'ㄇ',
        b'f' => 'ㄈ',
        b'd' => 'ㄉ',
        b't' => 'ㄊ',
        b'n' => 'ㄋ',
        b'l' => 'ㄌ',
        b'g' => 'ㄍ',
        b'k' => 'ㄎ',
        b'h' => 'ㄏ',
        b'j' => 'ㄐ',
        b'q' => 'ㄑ',
        b'x' => 'ㄒ',
        b'r' => 'ㄖ',
        b'z' => 'ㄗ',
        b'c' => 'ㄘ',
        b's' => 'ㄙ',
        b'w' => 'ㄨ',
        b'y' if py.starts_with("yu") || py.starts_with("yong") => 'ㄩ',
        b'y' => 'ㄧ',
        b'a' if py.starts_with("ai") => 'ㄞ',
        b'a' if py.starts_with("ao") => 'ㄠ',
        b'a' if py.starts_with("ang") => 'ㄤ',
        b'a' if py.starts_with("an") => 'ㄢ',
        b'a' => 'ㄚ',
        b'o' if py.starts_with("ou") => 'ㄡ',
        b'o' => 'ㄛ',
        b'e' if py.starts_with("ei") => 'ㄟ',
        b'e' if py.starts_with("eng") => 'ㄥ',
        b'e' if py.starts_with("en") => 'ㄣ',
        b'e' if py.starts_with("er") => 'ㄦ',
        b'e' => 'ㄜ',
        _ => return None,
    };
    Some(z)
}

/// 大千（標準）注音鍵盤：在英文模式下打注音鍵位時，把按鍵換成注音符號。
/// 有任何按鍵不是注音鍵時回傳 None。
pub fn dachen_to_zhuyin(keys: &str) -> Option<String> {
    keys.chars()
        .map(|c| {
            Some(match c.to_ascii_lowercase() {
                '1' => 'ㄅ',
                'q' => 'ㄆ',
                'a' => 'ㄇ',
                'z' => 'ㄈ',
                '2' => 'ㄉ',
                'w' => 'ㄊ',
                's' => 'ㄋ',
                'x' => 'ㄌ',
                'e' => 'ㄍ',
                'd' => 'ㄎ',
                'c' => 'ㄏ',
                'r' => 'ㄐ',
                'f' => 'ㄑ',
                'v' => 'ㄒ',
                '5' => 'ㄓ',
                't' => 'ㄔ',
                'g' => 'ㄕ',
                'b' => 'ㄖ',
                'y' => 'ㄗ',
                'h' => 'ㄘ',
                'n' => 'ㄙ',
                'u' => 'ㄧ',
                'j' => 'ㄨ',
                'm' => 'ㄩ',
                '8' => 'ㄚ',
                'i' => 'ㄛ',
                'k' => 'ㄜ',
                ',' => 'ㄝ',
                '9' => 'ㄞ',
                'o' => 'ㄟ',
                'l' => 'ㄠ',
                '.' => 'ㄡ',
                '0' => 'ㄢ',
                'p' => 'ㄣ',
                ';' => 'ㄤ',
                '/' => 'ㄥ',
                '-' => 'ㄦ',
                _ => return None,
            })
        })
        .collect()
}

/// 是否是注音符號（ㄅ～ㄩ 及延伸）。
pub fn is_bopomofo(c: char) -> bool {
    ('\u{3100}'..='\u{312F}').contains(&c) || ('\u{31A0}'..='\u{31BF}').contains(&c)
}

/// 字元在快速篩選遮罩裡的位元：a～z、0～9 各一位，其他字元共用最高位。
fn mask_bit(c: char) -> u64 {
    match c {
        'a'..='z' => 1 << (c as u32 - 'a' as u32),
        '0'..='9' => 1 << (26 + c as u32 - '0' as u32),
        _ => 1 << 63,
    }
}

/// 查詢字串用到的字元遮罩。
pub fn term_mask(term: &str) -> u64 {
    term.chars().fold(0, |m, c| m | mask_bit(c))
}

/// 拼音鍵可能比對到的字元遮罩：查詢字串的遮罩不是它的子集時一定不符合，可以跳過。
pub fn key_mask(key: &[u8]) -> u64 {
    let mut mask = 0;
    let mut pos = 0;
    while pos < key.len() {
        let next = next_unit(key, pos);
        if key[pos] == UNIT {
            mask |= 1 << 63;
            let mut p = pos + 1;
            p += utf8_len(key[p]);
            let n = key[p] as usize;
            p += 1;
            for _ in 0..n {
                let rlen = key[p] as usize;
                for &b in &key[p + 1..p + 1 + rlen] {
                    mask |= mask_bit(b as char);
                }
                p += 1 + rlen;
                p += 1 + key[p] as usize;
            }
        } else if let Some(c) = std::str::from_utf8(&key[pos..next]).ok().and_then(|s| s.chars().next()) {
            mask |= mask_bit(c);
        }
        pos = next;
    }
    mask
}

/// 比對結果：沒有相符、相符、從名稱開頭就相符。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMatch {
    None,
    Contains,
    Prefix,
}

/// 查詢字串 `term`（小寫）是否能在拼音鍵裡找到。`zhuyin` 控制是否接受注音首字。
pub fn matches(key: &[u8], term: &str, zhuyin: bool) -> KeyMatch {
    let t = term.as_bytes();
    if t.is_empty() {
        return KeyMatch::Prefix;
    }
    let mut pos = 0;
    while pos < key.len() {
        if match_from(key, pos, t, zhuyin) {
            return if pos == 0 { KeyMatch::Prefix } else { KeyMatch::Contains };
        }
        pos = next_unit(key, pos);
    }
    KeyMatch::None
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// 下一個單位的開頭。
fn next_unit(key: &[u8], pos: usize) -> usize {
    if key[pos] != UNIT {
        return (pos + utf8_len(key[pos])).min(key.len());
    }
    let mut p = pos + 1;
    p += utf8_len(key[p]);
    let n = key[p] as usize;
    p += 1;
    for _ in 0..n {
        p += 1 + key[p] as usize;
        p += 1 + key[p] as usize;
    }
    p
}

fn match_from(key: &[u8], pos: usize, t: &[u8], zhuyin: bool) -> bool {
    if t.is_empty() {
        return true;
    }
    if pos >= key.len() {
        return false;
    }
    let next = next_unit(key, pos);
    if key[pos] != UNIT {
        let unit = &key[pos..next];
        return t.starts_with(unit) && match_from(key, next, &t[unit.len()..], zhuyin);
    }

    let mut p = pos + 1;
    let clen = utf8_len(key[p]);
    let ch = &key[p..p + clen];
    if t.starts_with(ch) && match_from(key, next, &t[clen..], zhuyin) {
        return true;
    }
    p += clen;
    let n = key[p] as usize;
    p += 1;
    for _ in 0..n {
        let rlen = key[p] as usize;
        let reading = &key[p + 1..p + 1 + rlen];
        p += 1 + rlen;
        let zlen = key[p] as usize;
        let zy = &key[p + 1..p + 1 + zlen];
        p += 1 + zlen;

        let common = reading.iter().zip(t).take_while(|(a, b)| a == b).count();
        if (1..=common).rev().any(|k| match_from(key, next, &t[k..], zhuyin)) {
            return true;
        }
        if zhuyin && zlen > 0 && t.starts_with(zy) && match_from(key, next, &t[zlen..], zhuyin) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, term: &str) -> KeyMatch {
        matches(&build(name).expect("應有拼音"), term, false)
    }

    #[test]
    fn initials_and_full_spelling_find_traditional_chinese() {
        assert_eq!(m("報告", "bg"), KeyMatch::Prefix);
        assert_eq!(m("報告", "baogao"), KeyMatch::Prefix);
        assert_eq!(m("報告", "baog"), KeyMatch::Prefix);
        assert_eq!(m("報告", "bgao"), KeyMatch::Prefix);
        assert_eq!(m("期末報告.docx", "bg"), KeyMatch::Contains);
        assert_eq!(m("期末報告.docx", "qmbg"), KeyMatch::Prefix);
        assert_eq!(m("期末報告.docx", "bg.doc"), KeyMatch::Contains);
        assert_eq!(m("報告", "gb"), KeyMatch::None);
        assert_eq!(m("報告", "bx"), KeyMatch::None);
    }

    #[test]
    fn mixed_with_ascii_and_the_characters_themselves() {
        assert_eq!(m("2026年報告", "2026nbg"), KeyMatch::Prefix);
        assert_eq!(m("2026年報告", "報g"), KeyMatch::Contains);
        assert_eq!(m("會議紀錄", "hyjl"), KeyMatch::Prefix);
    }

    #[test]
    fn heteronyms_accept_every_reading() {
        // 行：xing / hang
        assert_eq!(m("銀行對帳單", "yhdzd"), KeyMatch::Prefix);
        assert_eq!(m("行程表", "xcb"), KeyMatch::Prefix);
        // 重：zhong / chong
        assert_eq!(m("重要", "zy"), KeyMatch::Prefix);
        assert_eq!(m("重新整理", "cxzl"), KeyMatch::Prefix);
    }

    #[test]
    fn zhuyin_initials_when_enabled() {
        let key = build("報告").unwrap();
        assert_eq!(matches(&key, "ㄅㄍ", false), KeyMatch::None);
        assert_eq!(matches(&key, "ㄅㄍ", true), KeyMatch::Prefix);
        let key = build("音樂").unwrap();
        assert_eq!(matches(&key, "ㄧㄩ", true), KeyMatch::Prefix, "樂 yue → ㄩ");
        assert_eq!(matches(&key, "ㄧㄌ", true), KeyMatch::Prefix, "樂 le → ㄌ");
    }

    #[test]
    fn zhuyin_table() {
        assert_eq!(zhuyin_initial("zhong"), Some('ㄓ'));
        assert_eq!(zhuyin_initial("yong"), Some('ㄩ'));
        assert_eq!(zhuyin_initial("yuan"), Some('ㄩ'));
        assert_eq!(zhuyin_initial("yan"), Some('ㄧ'));
        assert_eq!(zhuyin_initial("wu"), Some('ㄨ'));
        assert_eq!(zhuyin_initial("ang"), Some('ㄤ'));
        assert_eq!(zhuyin_initial("er"), Some('ㄦ'));
    }

    #[test]
    fn dachen_keyboard() {
        assert_eq!(dachen_to_zhuyin("1e").as_deref(), Some("ㄅㄍ"));
        assert_eq!(dachen_to_zhuyin("1E").as_deref(), Some("ㄅㄍ"));
        assert_eq!(dachen_to_zhuyin("1e!"), None);
    }

    #[test]
    fn masks_rule_out_impossible_terms() {
        let key = build("報告1.doc").unwrap();
        let mask = key_mask(&key);
        for term in ["bg", "baogao", "bg1", "報g", "1.doc"] {
            assert_eq!(term_mask(term) & !mask, 0, "{term}");
        }
        for term in ["bz", "2", "report"] {
            assert_ne!(term_mask(term) & !mask, 0, "{term}");
        }
    }

    #[test]
    fn names_without_chinese_have_no_key() {
        assert!(build("readme.md").is_none());
        assert!(build("ㄅ.txt").is_none());
        assert!(is_bopomofo('ㄅ') && !is_bopomofo('b'));
    }
}
