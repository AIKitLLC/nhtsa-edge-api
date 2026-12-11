//! Pattern-key matching, ported 1:1 from `src/vpic/keys.ts`:
//! var_keys construction, PostgreSQL LIKE matching, the
//! sqlwild_to_regex translation, formula keys, and
//! fValidCharsInKey / fValidCharsInRegEx.
//!
//! The TS port compiles keys to JS RegExp; this port compiles the
//! same translations with the `regex` crate (dot-all, like the
//! JS "s" flag) and caches them the same way (bounded map).

use regex::Regex;
use std::collections::HashMap;
use std::sync::Mutex;

const VALID_CHARS: &str = "ABCDEFGHJKLMNPRSTUVWXYZ0123456789";
const MAX_COMPILED_KEYS: usize = 4096;

fn cache() -> &'static Mutex<HashMap<String, Option<Regex>>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, Option<Regex>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compile_cached(key: &str, src: &str) -> Option<Regex> {
    let mut map = cache().lock().unwrap();
    if let Some(re) = map.get(key) {
        return re.clone();
    }
    if map.len() >= MAX_COMPILED_KEYS {
        map.clear();
    }
    let re = Regex::new(src).ok();
    map.insert(key.to_string(), re.clone());
    re
}

/// var_keys = VIN positions 4-8, then '|' and positions 10-17
/// (check digit skipped).
pub fn build_var_keys(vin: &str) -> String {
    let chars: Vec<char> = vin.chars().collect();
    let mut keys = String::new();
    if chars.len() > 3 {
        keys = chars[3..8.min(chars.len())].iter().collect();
        if chars.len() > 9 {
            keys = format!(
                "{}|{}",
                keys,
                chars[9..17.min(chars.len())].iter().collect::<String>()
            );
        }
    }
    keys
}

fn escape_regexp_char(ch: char) -> String {
    if "\\^$.*+?()[]{}|/-".contains(ch) {
        format!("\\{ch}")
    } else {
        ch.to_string()
    }
}

/// PostgreSQL `value LIKE pattern` (default escape '\'), anchored
/// on both ends.
pub fn sql_like(value: &str, pattern: &str) -> bool {
    let cache_key = format!("like:{pattern}");
    let re = compile_cached(&cache_key, &like_regex_src(pattern));
    match re {
        Some(re) => re.is_match(value),
        None => false,
    }
}

fn like_regex_src(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut src = String::from("(?s)^");
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            i += 1;
            src.push_str(&escape_regexp_char(chars[i]));
        } else if ch == '_' {
            src.push('.');
        } else if ch == '%' {
            src.push_str(".*");
        } else {
            src.push_str(&escape_regexp_char(ch));
        }
        i += 1;
    }
    src.push('$');
    src
}

/// vpic.sqlwild_to_regex: '*' -> '.', '|' escaped, brackets kept,
/// "1-A" collapsed.
pub fn sqlwild_to_regex(pattern: &str) -> String {
    let mut out = String::new();
    for ch in pattern.chars() {
        if ch == '*' {
            out.push('.');
        } else if ch == '[' || ch == ']' {
            out.push(ch);
        } else if ch == '|' {
            out.push_str("\\|");
        } else if "\\.^$+?{}()".contains(ch) {
            out.push('\\');
            out.push(ch);
        } else {
            out.push(ch);
        }
    }
    let out = out.replace("1-A", "1A");
    format!("(?s)^{out}.*")
}

fn keys_regex(keys: &str) -> Option<Regex> {
    let cache_key = format!("wild:{keys}");
    compile_cached(&cache_key, &sqlwild_to_regex(keys))
}

/// Fast path for LIKE 'body%': when the body has no '%' or '\'
/// of its own, LIKE reduces to a prefix match where '_' (the
/// translation of '*') accepts any single character. This is
/// exactly the sqlLike semantics for the overwhelming majority
/// of vPIC pattern keys, without compiling a regex per key.
fn like_prefix_match(value: &str, body: &str) -> bool {
    let mut v = value.chars();
    for pc in body.chars() {
        match v.next() {
            Some(vc) => {
                if pc != '_' && pc != vc {
                    return false;
                }
            }
            None => return false,
        }
    }
    true
}

fn like_match(value: &str, keys: &str) -> bool {
    let body = keys.replace('*', "_");
    if !body.contains(['%', '\\']) {
        return like_prefix_match(value, &body);
    }
    sql_like(value, &format!("{body}%"))
}

/// Pattern match used when collecting 'Pattern' items:
///   (keys NOT LIKE '%[%' AND var_keys LIKE replace(keys, '*', '_') || '%')
///   OR (keys LIKE '%[%' AND var_keys ~ keys_regex)
pub fn pattern_keys_match(var_keys: &str, keys: &str) -> bool {
    if !keys.contains('[') {
        return like_match(var_keys, keys);
    }
    match keys_regex(keys) {
        Some(re) => re.is_match(var_keys),
        None => false,
    }
}

/// Formula patterns: formulaKeys (digits replaced by '#') LIKE
/// replace(keys, '*', '_') || '%'.
pub fn formula_keys_match(formula_keys: &str, keys: &str) -> bool {
    like_match(formula_keys, keys)
}

pub fn to_formula_keys(var_keys: &str) -> String {
    var_keys
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect()
}

/// The value a formula pattern extracts: var_keys from the first
/// to the last '#' of keys.
pub fn formula_value(var_keys: &str, keys: &str) -> String {
    let first = keys
        .find('#')
        .map(|i| byte_to_pos(keys, i) + 1)
        .unwrap_or(1);
    let rev = keys.chars().rev().collect::<String>();
    let last = keys.chars().count() - (rev.find('#').map(|i| i + 1).unwrap_or(0)) + 1;
    pg_substring(var_keys, first as i64, Some((last - first + 1) as i64))
}

fn byte_to_pos(s: &str, byte_idx: usize) -> usize {
    s[..byte_idx].chars().count()
}

/// PostgreSQL SUBSTRING(str, start, count) with 1-based start
/// (may be < 1). Mirrors the TS pgSubstring (which counts UTF-16
/// code units; VIN keys are ASCII, so chars agree).
pub fn pg_substring(s: &str, start: i64, count: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    match count {
        None => {
            let from = (start.max(1) - 1) as usize;
            chars.iter().skip(from).collect()
        }
        Some(count) => {
            if count < 0 {
                panic!("negative substring length not allowed");
            }
            let end = start + count; // exclusive, 1-based
            let from = start.max(1);
            if end <= from {
                return String::new();
            }
            chars
                .iter()
                .skip((from - 1) as usize)
                .take((end - from) as usize)
                .collect()
        }
    }
}

/// One parsed bracket class of fValidCharsInRegEx.
struct CharClass {
    negate: bool,
    ranges: Vec<(char, char)>,
    singles: Vec<char>,
}

fn parse_char_class(upper: &str) -> Option<CharClass> {
    let chars: Vec<char> = upper.chars().collect();
    if chars.first() != Some(&'[') || chars.last() != Some(&']') {
        return None;
    }
    let inner = &chars[1..chars.len() - 1];
    let mut i = 0;
    let mut negate = false;
    if inner.get(i) == Some(&'^') {
        negate = true;
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut singles = Vec::new();
    // A ']' as the first member is a literal in JS classes.
    if inner.get(i) == Some(&']') {
        singles.push(']');
        i += 1;
    }
    while i < inner.len() {
        let c = inner[i];
        if c == '-' && (i == 0 || i == inner.len() - 1) {
            singles.push('-');
            i += 1;
        } else if i + 2 < inner.len() + 1 && inner.get(i + 1) == Some(&'-') && i + 2 < inner.len() {
            ranges.push((c, inner[i + 2]));
            i += 3;
        } else {
            singles.push(c);
            i += 1;
        }
    }
    Some(CharClass {
        negate,
        ranges,
        singles,
    })
}

impl CharClass {
    fn matches(&self, c: char) -> bool {
        let inside =
            self.singles.contains(&c) || self.ranges.iter().any(|(a, b)| *a <= c && c <= *b);
        inside != self.negate
    }
}

/// vpic.fValidCharsInRegEx(str): characters (from the VIN
/// alphabet) a bracket expression accepts.
pub fn valid_chars_in_regex(s: &str) -> String {
    let upper = s.to_uppercase();
    if !upper.contains('-') && !upper.contains('^') {
        return upper.replace([']', '['], "");
    }
    let Some(class) = parse_char_class(&upper) else {
        return String::new();
    };
    VALID_CHARS.chars().filter(|c| class.matches(*c)).collect()
}

/// vpic.fValidCharsInKey(str) with strct = true: (position,
/// character) pairs a key accepts. '*' contributes nothing, '#'
/// contributes every digit, '|' is kept.
pub fn valid_chars_in_key(s: &str) -> Vec<(i64, String)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<(i64, String)> = Vec::new();
    let mut inside = false;
    let mut ind: i64 = 0;
    let mut start = 0usize; // 1-based position of '['

    for i in 1..=chars.len() {
        let c = chars[i - 1];
        if c == '[' && !inside {
            inside = true;
            start = i;
            continue;
        }
        if !inside {
            ind += 1;
            if c == '#' {
                for d in "0123456789".chars() {
                    out.push((ind, d.to_string()));
                }
                continue;
            }
            if c == '*' {
                continue;
            }
            out.push((ind, c.to_string()));
            continue;
        }
        if c == ']' {
            ind += 1;
            let bracket: String = chars[start - 1..i].iter().collect();
            for ch in valid_chars_in_regex(&bracket).chars() {
                if ch != '*' && ch != '|' {
                    out.push((ind, ch.to_string()));
                }
            }
            inside = false;
            start = 0;
        }
    }
    out
}
