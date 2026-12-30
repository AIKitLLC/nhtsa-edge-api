//! nhtsa-rulite — the NHTSA vPIC dataset as a native rulite snapshot.
//!
//! WHY: the Worker's decode path reads ~143 MB of bucketed JSON
//! assets through a 4 MB LRU cache because the whole dataset does
//! not fit a Worker's 128 MB RAM. A rulite snapshot stores the same
//! derived data in compressed columns (`.ccol`): measured
//! 31,630,023 live bytes for the full vPICList_lite_2026_11 dump
//! (22.1% of the JSON assets), with microsecond lookups, in a
//! format an agent can search and query through the rulite-mcp
//! catalog form (see `catalog.json` / `CATALOG.md` next to this
//! crate, and `docs/RULITE.md` in the repo).
//!
//! WHAT: 23 flat tables (see [`TABLES`]) ingested from the JSON
//! assets this repo already builds (`scripts/vpic/build-assets.ts`).
//! TEXT rides rulite's dictionary + f64 codes; timestamps are
//! stored as epoch-millis f64 (a timestamp dictionary is ~useless:
//! 724k near-unique values); SQL NULL is a sentinel (`""` / `-1`)
//! plus explicit `*_is_null` flag columns where it matters.
//!
//! HOW: [`build_snapshot`] writes the snapshot (compressed store —
//! the raw store measured 170 MB, larger than the JSON, and is
//! never used here) plus a build-time `ranges` index: ingest
//! appends rows key-block by key-block, so the builder records
//! each block's (start, count) in the `ranges` table and every
//! decode-path lookup becomes an O(1) block read instead of a
//! linear scan. [`Snapshot`] opens the snapshot and answers the
//! lookups a VIN decode is built from; the [`decode`] module is
//! a full port of `spVinDecode` (pattern selection, tie-breaks,
//! conversions, vehicle specs, error codes) over those lookups —
//! see its docs for the parity gate.
//!
//! Honest limits (measured, 2026-12-11):
//! - `Store::open` loads every column into RAM (~2–5 s, ~275 MB
//!   RSS for the full snapshot) — rul-sqlite issue #111
//!   (streaming / mmap-backed columns) is the blocker for
//!   in-Worker use. The native offline path is what ships today.
//! - The store does not GC superseded epoch files; a snapshot dir
//!   can hold orphan files. [`live_size`] reports the bytes the
//!   MANIFEST actually references — that is the honest size.

pub mod decode;
pub mod web_export;

use rulite_columns::TextColumn;
use rulite_store::{ColKind, Column, ColumnBatch, ColumnDef, Store, TableData};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

const F: ColKind = ColKind::F64;
const T: ColKind = ColKind::Text;

/// One snapshot table: id (as written in the store), name, and
/// (column, kind) in stored order. Single source of truth shared by
/// the builder, the queries and the parity tests; `catalog.json`
/// carries the same names for agents.
pub struct TableSpec {
    pub id: u64,
    pub name: &'static str,
    pub columns: &'static [(&'static str, ColKind)],
}

macro_rules! tspec {
    ($id:expr, $name:expr, $(($c:expr, $k:expr)),+) => {
        TableSpec { id: $id, name: $name, columns: &[$(($c, $k)),+] }
    };
}

pub const TABLES: &[TableSpec] = &[
    tspec!(1, "makes", ("make_id", F), ("name", T)),
    tspec!(2, "models", ("make_id", F), ("model_id", F), ("name", T)),
    tspec!(
        3,
        "wmi",
        ("wmi", T),
        ("wmi_id", F),
        ("manufacturer_id", F),
        ("manufacturer_name", T),
        ("vehicle_type_id", F),
        ("vehicle_type_name", T),
        ("changed_on_ms", F),
        ("truck_type_id", F),
        ("public_availability_ms", F),
        ("manufacturer_name_is_null", F),
        ("vehicle_type_name_is_null", F)
    ),
    tspec!(4, "wmi_makes", ("wmi", T), ("make_id", F), ("make_name", T)),
    tspec!(
        5,
        "wmi_schemas",
        ("wmi", T),
        ("schema_id", F),
        ("year_from", F),
        ("year_to", F)
    ),
    tspec!(
        6,
        "patterns",
        ("schema_id", F),
        ("pattern_id", F),
        ("keys", T),
        ("element_id", F),
        ("attribute_id", T),
        ("resolved", T),
        ("resolved_is_null", F),
        ("changed_on_ms", F)
    ),
    tspec!(
        7,
        "model_makes",
        ("bucket_id", F),
        ("model_id", F),
        ("make_id", F),
        ("make_name", T)
    ),
    tspec!(
        8,
        "spec_values",
        ("schema_id", F),
        ("make_id", F),
        ("group_id", F),
        ("element_id", F),
        ("attribute_id", T),
        ("resolved", T),
        ("resolved_is_null", F),
        ("changed_on_ms", F),
        ("group_seq", F)
    ),
    tspec!(
        9,
        "spec_keys",
        ("schema_id", F),
        ("group_id", F),
        ("element_id", F),
        ("attribute_id", T),
        ("group_seq", F)
    ),
    tspec!(10, "spec_models", ("schema_id", F), ("model_id", F)),
    tspec!(11, "spec_years", ("schema_id", F), ("year", F)),
    tspec!(
        12,
        "valid_chars",
        ("wmi", T),
        ("year", F),
        ("pos", F),
        ("chars", T)
    ),
    tspec!(13, "wmi_checkdigit", ("wmi", T), ("vin", T)),
    tspec!(
        14,
        "elements",
        ("element_id", F),
        ("name", T),
        ("code", T),
        ("group_name", T),
        ("data_type", T),
        ("decode", T),
        ("decode_is_null", F),
        ("is_private", F),
        ("weight", F),
        ("weight_is_null", F),
        ("group_name_is_null", F)
    ),
    tspec!(
        15,
        "defaults",
        ("element_id", F),
        ("vehicle_type_id", F),
        ("default_value", T),
        ("resolved", T),
        ("changed_on_ms", F),
        ("resolved_is_null", F)
    ),
    tspec!(
        16,
        "engine_patterns",
        ("model_key", T),
        ("element_id", F),
        ("attribute_id", T),
        ("resolved", T),
        ("changed_on_ms", F),
        ("resolved_is_null", F)
    ),
    tspec!(17, "vin_descriptors", ("descriptor", T), ("year", F)),
    tspec!(
        18,
        "error_codes",
        ("error_id", F),
        ("name", T),
        ("additional_text", T),
        ("additional_is_null", F),
        ("weight", F),
        ("weight_is_null", F)
    ),
    tspec!(
        19,
        "conversions",
        ("conversion_id", F),
        ("from_element_id", F),
        ("to_element_id", F),
        ("formula", T)
    ),
    tspec!(
        20,
        "spec_schemas",
        ("schema_id", F),
        ("make_id", F),
        ("vehicle_type_id", F),
        ("to_be_qced", F)
    ),
    tspec!(21, "schemas", ("schema_id", F), ("to_be_qced", F)),
    tspec!(22, "core_meta", ("key", T), ("value", T)),
    // Build-time point/range index (see `index` module docs in
    // CATALOG.md): one row per contiguous key block of an indexed
    // table. key_a/key_b are the lookup keys (dictionary code for
    // text keys, the number itself for numeric keys; key_b = -1
    // when the lookup has a single key). Sorted by
    // (table_id, key_a, key_b) at build time.
    tspec!(
        30,
        "ranges",
        ("table_id", F),
        ("key_a", F),
        ("key_b", F),
        ("start", F),
        ("count", F)
    ),
];

pub fn table_id(name: &str) -> Option<u64> {
    TABLES.iter().find(|t| t.name == name).map(|t| t.id)
}

fn defs(spec: &TableSpec) -> Vec<ColumnDef> {
    spec.columns
        .iter()
        .map(|(n, k)| ColumnDef {
            name: n.to_string(),
            kind: *k,
        })
        .collect()
}

// ---------------------------------------------------------------------
// JSON asset reading helpers (the assets are this repo's own build
// output: build/assets/vpic/{core.json,wmi,schema,spec,catalog}).
// ---------------------------------------------------------------------

fn read_json(p: &Path) -> Result<Value, String> {
    let s = std::fs::read_to_string(p).map_err(|e| format!("read {}: {e}", p.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("parse {}: {e}", p.display()))
}

fn list_json(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("read_dir {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    v.sort();
    Ok(v)
}

fn as_f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(-1.0)
}

fn as_s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// "YYYY-MM-DD HH:MM:SS.mmm" -> epoch millis (UTC, civil-days
/// algorithm). vPIC timestamps are stored as numbers because a
/// dictionary over them is ~all-unique values (724,146 distinct
/// `changedOn` over 1,349,305 pattern rows in the 2026_11 dump).
fn parse_ts(s: &str) -> f64 {
    if s.len() < 19 {
        return -1.0;
    }
    let b = s.as_bytes();
    let _ = b;
    let num = |a: usize, n: usize| -> i64 { s[a..a + n].parse().unwrap_or(0) };
    let (y, m, d) = (num(0, 4), num(5, 2), num(8, 2));
    let (hh, mm, ss) = (num(11, 2), num(14, 2), num(17, 2));
    let ms: i64 = if s.len() >= 23 { num(20, 3) } else { 0 };
    // days from civil (Howard Hinnant)
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    (((days * 24 + hh) * 60 + mm) * 60 + ss) as f64 * 1000.0 + ms as f64
}

fn ts_of(v: &Value) -> f64 {
    match v.as_str() {
        Some(s) => parse_ts(s),
        None => -1.0,
    }
}

// ---------------------------------------------------------------------
// Column accumulators (ingest builds one batch per table section).
// ---------------------------------------------------------------------

enum ColAcc {
    F(Vec<f64>),
    S(Vec<String>),
}

impl ColAcc {
    fn push_f(&mut self, x: f64) {
        if let ColAcc::F(v) = self {
            v.push(x)
        }
    }
    fn push_s(&mut self, x: String) {
        if let ColAcc::S(v) = self {
            v.push(x)
        }
    }
    fn into_batch(self) -> ColumnBatch {
        match self {
            ColAcc::F(v) => ColumnBatch::F64(v),
            ColAcc::S(v) => ColumnBatch::Text(v),
        }
    }
}

fn new_cols(spec: &TableSpec) -> Vec<ColAcc> {
    spec.columns
        .iter()
        .map(|(_, k)| match k {
            ColKind::F64 => ColAcc::F(Vec::new()),
            _ => ColAcc::S(Vec::new()),
        })
        .collect()
}

fn flush(store: &Store, spec: &TableSpec, cols: Vec<ColAcc>) -> Result<Vec<ColAcc>, String> {
    let batch: Vec<ColumnBatch> = cols.into_iter().map(|c| c.into_batch()).collect();
    if !batch.is_empty() {
        store
            .append(spec.id, batch)
            .map_err(|e| format!("append {}: {e:?}", spec.name))?;
    }
    Ok(new_cols(spec))
}

fn spec_of(id: u64) -> &'static TableSpec {
    TABLES.iter().find(|t| t.id == id).expect("table id")
}

/// Build-time range log for the `ranges` index table (id 30).
/// Ingest appends rows key-block by key-block (all rows of one
/// lookup key are contiguous in every indexed table), so a range
/// is just (table, key_a, key_b, start, count). Sorted and written
/// once at the end of the build.
#[derive(Default)]
struct RangeLog {
    v: Vec<(f64, f64, f64, f64, f64)>,
}

impl RangeLog {
    fn push(&mut self, table: f64, key_a: f64, key_b: f64, start: usize, count: usize) {
        if count > 0 {
            self.v
                .push((table, key_a, key_b, start as f64, count as f64));
        }
    }
    fn flush_sorted(self, store: &Store) -> Result<(), String> {
        let mut v = self.v;
        v.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
        });
        let spec = spec_of(30);
        let mut c = new_cols(spec);
        for (t, ka, kb, s, n) in v {
            c[0].push_f(t);
            c[1].push_f(ka);
            c[2].push_f(kb);
            c[3].push_f(s);
            c[4].push_f(n);
        }
        flush(store, spec, c)?;
        Ok(())
    }
}

/// Mirrors the dictionary codes rulite-columns assigns to one
/// text column (first-appearance order, see `Dictionary::intern`),
/// so the builder can key ranges by the same codes the query side
/// resolves with `TextColumn::code_of`.
#[derive(Default)]
struct DictMirror {
    map: HashMap<String, f64>,
}

impl DictMirror {
    fn code(&mut self, s: &str) -> f64 {
        let next = self.map.len() as f64;
        *self.map.entry(s.to_string()).or_insert(next)
    }
}

// ---------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------

pub struct BuildReport {
    pub rows: Vec<(String, usize)>,
    pub total_rows: usize,
    pub live_bytes: u64,
    pub elapsed_ms: u128,
}

/// Bytes the snapshot's MANIFEST actually references (the store
/// does not GC superseded epoch files, so directory size overstates
/// the snapshot; live size is the honest number).
pub fn live_size(dir: &Path) -> u64 {
    let manifest = std::fs::read_to_string(dir.join("MANIFEST")).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut total = std::fs::metadata(dir.join("MANIFEST"))
        .map(|m| m.len())
        .unwrap_or(0);
    for tok in manifest.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let t = tok.trim();
        if (t.ends_with(".col")
            || t.ends_with(".ccol")
            || t.ends_with(".dict")
            || t.ends_with(".vec"))
            && seen.insert(t.to_string())
        {
            if let Ok(m) = std::fs::metadata(dir.join(t)) {
                total += m.len();
            }
        }
    }
    total
}

/// Build a compressed rulite snapshot from the vPIC JSON assets
/// (`assets` = the directory holding core.json + wmi/ + schema/ +
/// spec/ + catalog/, i.e. `build/assets/vpic` in this repo).
/// `out` is created fresh (removed first if present). Compressed
/// columns are mandatory — see the crate docs.
pub fn build_snapshot(assets: &Path, out: &Path) -> Result<BuildReport, String> {
    let t_all = Instant::now();
    let _ = std::fs::remove_dir_all(out);
    let store = Store::open_compressed(out).map_err(|e| format!("open_compressed: {e:?}"))?;
    for spec in TABLES {
        store
            .create_table(spec.id, spec.name, defs(spec), vec![])
            .map_err(|e| format!("create_table {}: {e:?}", spec.name))?;
    }
    let sp = |id: u64| spec_of(id);
    let mut ranges = RangeLog::default();

    // ---- catalog: makes + models ----
    {
        let makes = read_json(&assets.join("catalog/makes.json"))?;
        let mut c = new_cols(sp(1));
        for m in makes.as_array().ok_or("catalog/makes.json: not an array")? {
            c[0].push_f(as_f(&m["id"]));
            c[1].push_s(as_s(&m["name"]));
        }
        flush(&store, sp(1), c)?;
        let mut c = new_cols(sp(2));
        let mut rows = 0usize;
        for f in list_json(&assets.join("catalog/models"))? {
            let b = read_json(&f)?;
            for (mid, lst) in b.as_object().ok_or("catalog/models: not an object")? {
                let lst = lst.as_array().ok_or("catalog/models: not a list")?;
                ranges.push(2.0, mid.parse().unwrap_or(-1.0), -1.0, rows, lst.len());
                for m in lst {
                    c[0].push_f(mid.parse().unwrap_or(-1.0));
                    c[1].push_f(as_f(&m["id"]));
                    c[2].push_s(as_s(&m["name"]));
                    rows += 1;
                }
            }
        }
        flush(&store, sp(2), c)?;
    }

    // ---- core.json: elements, defaults, engineModels, vinDescriptors,
    //      errorCodes, conversions, meta ----
    {
        let core = read_json(&assets.join("core.json"))?;
        let mut c = new_cols(sp(14));
        for e in core["elements"].as_array().ok_or("core.elements")? {
            c[0].push_f(as_f(&e["id"]));
            c[1].push_s(as_s(&e["name"]));
            c[2].push_s(as_s(&e["code"]));
            c[3].push_s(as_s(&e["groupName"]));
            c[4].push_s(as_s(&e["dataType"]));
            c[5].push_s(as_s(&e["decode"]));
            c[6].push_f(if e["decode"].is_null() { 1.0 } else { 0.0 });
            c[7].push_f(if e["isPrivate"].as_bool().unwrap_or(false) {
                1.0
            } else {
                0.0
            });
            c[8].push_f(as_f(&e["weight"]));
            c[9].push_f(if e["weight"].is_null() { 1.0 } else { 0.0 });
            c[10].push_f(if e["groupName"].is_null() { 1.0 } else { 0.0 });
        }
        flush(&store, sp(14), c)?;
        let mut c = new_cols(sp(15));
        for e in core["defaults"].as_array().ok_or("core.defaults")? {
            c[0].push_f(as_f(&e["elementId"]));
            c[1].push_f(as_f(&e["vehicleTypeId"]));
            c[2].push_s(as_s(&e["defaultValue"]));
            c[3].push_s(as_s(&e["resolved"]));
            c[4].push_f(ts_of(&e["changedOn"]));
            c[5].push_f(if e["resolved"].is_null() { 1.0 } else { 0.0 });
        }
        flush(&store, sp(15), c)?;
        let mut c = new_cols(sp(16));
        for (k, lst) in core["engineModels"]
            .as_object()
            .ok_or("core.engineModels")?
        {
            for e in lst.as_array().ok_or("core.engineModels[]")? {
                c[0].push_s(k.clone());
                c[1].push_f(as_f(&e["elementId"]));
                c[2].push_s(as_s(&e["attributeId"]));
                c[3].push_s(as_s(&e["resolved"]));
                c[4].push_f(ts_of(&e["changedOn"]));
                c[5].push_f(if e["resolved"].is_null() { 1.0 } else { 0.0 });
            }
        }
        flush(&store, sp(16), c)?;
        let mut c = new_cols(sp(17));
        for (k, v) in core["vinDescriptors"]
            .as_object()
            .ok_or("core.vinDescriptors")?
        {
            c[0].push_s(k.clone());
            c[1].push_f(as_f(v));
        }
        flush(&store, sp(17), c)?;
        let mut c = new_cols(sp(18));
        for e in core["errorCodes"].as_array().ok_or("core.errorCodes")? {
            c[0].push_f(as_f(&e["id"]));
            c[1].push_s(as_s(&e["name"]));
            c[2].push_s(as_s(&e["additionalErrorText"]));
            c[3].push_f(if e["additionalErrorText"].is_null() {
                1.0
            } else {
                0.0
            });
            c[4].push_f(as_f(&e["weight"]));
            c[5].push_f(if e["weight"].is_null() { 1.0 } else { 0.0 });
        }
        flush(&store, sp(18), c)?;
        let mut c = new_cols(sp(19));
        for e in core["conversions"].as_array().ok_or("core.conversions")? {
            c[0].push_f(as_f(&e["id"]));
            c[1].push_f(as_f(&e["fromElementId"]));
            c[2].push_f(as_f(&e["toElementId"]));
            c[3].push_s(as_s(&e["formula"]));
        }
        flush(&store, sp(19), c)?;
        let mut c = new_cols(sp(22));
        c[0].push_s("dump_version".to_string());
        c[1].push_s(as_s(&core["dumpVersion"]));
        for k in ["wmi", "schema", "spec", "catalog"] {
            c[0].push_s(format!("buckets_{k}"));
            c[1].push_s(as_f(&core["buckets"][k]).to_string());
        }
        flush(&store, sp(22), c)?;
    }

    // ---- wmi buckets (+ flattened children) ----
    {
        let mut c3 = new_cols(sp(3));
        let mut c4 = new_cols(sp(4));
        let mut c5 = new_cols(sp(5));
        let mut c12 = new_cols(sp(12));
        let mut c13 = new_cols(sp(13));
        // Per-column dictionary mirrors, for range keys.
        let (mut d3, mut d4, mut d5, mut d12) = (
            DictMirror::default(),
            DictMirror::default(),
            DictMirror::default(),
            DictMirror::default(),
        );
        let (mut n3, mut n4, mut n5, mut n12) = (0usize, 0usize, 0usize, 0usize);
        for f in list_json(&assets.join("wmi"))? {
            let b = read_json(&f)?;
            for (wmi, r) in b.as_object().ok_or("wmi bucket: not an object")? {
                ranges.push(3.0, d3.code(wmi), -1.0, n3, 1);
                n3 += 1;
                c3[0].push_s(wmi.clone());
                c3[1].push_f(as_f(&r["id"]));
                c3[2].push_f(as_f(&r["manufacturerId"]));
                c3[3].push_s(as_s(&r["manufacturerName"]));
                c3[4].push_f(as_f(&r["vehicleTypeId"]));
                c3[5].push_s(as_s(&r["vehicleTypeName"]));
                c3[6].push_f(ts_of(&r["changedOn"]));
                c3[7].push_f(as_f(&r["truckTypeId"]));
                c3[8].push_f(ts_of(&r["publicAvailabilityDate"]));
                c3[9].push_f(if r["manufacturerName"].is_null() {
                    1.0
                } else {
                    0.0
                });
                c3[10].push_f(if r["vehicleTypeName"].is_null() {
                    1.0
                } else {
                    0.0
                });
                let makes = r["makes"].as_array().ok_or("wmi.makes")?;
                if !makes.is_empty() {
                    // Mirror codes may only be consumed when a row
                    // is actually pushed (dictionary first-appearance
                    // order must match the column exactly).
                    let code = d4.code(wmi);
                    ranges.push(4.0, code, -1.0, n4, makes.len());
                }
                for mk in makes {
                    c4[0].push_s(wmi.clone());
                    c4[1].push_f(as_f(&mk[0]));
                    c4[2].push_s(as_s(&mk[1]));
                    n4 += 1;
                }
                let schemas = r["schemas"].as_array().ok_or("wmi.schemas")?;
                if !schemas.is_empty() {
                    let code = d5.code(wmi);
                    ranges.push(5.0, code, -1.0, n5, schemas.len());
                }
                for sc in schemas {
                    c5[0].push_s(wmi.clone());
                    c5[1].push_f(as_f(&sc[0]));
                    c5[2].push_f(as_f(&sc[1]));
                    c5[3].push_f(as_f(&sc[2]));
                    n5 += 1;
                }
                let mut code12: Option<f64> = None;
                for (year, posmap) in r["validCharsByYear"]
                    .as_object()
                    .ok_or("wmi.validCharsByYear")?
                {
                    let posmap = posmap.as_object().ok_or("validCharsByYear[]")?;
                    if posmap.is_empty() {
                        continue;
                    }
                    let code = *code12.get_or_insert_with(|| d12.code(wmi));
                    ranges.push(12.0, code, year.parse().unwrap_or(-1.0), n12, posmap.len());
                    for (pos, chars) in posmap {
                        c12[0].push_s(wmi.clone());
                        c12[1].push_f(year.parse().unwrap_or(-1.0));
                        c12[2].push_f(pos.parse().unwrap_or(-1.0));
                        c12[3].push_s(as_s(chars));
                        n12 += 1;
                    }
                }
                for vin in r["checkDigitExceptions"]
                    .as_array()
                    .ok_or("wmi.checkDigitExceptions")?
                {
                    c13[0].push_s(wmi.clone());
                    c13[1].push_s(as_s(vin));
                }
            }
        }
        flush(&store, sp(3), c3)?;
        flush(&store, sp(4), c4)?;
        flush(&store, sp(5), c5)?;
        flush(&store, sp(12), c12)?;
        flush(&store, sp(13), c13)?;
    }

    // ---- schema buckets: patterns (batched) + model_makes + schema meta ----
    {
        let mut c = new_cols(sp(6));
        let mut rows = 0usize;
        let mut c7 = new_cols(sp(7));
        let mut rows7 = 0usize;
        let mut c21 = new_cols(sp(21));
        let mut rows21 = 0usize;
        for f in list_json(&assets.join("schema"))? {
            let bucket_id: f64 = f
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse().ok())
                .unwrap_or(-1.0);
            let b = read_json(&f)?;
            for (sid, rec) in b["schemas"].as_object().ok_or("schema bucket: schemas")? {
                let sidf: f64 = sid.parse().unwrap_or(-1.0);
                ranges.push(21.0, sidf, -1.0, rows21, 1);
                rows21 += 1;
                c21[0].push_f(sidf);
                c21[1].push_f(if rec["toBeQCed"].as_bool().unwrap_or(false) {
                    1.0
                } else {
                    0.0
                });
                let pats = rec["patterns"].as_array().ok_or("schema.patterns")?;
                ranges.push(6.0, sidf, -1.0, rows, pats.len());
                for p in pats {
                    c[0].push_f(sidf);
                    c[1].push_f(as_f(&p[0]));
                    c[2].push_s(as_s(&p[1]));
                    c[3].push_f(as_f(&p[2]));
                    c[4].push_s(as_s(&p[3]));
                    let is_null = if p[4].is_null() { 1.0 } else { 0.0 };
                    c[5].push_s(as_s(&p[4]));
                    c[6].push_f(is_null);
                    c[7].push_f(ts_of(&p[5]));
                    rows += 1;
                    if rows.is_multiple_of(200_000) {
                        c = flush(&store, sp(6), c)?;
                    }
                }
            }
            for (mid, makes) in b["modelMakes"]
                .as_object()
                .ok_or("schema bucket: modelMakes")?
            {
                let makes = makes.as_array().ok_or("modelMakes[]")?;
                ranges.push(
                    7.0,
                    bucket_id,
                    mid.parse().unwrap_or(-1.0),
                    rows7,
                    makes.len(),
                );
                for mk in makes {
                    c7[0].push_f(bucket_id);
                    c7[1].push_f(mid.parse().unwrap_or(-1.0));
                    c7[2].push_f(as_f(&mk[0]));
                    c7[3].push_s(as_s(&mk[1]));
                    rows7 += 1;
                }
            }
        }
        flush(&store, sp(6), c)?;
        flush(&store, sp(7), c7)?;
        flush(&store, sp(21), c21)?;
    }

    // ---- spec buckets ----
    {
        let mut c8 = new_cols(sp(8));
        let mut c9 = new_cols(sp(9));
        let mut c10 = new_cols(sp(10));
        let mut c11 = new_cols(sp(11));
        let mut c20 = new_cols(sp(20));
        let (mut n8, mut n9, mut n10, mut n11, mut n20) = (0usize, 0usize, 0usize, 0usize, 0usize);
        for f in list_json(&assets.join("spec"))? {
            let b = read_json(&f)?;
            for (make_id, lst) in b["byMake"].as_object().ok_or("spec bucket: byMake")? {
                let makef: f64 = make_id.parse().unwrap_or(-1.0);
                let lst = lst.as_array().ok_or("spec byMake[]")?;
                ranges.push(20.0, makef, -1.0, n20, lst.len());
                for s in lst {
                    let sidf = as_f(&s["id"]);
                    c20[0].push_f(sidf);
                    c20[1].push_f(makef);
                    c20[2].push_f(as_f(&s["vehicleTypeId"]));
                    c20[3].push_f(if s["toBeQCed"].as_bool().unwrap_or(false) {
                        1.0
                    } else {
                        0.0
                    });
                    n20 += 1;
                    let models = s["modelIds"].as_array().ok_or("spec.modelIds")?;
                    ranges.push(10.0, sidf, -1.0, n10, models.len());
                    for m in models {
                        c10[0].push_f(sidf);
                        c10[1].push_f(as_f(m));
                        n10 += 1;
                    }
                    let years = s["years"].as_array().ok_or("spec.years")?;
                    ranges.push(11.0, sidf, -1.0, n11, years.len());
                    for y in years {
                        c11[0].push_f(sidf);
                        c11[1].push_f(as_f(y));
                        n11 += 1;
                    }
                    let (start8, start9) = (n8, n9);
                    let (mut cnt8, mut cnt9) = (0usize, 0usize);
                    for (gseq, g) in s["groups"]
                        .as_array()
                        .ok_or("spec.groups")?
                        .iter()
                        .enumerate()
                    {
                        let gid = as_f(&g["id"]);
                        for k in g["keys"].as_array().ok_or("spec group.keys")? {
                            c9[0].push_f(sidf);
                            c9[1].push_f(gid);
                            c9[2].push_f(as_f(&k[0]));
                            c9[3].push_s(as_s(&k[1]));
                            c9[4].push_f(gseq as f64);
                            cnt9 += 1;
                        }
                        for v in g["values"].as_array().ok_or("spec group.values")? {
                            c8[0].push_f(sidf);
                            c8[1].push_f(makef);
                            c8[2].push_f(gid);
                            c8[3].push_f(as_f(&v[0]));
                            c8[4].push_s(as_s(&v[1]));
                            let is_null = if v[2].is_null() { 1.0 } else { 0.0 };
                            c8[5].push_s(as_s(&v[2]));
                            c8[6].push_f(is_null);
                            c8[7].push_f(ts_of(&v[3]));
                            c8[8].push_f(gseq as f64);
                            cnt8 += 1;
                        }
                    }
                    ranges.push(8.0, sidf, -1.0, start8, cnt8);
                    ranges.push(9.0, sidf, -1.0, start9, cnt9);
                    n8 += cnt8;
                    n9 += cnt9;
                }
            }
        }
        flush(&store, sp(8), c8)?;
        flush(&store, sp(9), c9)?;
        flush(&store, sp(10), c10)?;
        flush(&store, sp(11), c11)?;
        flush(&store, sp(20), c20)?;
    }

    ranges.flush_sorted(&store)?;

    drop(store);
    let snap = Snapshot::open(out)?;
    let rows = snap.row_counts();
    let total_rows = rows.iter().map(|(_, n)| n).sum();
    Ok(BuildReport {
        rows,
        total_rows,
        live_bytes: live_size(out),
        elapsed_ms: t_all.elapsed().as_millis(),
    })
}

// ---------------------------------------------------------------------
// Query
// ---------------------------------------------------------------------

pub(crate) fn text_col(t: &TableData, ci: usize) -> &TextColumn {
    match &t.columns[ci] {
        Column::Text(tc) => tc,
        _ => panic!("column {ci} is not text"),
    }
}

pub(crate) fn f64_col(t: &TableData, ci: usize) -> &[f64] {
    t.columns[ci].as_f64()
}

/// First row whose text column `ci` equals `value` (dictionary code
/// compare, then linear scan over codes — the store has no point
/// index yet; see crate docs).
fn find_text_row(t: &TableData, ci: usize, value: &str) -> Option<usize> {
    let col = text_col(t, ci);
    let code = col.code_of(value)? as f64;
    (0..col.len()).find(|&row| col.codes[row] == code)
}

fn rows_where_text(t: &TableData, ci: usize, value: &str) -> Vec<usize> {
    let col = text_col(t, ci);
    match col.code_of(value) {
        Some(code) => {
            let code = code as f64;
            (0..col.len())
                .filter(|&row| col.codes[row] == code)
                .collect()
        }
        None => Vec::new(),
    }
}

pub struct Snapshot {
    /// The on-disk store, when this snapshot was opened from a
    /// directory. `None` for in-memory snapshots (the WASM build,
    /// see [`Snapshot::from_tables`]) — those serve every table
    /// from `tables` instead.
    store: Option<Store>,
    /// In-memory tables. Empty on the native path (tables come
    /// from the store); the whole snapshot on the in-memory path.
    /// Consulted before the store, so a caller can also override
    /// one table of a store-backed snapshot.
    tables: BTreeMap<u64, std::sync::Arc<TableData>>,
    /// The build-time `ranges` index (table 30), loaded once at
    /// open: (table_id, key_a, key_b) -> (start, count). Empty for
    /// snapshots built before the index existed; the lookups then
    /// fall back to the original linear scans. Behind an `Arc` so
    /// [`Snapshot::with_patterns`] forks share it instead of
    /// cloning ~435k entries per decode.
    ranges: std::sync::Arc<HashMap<(i64, i64, i64), (usize, usize)>>,
    /// Row ranges of a lazily merged `patterns` table (the WASM
    /// lazy-shard path, see [`Snapshot::with_patterns`]). When
    /// present, table-6 range lookups consult ONLY this map: the
    /// merged table's layout has nothing to do with the full
    /// snapshot's ranges, and a schema whose shard was not loaded
    /// must read as "no patterns", never as a wrong slice.
    pattern_ranges: Option<HashMap<(i64, i64, i64), (usize, usize)>>,
    /// Materialized decode records, cached across decodes — the
    /// equivalent of the TS VpicStore's parsed-bucket cache (the
    /// TS decoder reuses parsed buckets between VINs; without this
    /// cache the Rust port would re-materialize pattern rows from
    /// the columns on every decode).
    pub(crate) decode_cache: std::sync::RwLock<decode::DecodeCache>,
}

/// One `patterns` row: (pattern_id, keys, element_id,
/// attribute_id, resolved, resolved_is_null, changed_on_ms).
pub type PatternRow = (f64, String, f64, String, String, bool, f64);

/// (model_id, model_name) pair, the unit of the catalog tables.
pub type IdName = (f64, String);

#[derive(Debug, Clone)]
pub struct WmiInfo {
    pub wmi: String,
    pub wmi_id: f64,
    pub manufacturer_id: f64,
    pub manufacturer_name: String,
    pub vehicle_type_id: f64,
    pub vehicle_type_name: String,
    pub makes: Vec<IdName>,
    pub schemas: Vec<(f64, f64, f64)>, // (schema_id, year_from, year_to)
}

impl WmiInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "wmi": self.wmi,
            "wmi_id": self.wmi_id,
            "manufacturer_id": self.manufacturer_id,
            "manufacturer_name": self.manufacturer_name,
            "vehicle_type_id": self.vehicle_type_id,
            "vehicle_type_name": self.vehicle_type_name,
            "makes": self.makes.iter().map(|(id, n)| json!({"make_id": id, "name": n})).collect::<Vec<_>>(),
            "schemas": self.schemas.iter().map(|(id, f, t)| json!({"schema_id": id, "year_from": f, "year_to": t})).collect::<Vec<_>>(),
        })
    }
}

impl Snapshot {
    pub fn open(dir: &Path) -> Result<Snapshot, String> {
        let store = Store::open_compressed(dir).map_err(|e| format!("open_compressed: {e:?}"))?;
        let ranges = {
            let r = store.reader();
            Self::ranges_from(r.table(30))
        };
        Ok(Snapshot {
            store: Some(store),
            tables: BTreeMap::new(),
            ranges: std::sync::Arc::new(ranges),
            pattern_ranges: None,
            decode_cache: std::sync::RwLock::new(decode::DecodeCache::default()),
        })
    }

    /// Build a snapshot entirely from in-memory tables — the WASM
    /// path, where the browser loader parses the same MANIFEST +
    /// `.ccol`/`.dict` files into `TableData` values itself (there
    /// is no filesystem for `Store::open`). The `ranges` index is
    /// rebuilt from table 30 when the map carries it, exactly as
    /// [`Snapshot::open`] does.
    pub fn from_tables(tables: BTreeMap<u64, std::sync::Arc<TableData>>) -> Snapshot {
        let ranges = Self::ranges_from(tables.get(&30).cloned());
        Snapshot {
            store: None,
            tables,
            ranges: std::sync::Arc::new(ranges),
            pattern_ranges: None,
            decode_cache: std::sync::RwLock::new(decode::DecodeCache::default()),
        }
    }

    /// Fork this snapshot with a replacement `patterns` table
    /// (id 6) whose row ranges are `pattern_ranges` — the WASM
    /// lazy-shard path: the browser loads only the pattern shards
    /// of the schemas a VIN needs, merges them into one table in
    /// shard order, and decodes against the fork. Schemas absent
    /// from `pattern_ranges` read as pattern-less, never as a
    /// slice of the wrong rows. All other tables and the shared
    /// `ranges` index carry over; the decode cache starts cold.
    pub fn with_patterns(
        &self,
        patterns: std::sync::Arc<TableData>,
        pattern_ranges: HashMap<(i64, i64, i64), (usize, usize)>,
    ) -> Snapshot {
        let mut tables = self.tables.clone();
        if let Some(store) = &self.store {
            let r = store.reader();
            for spec in TABLES {
                if let Some(t) = r.table(spec.id) {
                    tables.entry(spec.id).or_insert(t);
                }
            }
        }
        tables.insert(6, patterns);
        Snapshot {
            store: None,
            tables,
            ranges: self.ranges.clone(),
            pattern_ranges: Some(pattern_ranges),
            decode_cache: std::sync::RwLock::new(decode::DecodeCache::default()),
        }
    }

    fn ranges_from(t: Option<std::sync::Arc<TableData>>) -> HashMap<(i64, i64, i64), (usize, usize)> {
        let mut ranges = HashMap::new();
        if let Some(t) = t {
            let (tid, ka, kb, st, ct) = (
                f64_col(&t, 0),
                f64_col(&t, 1),
                f64_col(&t, 2),
                f64_col(&t, 3),
                f64_col(&t, 4),
            );
            for i in 0..tid.len() {
                ranges.insert(
                    (tid[i] as i64, ka[i] as i64, kb[i] as i64),
                    (st[i] as usize, ct[i] as usize),
                );
            }
        }
        ranges
    }

    /// Raw table access for the decode module (and diagnostics).
    /// In-memory tables (in-memory snapshots, and the merged
    /// `patterns` table of a [`Snapshot::with_patterns`] fork) are
    /// consulted before the store.
    pub fn table(&self, id: u64) -> Option<std::sync::Arc<TableData>> {
        if let Some(t) = self.tables.get(&id) {
            return Some(t.clone());
        }
        self.store.as_ref().and_then(|s| s.reader().table(id))
    }

    /// The indexed row range for (table, key_a, key_b), if the
    /// snapshot carries a `ranges` index covering it. On a
    /// [`Snapshot::with_patterns`] fork, table-6 lookups consult
    /// only the merged table's own ranges (see the field docs).
    pub fn range(&self, table: u64, key_a: f64, key_b: f64) -> Option<(usize, usize)> {
        if table == 6 {
            if let Some(pr) = &self.pattern_ranges {
                return pr.get(&(6, key_a as i64, key_b as i64)).copied();
            }
        }
        self.ranges
            .get(&(table as i64, key_a as i64, key_b as i64))
            .copied()
    }

    /// Number of range entries in the index (0 on pre-index snapshots).
    pub fn range_count(&self) -> usize {
        self.ranges.len()
    }

    /// (schema_id, pattern rows) for every schema in the patterns
    /// table — one full scan, for benchmarks and diagnostics.
    pub fn pattern_schema_counts(&self) -> Vec<(f64, usize)> {
        let Some(t) = self.table(6) else {
            return Vec::new();
        };
        let sc = f64_col(&t, 0);
        let mut map: HashMap<i64, usize> = HashMap::new();
        for &s in sc {
            *map.entry(s as i64).or_default() += 1;
        }
        let mut v: Vec<(f64, usize)> = map.into_iter().map(|(k, n)| (k as f64, n)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    pub fn row_counts(&self) -> Vec<(String, usize)> {
        TABLES
            .iter()
            .map(|t| (t.name.to_string(), self.table(t.id).map(|x| x.rows()).unwrap_or(0)))
            .collect()
    }

    /// WMI (first 3 VIN chars) -> manufacturer record + its makes
    /// and decode schemas. The decode entry point: everything
    /// `spVinDecode` does starts from this record.
    pub fn lookup_wmi(&self, wmi: &str) -> Option<WmiInfo> {
        let wmi = wmi.to_uppercase();
        let t = self.table(3)?;
        let row = match text_col(&t, 0).code_of(&wmi) {
            Some(code) => match self.range(3, code as f64, -1.0) {
                Some((start, _)) => start,
                None => find_text_row(&t, 0, &wmi)?,
            },
            None => find_text_row(&t, 0, &wmi)?,
        };
        let makes_t = self.table(4)?;
        let makes = self
            .text_block(&makes_t, 4, &wmi)
            .into_iter()
            .map(|row| {
                (
                    f64_col(&makes_t, 1)[row],
                    text_col(&makes_t, 2).value_at(row).to_string(),
                )
            })
            .collect();
        let schemas_t = self.table(5)?;
        let schemas = self
            .text_block(&schemas_t, 5, &wmi)
            .into_iter()
            .map(|row| {
                (
                    f64_col(&schemas_t, 1)[row],
                    f64_col(&schemas_t, 2)[row],
                    f64_col(&schemas_t, 3)[row],
                )
            })
            .collect();
        Some(WmiInfo {
            wmi: wmi.clone(),
            wmi_id: f64_col(&t, 1)[row],
            manufacturer_id: f64_col(&t, 2)[row],
            manufacturer_name: text_col(&t, 3).value_at(row).to_string(),
            vehicle_type_id: f64_col(&t, 4)[row],
            vehicle_type_name: text_col(&t, 5).value_at(row).to_string(),
            makes,
            schemas,
        })
    }

    /// Rows of `table` whose text column 0 equals `value`: the
    /// indexed block when the snapshot has a range for it, else
    /// the original linear scan (pre-index snapshots).
    fn text_block(&self, t: &TableData, table_id: u64, value: &str) -> Vec<usize> {
        if let Some(code) = text_col(t, 0).code_of(value) {
            if let Some((start, count)) = self.range(table_id, code as f64, -1.0) {
                return (start..start + count).collect();
            }
        }
        rows_where_text(t, 0, value)
    }

    /// Make (by exact name, case-insensitive, or numeric id) ->
    /// (make_id, canonical name, [(model_id, model_name)]).
    pub fn models_for_make(&self, make: &str) -> Option<(f64, String, Vec<IdName>)> {
        let makes = self.table(1)?;
        let (make_id, name) = if let Ok(id) = make.parse::<f64>() {
            let ids = f64_col(&makes, 0);
            let row = (0..ids.len()).find(|&row| ids[row] == id)?;
            (id, text_col(&makes, 1).value_at(row).to_string())
        } else {
            let names = text_col(&makes, 1);
            // exact match first, then case-insensitive scan of the dictionary
            let row = find_text_row(&makes, 1, make).or_else(|| {
                let want = make.to_lowercase();
                (0..names.len()).find(|&row| names.value_at(row).to_lowercase() == want)
            })?;
            (f64_col(&makes, 0)[row], names.value_at(row).to_string())
        };
        let models = self.table(2)?;
        let mk = f64_col(&models, 0);
        let rows: Vec<usize> = match self.range(2, make_id, -1.0) {
            Some((start, count)) => (start..start + count).collect(),
            None => (0..mk.len()).filter(|&row| mk[row] == make_id).collect(),
        };
        let list = rows
            .into_iter()
            .map(|row| {
                (
                    f64_col(&models, 1)[row],
                    text_col(&models, 2).value_at(row).to_string(),
                )
            })
            .collect();
        Some((make_id, name, list))
    }

    /// All patterns of one decode schema: (pattern_id, keys,
    /// element_id, attribute_id, resolved, resolved_is_null,
    /// changed_on_ms), read as one indexed block. This is the raw
    /// material the decoder's pattern *selection* works on (the
    /// `decode` module).
    pub fn patterns_for_schema(
        &self,
        schema_id: f64,
    ) -> Vec<(f64, String, f64, String, String, bool, f64)> {
        let Some(t) = self.table(6) else {
            return Vec::new();
        };
        let sc = f64_col(&t, 0);
        let rows: Vec<usize> = match self.range(6, schema_id, -1.0) {
            Some((start, count)) => (start..start + count).collect(),
            None => (0..sc.len()).filter(|&row| sc[row] == schema_id).collect(),
        };
        rows.into_iter()
            .map(|row| {
                (
                    f64_col(&t, 1)[row],
                    text_col(&t, 2).value_at(row).to_string(),
                    f64_col(&t, 3)[row],
                    text_col(&t, 4).value_at(row).to_string(),
                    text_col(&t, 5).value_at(row).to_string(),
                    f64_col(&t, 6)[row] != 0.0,
                    f64_col(&t, 7)[row],
                )
            })
            .collect()
    }

    /// The lookups a decode of `vin` needs from the snapshot —
    /// WMI record, VIN descriptor -> model year (the
    /// `fVinDescriptor` rule: pad with '*', mask position 9, take
    /// 11 chars, or 14 when position 3 is '9'), valid chars for
    /// that model year, and whether the VIN is a check-digit
    /// exception. NOT a full decode — for the decoded vehicle use
    /// `decode::decode_vin` (CLI: `decode`); this is the raw-input
    /// inspection surface.
    pub fn decode_lookups(&self, vin: &str) -> Value {
        let vin = vin.trim().to_uppercase();
        let wmi = vin.get(0..3).unwrap_or("").to_string();
        let info = self.lookup_wmi(&wmi);
        // fVinDescriptor (src/vpic/vin-functions.ts)
        let mut padded = format!("{vin}*****************");
        padded.truncate(17);
        let masked = format!("{}*{}", &padded[..8], &padded[9..]);
        let descriptor: String = if masked.chars().nth(2) == Some('9') {
            masked.chars().take(14).collect()
        } else {
            masked.chars().take(11).collect()
        };
        let model_year = self.table(17).and_then(|t| {
            let row = find_text_row(&t, 0, &descriptor)?;
            Some(f64_col(&t, 1)[row])
        });
        // valid chars for (wmi, model_year): per VIN position, the
        // allowed char set + the VIN's actual char + whether it fits.
        let mut valid = Vec::new();
        if let Some(year) = model_year {
            if let Some(t) = self.table(12) {
                let block: Vec<usize> = match text_col(&t, 0)
                    .code_of(&wmi)
                    .and_then(|code| self.range(12, code as f64, year))
                {
                    Some((start, count)) => (start..start + count).collect(),
                    None => rows_where_text(&t, 0, &wmi)
                        .into_iter()
                        .filter(|&row| f64_col(&t, 1)[row] == year)
                        .collect(),
                };
                for row in block {
                    if f64_col(&t, 1)[row] != year {
                        continue;
                    }
                    let pos = f64_col(&t, 2)[row] as usize;
                    let chars = text_col(&t, 3).value_at(row).to_string();
                    let actual = if pos >= 1 {
                        vin.chars().nth(pos - 1).map(|c| c.to_string())
                    } else {
                        None
                    };
                    let ok = match &actual {
                        Some(a) => chars.contains(a.as_str()),
                        None => false,
                    };
                    valid.push(json!({
                        "pos": pos, "allowed": chars, "actual": actual, "ok": ok,
                    }));
                }
            }
        }
        valid.sort_by_key(|v| v["pos"].as_u64().unwrap_or(0));
        let check_digit_exception = self
            .table(13)
            .map(|t| find_text_row(&t, 1, &vin).is_some())
            .unwrap_or(false);
        json!({
            "vin": vin,
            "note": "snapshot lookups only — NOT a full decode; for the decoded vehicle use the `decode` command (see docs/RULITE.md)",
            "wmi": info.as_ref().map(|i| i.to_json()),
            "descriptor": descriptor,
            "model_year_from_descriptor": model_year,
            "valid_chars": valid,
            "check_digit_exception": check_digit_exception,
            "candidate_schema_ids": info.as_ref().map(|i| i.schemas.iter().map(|s| s.0).collect::<Vec<_>>()).unwrap_or_default(),
        })
    }
}

/// The embedded agent catalog (`catalog.json`, same directory as
/// this crate): dataset + table + operation entries in the
/// rulite-mcp catalog-entry shape. Agents read this to learn
/// WHY/WHAT/HOW before touching the snapshot.
pub const CATALOG_JSON: &str = include_str!("../catalog.json");

pub fn catalog() -> Value {
    serde_json::from_str(CATALOG_JSON).expect("catalog.json is valid JSON (checked by tests)")
}

/// Ranked search over catalog entries — the same ranking spirit as
/// rulite-mcp's `rulite.search` (exact name → name prefix → token
/// prefix → description-token overlap; name tiebreak), so an agent
/// driving the CLI gets the same answers the MCP search would give
/// once the nhtsa channel is registered server-side.
pub fn catalog_search(query: &str) -> Vec<Value> {
    let cat = catalog();
    let mut entries: Vec<Value> = Vec::new();
    for section in ["tables", "operations"] {
        if let Some(arr) = cat[section].as_array() {
            entries.extend(arr.iter().cloned());
        }
    }
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        return entries;
    }
    let tokenize = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect()
    };
    let qtoks = tokenize(&q);
    let mut scored: Vec<(usize, usize, Value)> = Vec::new();
    for e in entries {
        let name = e["name"].as_str().unwrap_or("").to_lowercase();
        let desc = e["description"].as_str().unwrap_or("");
        let ntoks = tokenize(&name);
        let token_prefix = !qtoks.is_empty()
            && qtoks
                .iter()
                .all(|t| ntoks.iter().any(|n| n.starts_with(t.as_str())));
        let rank = if name == q {
            0
        } else if name.starts_with(&q) {
            1
        } else if token_prefix {
            2
        } else {
            3
        };
        let dtoks = tokenize(desc);
        let overlap = qtoks.iter().filter(|t| dtoks.contains(t)).count();
        if rank == 3 && overlap == 0 {
            continue;
        }
        scored.push((rank, overlap, e));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.cmp(&a.1))
            .then(a.2["name"].as_str().cmp(&b.2["name"].as_str()))
    });
    scored.into_iter().map(|(_, _, e)| e).collect()
}

pub fn counts_map(rows: &[(String, usize)]) -> HashMap<String, usize> {
    rows.iter().cloned().collect()
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn range_log_omits_empty_blocks_and_preserves_offsets() {
        let mut log = RangeLog::default();
        log.push(6.0, 1.0, 0.0, 0, 2);
        log.push(6.0, 2.0, 0.0, 2, 0);
        log.push(6.0, 3.0, 0.0, 2, 1);
        assert_eq!(
            log.v,
            [(6.0, 1.0, 0.0, 0.0, 2.0), (6.0, 3.0, 0.0, 2.0, 1.0)]
        );
    }

    #[test]
    fn pattern_index_replaces_only_table_six_without_falling_back() {
        let mut snap = Snapshot::from_tables(BTreeMap::new());
        snap.ranges = std::sync::Arc::new(HashMap::from([
            ((6, 1, 0), (0, 2)),
            ((6, 1, 1), (2, 3)),
            ((5, 1, 0), (7, 1)),
        ]));
        assert_eq!(snap.range(6, 1.0, 1.0), Some((2, 3)));
        snap.pattern_ranges = Some(HashMap::from([((6, 1, 0), (4, 1))]));
        assert_eq!(snap.range(6, 1.0, 0.0), Some((4, 1)));
        assert_eq!(snap.range(6, 1.0, 1.0), None);
        assert_eq!(snap.range(5, 1.0, 0.0), Some((7, 1)));
    }
}
