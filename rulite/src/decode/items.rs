//! The DecodingItems temp table of spvindecode_core and the
//! orderings the source applies to it, ported from
//! `src/vpic/items.ts`. PostgreSQL semantics: in DESC order NULLs
//! sort first. `created_on` is epoch millis here (the TS port's
//! timestamp strings order identically).

use std::cmp::Ordering;

/// One row of the DecodingItems temp table (mirror of the TS
/// `DecodingItem` in src/vpic/types.ts).
#[derive(Debug, Clone)]
pub struct DecodingItem {
    pub seq: i64,
    pub pass: i64,
    pub created_on: Option<f64>,
    pub pattern_id: Option<i64>,
    pub keys: Option<String>,
    pub vin_schema_id: Option<i64>,
    pub wmi_id: Option<i64>,
    pub element_id: i64,
    pub attribute_id: Option<String>,
    pub value: Option<String>,
    pub source: String,
    pub priority: i64,
    pub to_be_qced: Option<bool>,
    pub resolved: Option<String>,
}

/// Fields of a new item (everything but seq/pass, which the list
/// assigns — the TS `NewItem`).
#[derive(Debug, Clone)]
pub struct NewItem {
    pub created_on: Option<f64>,
    pub pattern_id: Option<i64>,
    pub keys: Option<String>,
    pub vin_schema_id: Option<i64>,
    pub wmi_id: Option<i64>,
    pub element_id: i64,
    pub attribute_id: Option<String>,
    pub value: Option<String>,
    pub source: String,
    pub priority: i64,
    pub to_be_qced: Option<bool>,
    pub resolved: Option<String>,
}

pub struct ItemList {
    pub pass: i64,
    next_seq: i64,
    pub items: Vec<DecodingItem>,
}

impl ItemList {
    pub fn new(pass: i64) -> ItemList {
        ItemList {
            pass,
            next_seq: 1,
            items: Vec::new(),
        }
    }

    pub fn add(&mut self, item: NewItem) -> &DecodingItem {
        let full = DecodingItem {
            seq: self.next_seq,
            pass: self.pass,
            created_on: item.created_on,
            pattern_id: item.pattern_id,
            keys: item.keys,
            vin_schema_id: item.vin_schema_id,
            wmi_id: item.wmi_id,
            element_id: item.element_id,
            attribute_id: item.attribute_id,
            value: item.value,
            source: item.source,
            priority: item.priority,
            to_be_qced: item.to_be_qced,
            resolved: item.resolved,
        };
        self.next_seq += 1;
        self.items.push(full);
        self.items.last().unwrap()
    }

    pub fn for_element(&self, element_id: i64) -> Vec<&DecodingItem> {
        self.items
            .iter()
            .filter(|d| d.element_id == element_id)
            .collect()
    }

    pub fn has_element(&self, element_id: i64) -> bool {
        self.items.iter().any(|d| d.element_id == element_id)
    }

    pub fn remove_where(&mut self, predicate: impl Fn(&DecodingItem) -> bool) {
        self.items.retain(|d| !predicate(d));
    }
}

/// Comparator for `ORDER BY x DESC` on nullable timestamps:
/// NULLs first, then descending.
pub fn nulls_first_desc(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(x), Some(y)) => y.total_cmp(&x),
    }
}

/// Comparator for `ORDER BY x DESC` on nullable numbers:
/// NULLs first, then descending.
pub fn nulls_first_desc_number(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(x), Some(y)) => y.cmp(&x),
    }
}

fn text_asc(a: &str, b: &str) -> Ordering {
    a.cmp(b)
}

/**
 * RANK() order used to keep one item per element:
 *   Priority DESC, CreatedOn DESC, LENGTH(REPLACE(Keys,'*','')) ASC,
 *   REPLACE(REPLACE(Keys,'[',''),']','') ASC, id ASC
 */
pub fn compare_rank(a: &DecodingItem, b: &DecodingItem) -> Ordering {
    let keys_a = a.keys.as_deref().unwrap_or("");
    let keys_b = b.keys.as_deref().unwrap_or("");
    b.priority
        .cmp(&a.priority)
        .then_with(|| nulls_first_desc(a.created_on, b.created_on))
        .then_with(|| {
            keys_a
                .replace('*', "")
                .chars()
                .count()
                .cmp(&keys_b.replace('*', "").chars().count())
        })
        .then_with(|| {
            text_asc(
                &keys_a.replace(['[', ']'], ""),
                &keys_b.replace(['[', ']'], ""),
            )
        })
        .then_with(|| a.seq.cmp(&b.seq))
}

/// PostgreSQL cast of text to integer: optional surrounding
/// spaces and sign; otherwise null.
pub fn pg_int(text: Option<&str>) -> Option<i64> {
    let text = text?;
    let t = text.trim();
    let (sign, digits) = match t.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    // Number.isSafeInteger in the TS port
    const MAX_SAFE: i64 = (1i64 << 53) - 1;
    let v = sign * n;
    if v.abs() > MAX_SAFE {
        return None;
    }
    Some(v)
}
