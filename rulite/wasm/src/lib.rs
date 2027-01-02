//! nhtsa-rulite-wasm — the NHTSA vPIC rulite snapshot, in the
//! browser: lookups AND the full offline VIN decoder.
//!
//! WHY: the VIN decoder should run where the user is — offline,
//! in the page, with zero API calls. The native `nhtsa-rulite`
//! crate opens a snapshot from a filesystem directory through
//! `rulite-store`; a browser has no filesystem, so this crate
//! loads the *same* snapshot files (MANIFEST + `.ccol` + `.dict`)
//! from in-memory bytes into `TableData` values and builds an
//! in-memory `nhtsa_rulite::Snapshot` ([`Snapshot::from_tables`]).
//! Every lookup and the full decoder are the native crate's own
//! code — same semantics, same JSON shapes as the CLI, no
//! reimplementation to drift.
//!
//! WHAT (web snapshot v2, produced by `nhtsa-rulite export-web`):
//! - core: every table except `patterns` (~8.7 MB), loaded up
//!   front. All lookups (`lookup_wmi`, `models_for_make`,
//!   `decode_lookups`) run off this layer alone.
//! - patterns: 25,374 per-schema shards concatenated in
//!   `patterns.bin` (44.5 MB total) + a 1.5 MB binary index.
//!   `ModelYear`, `Model` and every other pattern-decoded field
//!   need pattern *selection*, so `decode`/`decode_values` fetch
//!   only the shards of the VIN's own WMI schemas (median shard
//!   1,173 bytes) via HTTP Range requests and merge them into a
//!   forked snapshot ([`Snapshot::with_patterns`]). Nothing else
//!   is fetched; the patterns of every other schema stay on the
//!   server.
//!
//! HOW (JS): stage the core files with `add_file(name, bytes)`
//! (MANIFEST included), `open()`, then the lookups. For a full
//! decode: `add_patterns_index(index_bytes)`, read
//! `plan_shards(vin, Date.now())` (byte ranges into patterns.bin), fetch each
//! missing range, `add_shard(schema_id, bytes)`, then
//! `decode(vin, Date.now())` or `decode_values(vin, Date.now())`
//! (the flat DecodeVinValues shape). `decode` returns a
//! `missing_patterns_shards` error listing what to fetch if a
//! needed shard was not staged.

use nhtsa_rulite::decode::{decode_vin, DecodeOptions, DecodeResult};
use nhtsa_rulite::{Snapshot, TABLES};
use rulite_columns::codec::{CodecId, CompressedColumn, Tile};
use rulite_columns::{Dictionary, TextColumn};
use rulite_store::{ColKind, Column, ColumnDef, TableData};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// Blob slots per shard in `patterns.bin`, fixed by the exporter
/// (see `nhtsa_rulite::web_export::SHARD_BLOBS`): per column its
/// `.ccol`, a text column's `.dict` immediately after.
const SHARD_BLOBS: usize = 11;

#[derive(Clone, Copy)]
struct IndexRec {
    rows: u32,
    start: u64,
    lens: [u32; SHARD_BLOBS],
}

impl IndexRec {
    fn total_len(&self) -> u64 {
        self.lens.iter().map(|l| *l as u64).sum()
    }
}

/// `.ccol` framing ("RULC1"), replicated from rulite-store over
/// the public codec API: magic + u64 rows + u32 tile size + u32
/// tile count, then per tile u8 codec + u32 payload len + payload.
fn read_ccol(bytes: &[u8]) -> Result<Vec<f64>, String> {
    if bytes.len() < 21 || &bytes[0..5] != b"RULC1" {
        return Err("bad ccol header".into());
    }
    let rows = u64::from_le_bytes(bytes[5..13].try_into().unwrap()) as usize;
    let tile_size = u32::from_le_bytes(bytes[13..17].try_into().unwrap()) as usize;
    let n_tiles = u32::from_le_bytes(bytes[17..21].try_into().unwrap()) as usize;
    if tile_size == 0 || n_tiles != rows.div_ceil(tile_size) {
        return Err("ccol tile count mismatch".into());
    }
    let mut tiles = Vec::with_capacity(n_tiles);
    let mut zstd = ruzstd::decoding::FrameDecoder::new();
    let mut off = 21usize;
    let mut remaining = rows;
    for _ in 0..n_tiles {
        if off + 5 > bytes.len() {
            return Err("ccol truncated tile header".into());
        }
        let codec = CodecId::from_u8(bytes[off]).ok_or("ccol bad codec id")?;
        let plen = u32::from_le_bytes(bytes[off + 1..off + 5].try_into().unwrap()) as usize;
        off += 5;
        if off + plen > bytes.len() {
            return Err("ccol truncated tile payload".into());
        }
        let len = remaining.min(tile_size);
        // The native writer can select Zstd for both core and pattern tiles.
        // rulite-columns omits its C decoder on wasm32. Give the shared codec
        // the original little-endian f64 bytes instead, also in host tests.
        let payload = &bytes[off..off + plen];
        let (codec, data) = if codec == CodecId::Zstd {
            let size = len.checked_mul(8).ok_or("ccol tile size overflow")?;
            let mut raw = vec![0; size];
            let written = zstd
                .decode_all(payload, &mut raw)
                .map_err(|e| e.to_string())?;
            if written != size {
                return Err("ccol Zstd tile length mismatch".into());
            }
            if let Some(expected) = zstd.get_checksum_from_data() {
                if zstd.get_calculated_checksum() != Some(expected) {
                    return Err("ccol Zstd tile checksum mismatch".into());
                }
            }
            (CodecId::Raw, raw)
        } else {
            (codec, payload.to_vec())
        };
        tiles.push(Tile { codec, data, len });
        off += plen;
        remaining -= len;
    }
    Ok(CompressedColumn { tiles, len: rows }.decode_all())
}

/// Raw `.col` framing: u64 row count + LE f64 per row.
fn read_col(bytes: &[u8]) -> Result<Vec<f64>, String> {
    if bytes.len() < 8 {
        return Err("col too short".into());
    }
    let rows = u64::from_le_bytes(bytes[0..8].try_into().unwrap()) as usize;
    if bytes.len() != 8 + rows * 8 {
        return Err("col length mismatch".into());
    }
    Ok((0..rows)
        .map(|i| f64::from_le_bytes(bytes[8 + i * 8..16 + i * 8].try_into().unwrap()))
        .collect())
}

/// `.dict` framing: u32 count, then per string u32 len + UTF-8
/// bytes. Interning in file order reproduces the stored codes
/// exactly (Dictionary assigns codes in first-appearance order,
/// and the file is written in code order).
fn read_dict(bytes: &[u8]) -> Result<Dictionary, String> {
    if bytes.len() < 4 {
        return Err("dict too short".into());
    }
    let n = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let mut d = Dictionary::new();
    let mut off = 4usize;
    for _ in 0..n {
        if off + 4 > bytes.len() {
            return Err("dict truncated".into());
        }
        let len = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        if off + len > bytes.len() {
            return Err("dict string truncated".into());
        }
        let s = std::str::from_utf8(&bytes[off..off + len]).map_err(|_| "dict not utf8")?;
        d.intern(s);
        off += len;
    }
    Ok(d)
}

fn table_data(id: u64, columns: Vec<Column>) -> TableData {
    let spec = TABLES.iter().find(|t| t.id == id);
    let (name, defs) = match spec {
        Some(s) => (
            s.name.to_string(),
            s.columns
                .iter()
                .map(|(n, k)| ColumnDef {
                    name: n.to_string(),
                    kind: *k,
                })
                .collect(),
        ),
        None => (format!("table_{id}"), Vec::new()),
    };
    TableData {
        id,
        name,
        defs,
        fks: Vec::new(),
        columns,
        aggs: Vec::new(),
    }
}

/// Parse one staged column file (`.ccol` or `.col`, plus its
/// `.dict` when text) into a store `Column`.
fn parse_column(
    files: &HashMap<String, Vec<u8>>,
    kind: &str,
    file: &str,
    dict_file: &str,
    enc: u32,
) -> Result<Column, String> {
    let bytes = files
        .get(file)
        .ok_or_else(|| format!("missing file {file}"))?;
    let values = if enc == 1 {
        read_ccol(bytes)?
    } else {
        read_col(bytes)?
    };
    if kind == "text" {
        let dbytes = files
            .get(dict_file)
            .ok_or_else(|| format!("missing dict {dict_file}"))?;
        Ok(Column::Text(TextColumn {
            dict: read_dict(dbytes)?,
            codes: values,
        }))
    } else {
        Ok(Column::F64(values))
    }
}

#[wasm_bindgen]
pub struct VinDecoder {
    files: HashMap<String, Vec<u8>>,
    snap: Option<Snapshot>,
    rows_by_table: BTreeMap<u64, usize>,
    index: HashMap<u32, IndexRec>,
    shards: HashMap<i64, Arc<TableData>>,
}

#[wasm_bindgen]
impl VinDecoder {
    #[wasm_bindgen(constructor)]
    pub fn new() -> VinDecoder {
        VinDecoder {
            files: HashMap::new(),
            snap: None,
            rows_by_table: BTreeMap::new(),
            index: HashMap::new(),
            shards: HashMap::new(),
        }
    }

    /// Stage one snapshot file (MANIFEST included) by name.
    pub fn add_file(&mut self, name: &str, bytes: &[u8]) {
        self.files.insert(name.to_string(), bytes.to_vec());
    }

    /// Parse the staged MANIFEST and build the in-memory
    /// snapshot. Returns row counts as JSON.
    pub fn open(&mut self) -> Result<String, JsValue> {
        let manifest = self
            .files
            .get("MANIFEST")
            .ok_or_else(|| JsValue::from_str("MANIFEST not staged"))?
            .clone();
        let text = String::from_utf8(manifest).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let mut columns: BTreeMap<u64, Vec<Column>> = BTreeMap::new();
        for line in text.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() < 9 || p[0] != "col" {
                continue;
            }
            // col <tid> <ci> <kind> <file> <dict|-> <rows> <checksum> <enc>
            let tid: u64 = p[1].parse().map_err(|_| JsValue::from_str("bad table id"))?;
            let enc: u32 = p[8].parse().unwrap_or(0);
            let col = parse_column(&self.files, p[3], p[4], p[5], enc)
                .map_err(|e| JsValue::from_str(&e))?;
            columns.entry(tid).or_default().push(col);
        }
        let mut tables = BTreeMap::new();
        let mut rows_by_table = BTreeMap::new();
        for (tid, cols) in columns {
            let t = table_data(tid, cols);
            rows_by_table.insert(tid, t.rows());
            tables.insert(tid, Arc::new(t));
        }
        self.rows_by_table = rows_by_table;
        self.snap = Some(Snapshot::from_tables(tables));
        Ok(self.row_counts())
    }

    pub fn row_counts(&self) -> String {
        let obj: Map<String, Value> = self
            .rows_by_table
            .iter()
            .map(|(id, n)| (id.to_string(), json!(n)))
            .collect();
        json!({ "opened": self.snap.is_some(), "rows_by_table_id": obj }).to_string()
    }

    /// WMI (first 3 VIN chars) -> manufacturer + makes + schemas.
    /// Same JSON shape as the native CLI's `lookup-wmi`.
    pub fn lookup_wmi(&self, wmi: &str) -> String {
        let Some(snap) = &self.snap else {
            return json!({ "error": "snapshot not opened" }).to_string();
        };
        match snap.lookup_wmi(wmi) {
            Some(info) => info.to_json().to_string(),
            None => {
                json!({ "error": format!("WMI {} not found in snapshot", wmi.to_uppercase()) })
                    .to_string()
            }
        }
    }

    /// Make name (or numeric id) -> models. Same JSON shape as
    /// the native CLI's `models`.
    pub fn models_for_make(&self, make: &str) -> String {
        let Some(snap) = &self.snap else {
            return json!({ "error": "snapshot not opened" }).to_string();
        };
        match snap.models_for_make(make) {
            Some((make_id, name, list)) => json!({
                "make_id": make_id,
                "make": name,
                "model_count": list.len(),
                "models": list.iter().map(|(id, n)| json!({ "model_id": id, "name": n })).collect::<Vec<_>>(),
            })
            .to_string(),
            None => json!({ "error": format!("make {make} not found in snapshot") }).to_string(),
        }
    }

    /// The lookups a decode of `vin` needs — same semantics and
    /// JSON shape as the native CLI's `decode-lookups` (WMI
    /// record, descriptor model-year exception, per-position
    /// valid chars, check-digit exception). NOT a full decode;
    /// for the decoded vehicle use `decode` / `decode_values`.
    pub fn decode_lookups(&self, vin: &str) -> String {
        let Some(snap) = &self.snap else {
            return json!({ "error": "snapshot not opened" }).to_string();
        };
        snap.decode_lookups(vin).to_string()
    }

    /// Stage the patterns index (`patterns_index.bin` from
    /// `export-web`). Returns the schema count.
    pub fn add_patterns_index(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        if bytes.len() < 9 || &bytes[0..5] != b"PIDX1" {
            return Err(JsValue::from_str("bad patterns index header"));
        }
        let count = u32::from_le_bytes(bytes[5..9].try_into().unwrap()) as usize;
        if bytes.len() != 9 + count * 60 {
            return Err(JsValue::from_str("patterns index length mismatch"));
        }
        let mut index = HashMap::with_capacity(count);
        for i in 0..count {
            let o = 9 + i * 60;
            let sid = u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
            let rows = u32::from_le_bytes(bytes[o + 4..o + 8].try_into().unwrap());
            let start = u64::from_le_bytes(bytes[o + 8..o + 16].try_into().unwrap());
            let mut lens = [0u32; SHARD_BLOBS];
            for (j, l) in lens.iter_mut().enumerate() {
                *l = u32::from_le_bytes(
                    bytes[o + 16 + j * 4..o + 20 + j * 4].try_into().unwrap(),
                );
            }
            index.insert(sid, IndexRec { rows, start, lens });
        }
        self.index = index;
        Ok(json!({ "schemas": count }).to_string())
    }

    /// The fetch plan for a full decode of `vin`: exactly the
    /// pattern shards the decoder will consult (the native
    /// `planned_schema_ids` — WMI schemas whose year range covers
    /// a candidate model year), each with its byte range inside
    /// `patterns.bin`. Schemas of the WMI that no candidate year
    /// touches are NOT in the plan and are never fetched.
    pub fn plan_shards(&self, vin: &str, now_ms: f64) -> String {
        let Some(snap) = &self.snap else {
            return json!({ "error": "snapshot not opened" }).to_string();
        };
        let wmi = vin.trim().to_uppercase().get(0..3).unwrap_or("").to_string();
        let wmi_schema_count = snap
            .lookup_wmi(&wmi)
            .map(|info| info.schemas.len())
            .unwrap_or(0);
        let planned = nhtsa_rulite::decode::planned_schema_ids(
            snap,
            vin,
            &DecodeOptions {
                model_year: None,
                now_ms,
            },
        );
        let mut needed = Vec::new();
        for id in planned {
            if let Some(rec) = self.index.get(&(id as u32)) {
                needed.push(json!({
                    "schema_id": id,
                    "rows": rec.rows,
                    "start": rec.start,
                    "len": rec.total_len(),
                    "staged": self.shards.contains_key(&id),
                }));
            }
        }
        json!({ "vin": vin, "wmi": wmi, "wmi_schema_count": wmi_schema_count, "needed": needed })
            .to_string()
    }

    /// Parse one fetched shard (the exact byte range `plan_shards`
    /// reported for this schema) and stage it for decoding.
    pub fn add_shard(&mut self, schema_id: u32, bytes: &[u8]) -> Result<String, JsValue> {
        let rec = self
            .index
            .get(&schema_id)
            .copied()
            .ok_or_else(|| JsValue::from_str("schema not in patterns index"))?;
        if bytes.len() as u64 != rec.total_len() {
            return Err(JsValue::from_str("shard length mismatch"));
        }
        let spec = TABLES.iter().find(|t| t.id == 6).expect("patterns spec");
        let mut columns: Vec<Column> = Vec::with_capacity(8);
        let mut off = 0usize;
        let mut slot = 0usize;
        for (ci, (_, kind)) in spec.columns.iter().enumerate() {
            let clen = rec.lens[slot] as usize;
            slot += 1;
            let values = read_ccol(&bytes[off..off + clen])
                .map_err(|e| JsValue::from_str(&e))?;
            off += clen;
            let col = if *kind == ColKind::Text {
                let dlen = rec.lens[slot] as usize;
                slot += 1;
                let dict = read_dict(&bytes[off..off + dlen])
                    .map_err(|e| JsValue::from_str(&e))?;
                off += dlen;
                Column::Text(TextColumn {
                    dict,
                    codes: values,
                })
            } else {
                Column::F64(values)
            };
            let _ = ci;
            columns.push(col);
        }
        let rows = columns.first().map(|c| c.len()).unwrap_or(0);
        self.shards
            .insert(schema_id as i64, Arc::new(table_data(6, columns)));
        Ok(json!({ "schema_id": schema_id, "rows": rows }).to_string())
    }

    /// Schema ids whose pattern shards are staged.
    pub fn staged_shards(&self) -> String {
        let mut ids: Vec<i64> = self.shards.keys().copied().collect();
        ids.sort_unstable();
        json!({ "staged": ids }).to_string()
    }

    /// Shared decode path: merge the staged shards of the VIN's
    /// WMI schemas into one patterns table and run the native
    /// decoder against a forked snapshot.
    fn run_decode(&self, vin: &str, now_ms: f64) -> Result<DecodeResult, Value> {
        let snap = self
            .snap
            .as_ref()
            .ok_or_else(|| json!({ "error": "snapshot not opened" }))?;
        // Exactly the schemas the decoder will consult for this
        // VIN (candidate-year filter, mirrored from decode_vin by
        // construction — same function).
        let planned = nhtsa_rulite::decode::planned_schema_ids(
            snap,
            vin,
            &DecodeOptions {
                model_year: None,
                now_ms,
            },
        );
        let needed: Vec<i64> = planned
            .iter()
            .copied()
            .filter(|id| self.index.contains_key(&(*id as u32)))
            .collect();
        let missing: Vec<i64> = needed
            .iter()
            .copied()
            .filter(|id| !self.shards.contains_key(id))
            .collect();
        if !missing.is_empty() {
            return Err(json!({
                "error": "missing_patterns_shards",
                "missing": missing,
            }));
        }
        // Merge the staged shards (schema order) into one patterns
        // table; text columns are re-dictionaried over the union.
        let spec = TABLES.iter().find(|t| t.id == 6).expect("patterns spec");
        let mut merged_cols: Vec<Column> = Vec::with_capacity(8);
        let mut pattern_ranges: HashMap<(i64, i64, i64), (usize, usize)> = HashMap::new();
        let mut offset = 0usize;
        for (ci, (_, kind)) in spec.columns.iter().enumerate() {
            if *kind == ColKind::Text {
                let mut dict = Dictionary::new();
                let mut codes: Vec<f64> = Vec::new();
                for id in &needed {
                    let shard = &self.shards[id];
                    if let Column::Text(tc) = &shard.columns[ci] {
                        let mut remap = Vec::with_capacity(tc.dict.len());
                        for s in tc.dict.values() {
                            remap.push(dict.intern(s) as f64);
                        }
                        codes.extend(tc.codes.iter().map(|c| remap[*c as usize]));
                    }
                }
                merged_cols.push(Column::Text(TextColumn { dict, codes }));
            } else {
                let mut values: Vec<f64> = Vec::new();
                for id in &needed {
                    let shard = &self.shards[id];
                    if let Column::F64(v) = &shard.columns[ci] {
                        values.extend_from_slice(v);
                    }
                }
                merged_cols.push(Column::F64(values));
            }
        }
        for id in &needed {
            let rows = self.shards[id].rows();
            pattern_ranges.insert((6, *id, -1), (offset, rows));
            offset += rows;
        }
        let fork = snap.with_patterns(Arc::new(table_data(6, merged_cols)), pattern_ranges);
        decode_vin(
            &fork,
            vin,
            &DecodeOptions {
                model_year: None,
                now_ms,
            },
        )
        .map_err(|e| json!({ "error": e }))
    }

    /// Full offline VIN decode (the spVinDecode port), native
    /// `DecodeResult` JSON shape — same as the CLI's `decode`.
    pub fn decode(&self, vin: &str, now_ms: f64) -> String {
        match self.run_decode(vin, now_ms) {
            Ok(result) => serde_json::to_string(&result)
                .unwrap_or_else(|e| json!({ "error": e.to_string() }).to_string()),
            Err(v) => v.to_string(),
        }
    }

    /// Full decode flattened to the vPIC DecodeVinValues shape
    /// (one key per element code, plus VIN / MakeID / ModelID /
    /// ManufacturerId) — a 1:1 port of `src/vpic/format.ts`
    /// (`toDecodeVinValues`), for side-by-side comparison with
    /// the live vPIC API.
    pub fn decode_values(&self, vin: &str, now_ms: f64) -> String {
        let result = match self.run_decode(vin, now_ms) {
            Ok(r) => r,
            Err(v) => return v.to_string(),
        };
        // Group elements by elementId, first-appearance order
        // (mirrors the TS Map-based grouping).
        let mut order: Vec<i64> = Vec::new();
        let mut groups: HashMap<i64, Vec<&nhtsa_rulite::decode::DecodedElement>> =
            HashMap::new();
        for el in &result.elements {
            if !groups.contains_key(&el.element_id) {
                order.push(el.element_id);
            }
            groups.entry(el.element_id).or_default().push(el);
        }
        let mut out: BTreeMap<String, String> = BTreeMap::new();
        // Keys the live DecodeVinValues always returns although
        // their elements are private or not decodable (format.ts).
        for k in [
            "AdaptiveHeadlights",
            "CashForClunkers",
            "DriverAssist",
            "NCSABodyType",
            "NCSAMake",
            "NCSAMapExcApprovedBy",
            "NCSAMapExcApprovedOn",
            "NCSAMappingException",
            "NCSAModel",
            "NCSANote",
        ] {
            out.insert(k.to_string(), String::new());
        }
        let mut make_id = String::new();
        let mut model_id = String::new();
        for id in &order {
            let rows = &groups[id];
            let first = rows[0];
            let Some(code) = &first.code else { continue };
            let joined = rows
                .iter()
                .map(|r| r.value.clone().unwrap_or_default())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            out.insert(code.clone(), joined);
            if *id == 26 {
                make_id = first.attribute_id.clone().unwrap_or_default();
            }
            if *id == 28 {
                model_id = first.attribute_id.clone().unwrap_or_default();
            }
        }
        out.insert("MakeID".into(), make_id);
        out.insert("ModelID".into(), model_id);
        out.insert(
            "ManufacturerId".into(),
            result.manufacturer_id.clone().unwrap_or_default(),
        );
        out.insert("VIN".into(), vin.to_string());
        let obj: Map<String, Value> = out
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        Value::Object(obj).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn stage_dir(d: &mut VinDecoder, dir: &Path, names: &[String]) {
        for n in names {
            d.add_file(n, &std::fs::read(dir.join(n)).unwrap());
        }
    }

    /// Full-decode parity, WASM path vs native path, over a real
    /// web snapshot v2 + the full snapshot it was exported from:
    ///   NHTSA_RULITE_WEB_V2=<dir> NHTSA_RULITE_FULL_SNAPSHOT=<dir> \
    ///     cargo test --release -p nhtsa-rulite-wasm
    /// Fixed clock 2026-12-11T00:00:00Z, the golden-fixture clock.
    #[test]
    fn web_full_decode_matches_native() {
        let web = PathBuf::from(
            std::env::var("NHTSA_RULITE_WEB_V2").expect("set NHTSA_RULITE_WEB_V2"),
        );
        let full = PathBuf::from(
            std::env::var("NHTSA_RULITE_FULL_SNAPSHOT")
                .expect("set NHTSA_RULITE_FULL_SNAPSHOT"),
        );
        let files: Value =
            serde_json::from_str(&std::fs::read_to_string(web.join("files.json")).unwrap())
                .unwrap();
        let core_names: Vec<String> = files["coreFiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let mut d = VinDecoder::new();
        if let (Some(bin_name), Some(idx_name)) =
            (files["coreBin"].as_str(), files["coreIndex"].as_str())
        {
            // Web snapshot v3: stage the core by slicing core.bin
            // per core_index.bin ([nameLen u8][name][offset u64 LE]
            // [len u32 LE] records), exactly as the demo loader does.
            let idx = std::fs::read(web.join(idx_name)).unwrap();
            let bin = std::fs::read(web.join(bin_name)).unwrap();
            let mut p = 0usize;
            let mut staged = 0usize;
            while p < idx.len() {
                let nl = idx[p] as usize;
                p += 1;
                let name = String::from_utf8(idx[p..p + nl].to_vec()).unwrap();
                p += nl;
                let off = u64::from_le_bytes(idx[p..p + 8].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(idx[p + 8..p + 12].try_into().unwrap()) as usize;
                p += 12;
                assert!(core_names.contains(&name), "index names a non-core file");
                d.add_file(&name, &bin[off..off + len]);
                staged += 1;
            }
            assert_eq!(staged, core_names.len(), "index must cover every core file");
        } else {
            stage_dir(&mut d, &web.join("core"), &core_names);
        }
        d.open().expect("open web core");
        d.add_patterns_index(&std::fs::read(web.join("patterns_index.bin")).unwrap())
            .expect("index");
        let bin = std::fs::read(web.join("patterns.bin")).unwrap();
        let native = Snapshot::open(&full).expect("open native");
        let now_ms = 1_765_411_200_000.0; // 2026-12-11T00:00:00Z
        for vin in [
            "1HGCM82633A004352",
            "5YJ3E1EA7KF000001",
            "YV4BR00KXL1234567",
            "ZACCJABT0FPB71014",
            "KMTGB4SDDRU228042",
        ] {
            let plan: Value = serde_json::from_str(&d.plan_shards(vin, now_ms)).unwrap();
            if vin == "1HGCM82633A004352" {
                // The candidate-year plan must be far smaller than
                // the WMI's full schema list (staging everything
                // was the pre-plan behavior: 197 shards).
                let planned = plan["needed"].as_array().unwrap().len();
                let total = plan["wmi_schema_count"].as_u64().unwrap() as usize;
                assert!(
                    planned < total / 4,
                    "plan should be selective: {planned} of {total} schemas"
                );
            }
            for need in plan["needed"].as_array().unwrap() {
                if !need["staged"].as_bool().unwrap() {
                    let start = need["start"].as_u64().unwrap() as usize;
                    let len = need["len"].as_u64().unwrap() as usize;
                    d.add_shard(
                        need["schema_id"].as_u64().unwrap() as u32,
                        &bin[start..start + len],
                    )
                    .expect("add_shard");
                }
            }
            let wasm_json = d.decode(vin, now_ms);
            let native_result = decode_vin(
                &native,
                vin,
                &DecodeOptions {
                    model_year: None,
                    now_ms,
                },
            )
            .expect("native decode");
            let native_json = serde_json::to_string(&native_result).unwrap();
            assert_eq!(wasm_json, native_json, "decode mismatch for {vin}");
            let values: Value = serde_json::from_str(&d.decode_values(vin, now_ms)).unwrap();
            assert_eq!(values["VIN"], vin);
            assert!(
                !values["ModelYear"].as_str().unwrap_or("").is_empty(),
                "ModelYear empty for {vin}: {values}"
            );
        }
        // Honda Accord: model must be selected, not just candidates.
        // (Make resolves to the vPIC spelling "HONDA", as live vPIC
        // returns it too.)
        let values: Value =
            serde_json::from_str(&d.decode_values("1HGCM82633A004352", now_ms)).unwrap();
        assert_eq!(values["Make"], "HONDA");
        assert_eq!(values["Model"], "Accord");
        assert_eq!(values["ModelYear"], "2003");
    }
}
