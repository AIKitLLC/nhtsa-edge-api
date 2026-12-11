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
//! WHAT: 17 flat tables (see [`TABLES`]) ingested from the JSON
//! assets this repo already builds (`scripts/vpic/build-assets.ts`).
//! TEXT rides rulite's dictionary + f64 codes; timestamps are
//! stored as epoch-millis f64 (a timestamp dictionary is ~useless:
//! 724k near-unique values); SQL NULL is a sentinel (`""` / `-1`)
//! plus an explicit `resolved_is_null` flag column where it matters.
//!
//! HOW: [`build_snapshot`] writes the snapshot (compressed store —
//! the raw store measured 170 MB, larger than the JSON, and is
//! never used here); [`Snapshot`] opens it and answers the lookups
//! a VIN decode is built from. This crate does NOT port
//! `spVinDecode`: pattern *selection* (tie-breaks, conversions,
//! error codes) still lives in `src/vpic/decode-core.ts`. The
//! snapshot answers lookups; it does not decode — yet.
//!
//! Honest limits (measured, spike + this crate, 2026-12-11):
//! - `Store::open` loads every column into RAM (3.2 s, ~222 MB RSS
//!   for the full snapshot) — rul-sqlite issue #111 (streaming /
//!   mmap-backed columns) is the blocker for in-Worker use.
//! - There is no point index: lookups are linear scans over
//!   dictionary codes (WMI lookup 3.9–12.5 µs; a full patterns scan
//!   is 390 µs over 1,349,305 rows).
//! - The store does not GC superseded epoch files; a snapshot dir
//!   can hold orphan files. [`live_size`] reports the bytes the
//!   MANIFEST actually references — that is the honest size.

use rulite_columns::TextColumn;
use rulite_store::{ColKind, Column, ColumnBatch, ColumnDef, Store, TableData};
use serde_json::{json, Value};
use std::collections::HashMap;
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
        ("changed_on_ms", F)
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
        ("changed_on_ms", F)
    ),
    tspec!(
        9,
        "spec_keys",
        ("schema_id", F),
        ("group_id", F),
        ("element_id", F),
        ("attribute_id", T)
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
        ("data_type", T)
    ),
    tspec!(
        15,
        "defaults",
        ("element_id", F),
        ("vehicle_type_id", F),
        ("default_value", T),
        ("resolved", T),
        ("changed_on_ms", F)
    ),
    tspec!(
        16,
        "engine_patterns",
        ("model_key", T),
        ("element_id", F),
        ("attribute_id", T),
        ("resolved", T),
        ("changed_on_ms", F)
    ),
    tspec!(17, "vin_descriptors", ("descriptor", T), ("year", F)),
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
        for f in list_json(&assets.join("catalog/models"))? {
            let b = read_json(&f)?;
            for (mid, lst) in b.as_object().ok_or("catalog/models: not an object")? {
                for m in lst.as_array().ok_or("catalog/models: not a list")? {
                    c[0].push_f(mid.parse().unwrap_or(-1.0));
                    c[1].push_f(as_f(&m["id"]));
                    c[2].push_s(as_s(&m["name"]));
                }
            }
        }
        flush(&store, sp(2), c)?;
    }

    // ---- core.json: elements, defaults, engineModels, vinDescriptors ----
    {
        let core = read_json(&assets.join("core.json"))?;
        let mut c = new_cols(sp(14));
        for e in core["elements"].as_array().ok_or("core.elements")? {
            c[0].push_f(as_f(&e["id"]));
            c[1].push_s(as_s(&e["name"]));
            c[2].push_s(as_s(&e["code"]));
            c[3].push_s(as_s(&e["groupName"]));
            c[4].push_s(as_s(&e["dataType"]));
        }
        flush(&store, sp(14), c)?;
        let mut c = new_cols(sp(15));
        for e in core["defaults"].as_array().ok_or("core.defaults")? {
            c[0].push_f(as_f(&e["elementId"]));
            c[1].push_f(as_f(&e["vehicleTypeId"]));
            c[2].push_s(as_s(&e["defaultValue"]));
            c[3].push_s(as_s(&e["resolved"]));
            c[4].push_f(ts_of(&e["changedOn"]));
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
    }

    // ---- wmi buckets (+ flattened children) ----
    {
        let mut c3 = new_cols(sp(3));
        let mut c4 = new_cols(sp(4));
        let mut c5 = new_cols(sp(5));
        let mut c12 = new_cols(sp(12));
        let mut c13 = new_cols(sp(13));
        for f in list_json(&assets.join("wmi"))? {
            let b = read_json(&f)?;
            for (wmi, r) in b.as_object().ok_or("wmi bucket: not an object")? {
                c3[0].push_s(wmi.clone());
                c3[1].push_f(as_f(&r["id"]));
                c3[2].push_f(as_f(&r["manufacturerId"]));
                c3[3].push_s(as_s(&r["manufacturerName"]));
                c3[4].push_f(as_f(&r["vehicleTypeId"]));
                c3[5].push_s(as_s(&r["vehicleTypeName"]));
                c3[6].push_f(ts_of(&r["changedOn"]));
                for mk in r["makes"].as_array().ok_or("wmi.makes")? {
                    c4[0].push_s(wmi.clone());
                    c4[1].push_f(as_f(&mk[0]));
                    c4[2].push_s(as_s(&mk[1]));
                }
                for sc in r["schemas"].as_array().ok_or("wmi.schemas")? {
                    c5[0].push_s(wmi.clone());
                    c5[1].push_f(as_f(&sc[0]));
                    c5[2].push_f(as_f(&sc[1]));
                    c5[3].push_f(as_f(&sc[2]));
                }
                for (year, posmap) in r["validCharsByYear"]
                    .as_object()
                    .ok_or("wmi.validCharsByYear")?
                {
                    for (pos, chars) in posmap.as_object().ok_or("validCharsByYear[]")? {
                        c12[0].push_s(wmi.clone());
                        c12[1].push_f(year.parse().unwrap_or(-1.0));
                        c12[2].push_f(pos.parse().unwrap_or(-1.0));
                        c12[3].push_s(as_s(chars));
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

    // ---- schema buckets: patterns (batched) + model_makes ----
    {
        let mut c = new_cols(sp(6));
        let mut rows = 0usize;
        let mut c7 = new_cols(sp(7));
        for f in list_json(&assets.join("schema"))? {
            let bucket_id: f64 = f
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse().ok())
                .unwrap_or(-1.0);
            let b = read_json(&f)?;
            for (sid, rec) in b["schemas"].as_object().ok_or("schema bucket: schemas")? {
                let sidf: f64 = sid.parse().unwrap_or(-1.0);
                for p in rec["patterns"].as_array().ok_or("schema.patterns")? {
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
                for mk in makes.as_array().ok_or("modelMakes[]")? {
                    c7[0].push_f(bucket_id);
                    c7[1].push_f(mid.parse().unwrap_or(-1.0));
                    c7[2].push_f(as_f(&mk[0]));
                    c7[3].push_s(as_s(&mk[1]));
                }
            }
        }
        flush(&store, sp(6), c)?;
        flush(&store, sp(7), c7)?;
    }

    // ---- spec buckets ----
    {
        let mut c8 = new_cols(sp(8));
        let mut c9 = new_cols(sp(9));
        let mut c10 = new_cols(sp(10));
        let mut c11 = new_cols(sp(11));
        for f in list_json(&assets.join("spec"))? {
            let b = read_json(&f)?;
            for (make_id, lst) in b["byMake"].as_object().ok_or("spec bucket: byMake")? {
                let makef: f64 = make_id.parse().unwrap_or(-1.0);
                for s in lst.as_array().ok_or("spec byMake[]")? {
                    let sidf = as_f(&s["id"]);
                    for m in s["modelIds"].as_array().ok_or("spec.modelIds")? {
                        c10[0].push_f(sidf);
                        c10[1].push_f(as_f(m));
                    }
                    for y in s["years"].as_array().ok_or("spec.years")? {
                        c11[0].push_f(sidf);
                        c11[1].push_f(as_f(y));
                    }
                    for g in s["groups"].as_array().ok_or("spec.groups")? {
                        let gid = as_f(&g["id"]);
                        for k in g["keys"].as_array().ok_or("spec group.keys")? {
                            c9[0].push_f(sidf);
                            c9[1].push_f(gid);
                            c9[2].push_f(as_f(&k[0]));
                            c9[3].push_s(as_s(&k[1]));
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
                        }
                    }
                }
            }
        }
        flush(&store, sp(8), c8)?;
        flush(&store, sp(9), c9)?;
        flush(&store, sp(10), c10)?;
        flush(&store, sp(11), c11)?;
    }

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

fn text_col(t: &TableData, ci: usize) -> &TextColumn {
    match &t.columns[ci] {
        Column::Text(tc) => tc,
        _ => panic!("column {ci} is not text"),
    }
}

fn f64_col(t: &TableData, ci: usize) -> &[f64] {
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
    store: Store,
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
        Ok(Snapshot { store })
    }

    pub fn row_counts(&self) -> Vec<(String, usize)> {
        let r = self.store.reader();
        TABLES
            .iter()
            .map(|t| (t.name.to_string(), r.rows(t.id).unwrap_or(0)))
            .collect()
    }

    /// WMI (first 3 VIN chars) -> manufacturer record + its makes
    /// and decode schemas. The decode entry point: everything
    /// `spVinDecode` does starts from this record.
    pub fn lookup_wmi(&self, wmi: &str) -> Option<WmiInfo> {
        let wmi = wmi.to_uppercase();
        let r = self.store.reader();
        let t = r.table(3)?;
        let row = find_text_row(&t, 0, &wmi)?;
        let makes_t = r.table(4)?;
        let makes = rows_where_text(&makes_t, 0, &wmi)
            .into_iter()
            .map(|row| {
                (
                    f64_col(&makes_t, 1)[row],
                    text_col(&makes_t, 2).value_at(row).to_string(),
                )
            })
            .collect();
        let schemas_t = r.table(5)?;
        let schemas = rows_where_text(&schemas_t, 0, &wmi)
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

    /// Make (by exact name, case-insensitive, or numeric id) ->
    /// (make_id, canonical name, [(model_id, model_name)]).
    pub fn models_for_make(&self, make: &str) -> Option<(f64, String, Vec<IdName>)> {
        let r = self.store.reader();
        let makes = r.table(1)?;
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
        let models = r.table(2)?;
        let mk = f64_col(&models, 0);
        let list = (0..mk.len())
            .filter(|&row| mk[row] == make_id)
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
    /// changed_on_ms). This is the raw material pattern *selection*
    /// works on — selection itself is decode logic and stays in
    /// `src/vpic/decode-core.ts` for now.
    pub fn patterns_for_schema(
        &self,
        schema_id: f64,
    ) -> Vec<(f64, String, f64, String, String, bool, f64)> {
        let r = self.store.reader();
        let Some(t) = r.table(6) else {
            return Vec::new();
        };
        let sc = f64_col(&t, 0);
        (0..sc.len())
            .filter(|&row| sc[row] == schema_id)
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
    /// exception. NOT a full decode: pattern selection/conversion
    /// is not ported (see crate docs).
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
        let r = self.store.reader();
        let model_year = r.table(17).and_then(|t| {
            let row = find_text_row(&t, 0, &descriptor)?;
            Some(f64_col(&t, 1)[row])
        });
        // valid chars for (wmi, model_year): per VIN position, the
        // allowed char set + the VIN's actual char + whether it fits.
        let mut valid = Vec::new();
        if let Some(year) = model_year {
            if let Some(t) = r.table(12) {
                for row in rows_where_text(&t, 0, &wmi) {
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
        let check_digit_exception = r
            .table(13)
            .map(|t| find_text_row(&t, 1, &vin).is_some())
            .unwrap_or(false);
        json!({
            "vin": vin,
            "note": "snapshot lookups only — NOT a full decode (pattern selection is not ported; see docs/RULITE.md)",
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
