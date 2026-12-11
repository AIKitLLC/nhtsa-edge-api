//! Port of vpic.spVinDecode_ErrorCode, 1:1 from
//! `src/vpic/decode-errors.ts`: suggests corrections for VIN
//! positions no pattern accepts (codes 2, 3, 4, 5) and reports
//! positions no decoding item used (code 14).
//!
//! Valid characters come only from vpic.WMIYearValidChars (the
//! snapshot's `valid_chars` table, read through the ranges index).

use super::items::DecodingItem;
use super::keys::{pg_substring, valid_chars_in_key};
use super::vin::{vin_check_digit, vin_wmi};
use super::WmiRecord;
use crate::Snapshot;
use std::collections::{BTreeMap, HashSet};

pub struct ErrorCodeResult {
    pub return_code: String,
    pub corrected_vin: String,
    pub error_bytes: String,
    pub unused_positions: Option<String>,
}

/// Sort as in the source: '_' first, then by character.
fn sort_chars(chars: &HashSet<char>) -> Vec<char> {
    let mut v: Vec<char> = chars.iter().copied().collect();
    v.sort_by(|a, b| {
        if *a == '_' && *b != '_' {
            std::cmp::Ordering::Less
        } else if *b == '_' && *a != '_' {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });
    v
}

/// Valid characters per VIN position for (wmi, modelYear), from
/// WMIYearValidChars.
fn valid_chars_for_year(
    snap: &Snapshot,
    wmi: Option<&WmiRecord>,
    model_year: Option<i64>,
) -> BTreeMap<i64, HashSet<char>> {
    let mut by_position: BTreeMap<i64, HashSet<char>> = BTreeMap::new();
    let (Some(w), Some(year)) = (wmi, model_year) else {
        return by_position;
    };
    for (pos, chars) in snap.valid_chars(&w.wmi, year) {
        by_position.insert(pos, chars.chars().collect());
    }
    by_position
}

pub fn sp_vin_decode_error_code(
    snap: &Snapshot,
    raw_vin: &str,
    model_year: Option<i64>,
    wmi: Option<&WmiRecord>,
    pass_items: &[DecodingItem],
) -> ErrorCodeResult {
    let mut result = ErrorCodeResult {
        return_code: String::new(),
        corrected_vin: String::new(),
        error_bytes: String::new(),
        unused_positions: None,
    };
    let var_wmi = vin_wmi(raw_vin);
    let vin = raw_vin.trim();
    let vin_chars: Vec<char> = vin.chars().collect();
    let char_at = |i: usize| -> char {
        // JS charAt: 1-based via charAt(i-1); out of range gives ""
        if i == 0 {
            '\0'
        } else {
            vin_chars.get(i - 1).copied().unwrap_or('\0')
        }
    };

    if var_wmi.chars().count() < 3 {
        result.return_code += " 6 ";
        return result;
    }

    let valid = valid_chars_for_year(snap, wmi, model_year);

    let mut corrected = String::new();
    let mut replacements = String::new();
    let mut cnt_errors = 0i64;
    let mut last_error_pos = 0i64;
    let mut last_replacements = String::new();
    let n: i64 = if var_wmi.chars().count() == 6 { 11 } else { 14 };

    let mut i = 3i64;
    while i < n && i < vin_chars.len() as i64 {
        i += 1;
        let c = char_at(i as usize);
        let r: String;
        if i == 9 || i == 10 {
            r = c.to_string();
        } else if let Some(set) = valid.get(&i) {
            if !set.is_empty() {
                if set.contains(&c) {
                    r = c.to_string();
                } else {
                    r = "!".to_string();
                    let x: String = sort_chars(set).into_iter().collect();
                    replacements += &format!("({i}:{x})");
                    cnt_errors += 1;
                    last_error_pos = i;
                    last_replacements = x;
                }
            } else {
                r = c.to_string();
            }
        } else {
            r = c.to_string();
        }
        corrected.push_str(&r);
    }

    corrected = if var_wmi.chars().count() == 3 {
        format!("{var_wmi}{corrected}")
    } else {
        format!(
            "{}{}{}",
            var_wmi.chars().take(3).collect::<String>(),
            corrected,
            var_wmi.chars().skip(3).collect::<String>()
        )
    };
    if vin_chars.len() > corrected.chars().count() {
        corrected += &pg_substring(vin, corrected.chars().count() as i64 + 1, Some(3));
    }

    let with_char = |c: char| -> String {
        format!(
            "{}{}{}",
            pg_substring(vin, 1, Some(last_error_pos - 1)),
            c,
            pg_substring(vin, last_error_pos + 1, Some(17 - last_error_pos))
        )
    };

    if cnt_errors == 1 {
        if last_replacements.chars().count() == 1 {
            corrected = with_char(last_replacements.chars().next().unwrap());
            result.return_code += " 2 ";
            result.corrected_vin = corrected.clone();
            result.error_bytes = replacements.clone();
        } else {
            let mut good = 0;
            let mut new_replacements = String::new();
            let mut corrected1 = String::new();
            for c in last_replacements.chars() {
                let tmp_vin = with_char(c);
                let lhs: String = tmp_vin
                    .chars()
                    .nth(8)
                    .map(|x| x.to_string())
                    .unwrap_or_default();
                if lhs == vin_check_digit(&tmp_vin) {
                    good += 1;
                    new_replacements.push(c);
                    corrected1 = tmp_vin;
                }
            }
            if good == 1 {
                result.return_code += " 3 ";
                result.corrected_vin = corrected1;
                result.error_bytes = format!("({last_error_pos}:{new_replacements})");
            } else {
                result.return_code += " 4 ";
                result.corrected_vin = corrected.clone();
                result.error_bytes = format!("({last_error_pos}:{last_replacements})");
            }
        }
    }

    if cnt_errors > 1 {
        result.return_code += " 5 ";
        result.corrected_vin = corrected;
        result.error_bytes = replacements;
    }

    // Unused positions: characters of positions 4-8 and 11 no
    // pattern item's keys accept
    let mut used: HashSet<String> = HashSet::new();
    let mut sorted_items: Vec<&DecodingItem> = pass_items.iter().collect();
    sorted_items.sort_by_key(|d| d.seq);
    for item in sorted_items {
        if !item.source.to_lowercase().contains("pattern") {
            continue;
        }
        let key = item.keys.as_deref().unwrap_or("");
        if key.is_empty() {
            continue;
        }
        for (pos, c) in valid_chars_in_key(key) {
            if c != "|" {
                used.insert(format!("{}:{}", pos + 3, c));
            }
        }
    }

    let ubound = 11.min(vin_chars.len() as i64);
    let mut unused: Vec<i64> = Vec::new();
    for p in 4..=ubound {
        if ![4, 5, 6, 7, 8, 11].contains(&p) {
            continue;
        }
        if !used.contains(&format!("{p}:{}", char_at(p as usize))) {
            unused.push(p);
        }
    }

    if !unused.is_empty() {
        result.return_code += " 14 ";
        result.unused_positions = Some(
            unused
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }

    result
}
