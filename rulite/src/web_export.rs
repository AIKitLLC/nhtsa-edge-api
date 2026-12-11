//! Web export: full snapshot -> web snapshot v2 (core + lazily
//! fetched pattern shards).
//!
//! WHY: the browser demo used to ship a lookups-only subset
//! (8 of 23 tables) because the `patterns` table alone is
//! 24,111,621 of the full snapshot's 32,812,760 live bytes — too
//! much to load up front, and the reason `ModelYear` and `Model`
//! could not be produced (or compared) on the web at all: both
//! come out of pattern *selection*, which needs `patterns`.
//!
//! WHAT: `export_web_snapshot` splits a full snapshot into
//!   - `core/` — every table except `patterns`, byte-identical
//!     copies of the snapshot's own live files plus a subset
//!     MANIFEST (~8.7 MB). This is the always-loaded layer and it
//!     includes the `ranges` index (table 30).
//!   - `patterns.bin` + `patterns_index.bin` — one self-contained
//!     shard per decode schema: that schema's pattern rows (a
//!     contiguous block by construction of the build), every
//!     column re-encoded as a standalone `.ccol` blob, text
//!     columns re-dictionaried over just the shard's values
//!     (shard-local `.dict` blobs). All blobs are concatenated
//!     into `patterns.bin` in schema order; `patterns_index.bin`
//!     is a compact binary index (60-byte records, see
//!     `patterns_index_bytes`) mapping schema_id -> (offset,
//!     per-blob lengths). The deployed site stays at ~10^2 files
//!     instead of ~280,000 shard files, and because GitHub Pages
//!     honors HTTP Range requests (verified live: 206 +
//!     Accept-Ranges), the browser fetches exactly the byte
//!     ranges of the schemas a VIN needs — median shard 1,173
//!     bytes — not the 44.5 MB whole. If Range is unavailable,
//!     the fallback is fetching `patterns.bin` once and slicing
//!     locally (the persist layer caches it either way).
//!   - `core.bin` + `core_index.bin` (web snapshot v3) — the core
//!     files concatenated into ONE file, with a compact binary
//!     index (`[nameLen u8][name][offset u64 LE][len u32 LE]` per
//!     file, in `coreFiles` order). The v2 layout made the browser
//!     fetch 132 separate core files at boot (135 fetches, 135
//!     files in `snapshot/` overall); v3 fetches the index and the
//!     bin (2 fetches, 6 files overall) and slices each file out
//!     of the in-memory buffer before `add_file` — the WASM API
//!     is unchanged and `core/MANIFEST` still ships standalone for
//!     the no-store version peek. Set
//!     `NHTSA_RULITE_EXPORT_WEB_KEEP_BUCKETS=1` to also emit the
//!     v2 bucket files under `core/` (A/B fallback during the
//!     transition; the demo loader selects packed purely from
//!     `files.json`, so buckets alone still load).
//!   - `files.json` — the loader manifest (version 3; `coreBin` /
//!     `coreIndex` name the packed core, all v2 fields retained).
//!
//! Honest cost: sharding inflates the patterns payload from
//! 24,111,621 bytes (monolithic, global dictionaries) to
//! 44,534,995 bytes (per-shard dictionaries + per-column
//! framing). The design optimizes *fetched* bytes per decode
//! (kilobytes), not total stored bytes.
//!
//! Measured on the 2026_11 snapshot: 25,374 schema shards;
//! pattern rows per schema: median 25, p95 180, max 5,979. A
//! decode only needs the schemas of the VIN's own WMI whose year
//! range covers a candidate year, so the browser fetches a
//! handful of small shards per VIN instead of 24.1 MB up front.
//!
//! HOW: CLI `nhtsa-rulite export-web <snapshot_dir> <out_dir>`.
//! The shard files use the exact store framings (`.ccol` "RULC1",
//! `.dict` count+len+bytes), so the browser loader parses them
//! with the same byte-level reader as the core files.

use crate::{text_col, Snapshot};
use rulite_columns::codec::{CompressedColumn, TILE};
use rulite_columns::Dictionary;
use rulite_store::Column;
use serde_json::json;
use std::path::Path;

pub struct WebExportReport {
    pub dump_version: String,
    pub core_files: usize,
    pub core_bytes: u64,
    /// Packed core (v3): `core.bin` total bytes (== `core_bytes`)
    /// and `core_index.bin` bytes.
    pub core_bin_bytes: u64,
    pub core_index_bytes: u64,
    pub shard_count: usize,
    pub shard_bytes_total: u64,
    /// (schema_id, rows, bytes) per shard, sorted by schema_id.
    pub shards: Vec<(i64, usize, u64)>,
    pub index_bytes: u64,
}

/// Blob order inside one schema's shard in `patterns.bin`:
/// column files in column order, each text column's `.dict`
/// immediately after its `.ccol`. Only text columns (2, 4, 5 of
/// `patterns`) carry a dict; the index stores length 0 for the
/// dict slots of f64 columns.
pub const SHARD_BLOBS: usize = 11; // 8 ccol + 3 dict

/// `patterns_index.bin` record (60 bytes, little-endian):
/// u32 schema_id, u32 rows, u64 start (offset into patterns.bin),
/// u32 lens[SHARD_BLOBS] in the blob order above.
pub const INDEX_RECORD_BYTES: usize = 60;

/// `.ccol` framing, byte-identical to rulite-store's writer
/// ("RULC1" + u64 rows + u32 tile size + u32 tile count, then per
/// tile u8 codec + u32 payload len + payload).
fn ccol_bytes(col: &[f64]) -> Vec<u8> {
    let cc = CompressedColumn::compress(col);
    let mut buf = Vec::with_capacity(cc.framed_bytes());
    buf.extend_from_slice(b"RULC1");
    buf.extend_from_slice(&(col.len() as u64).to_le_bytes());
    buf.extend_from_slice(&(TILE as u32).to_le_bytes());
    buf.extend_from_slice(&(cc.tiles.len() as u32).to_le_bytes());
    for t in &cc.tiles {
        buf.push(t.codec as u8);
        buf.extend_from_slice(&(t.data.len() as u32).to_le_bytes());
        buf.extend_from_slice(&t.data);
    }
    buf
}

/// `.dict` framing, byte-identical to rulite-store's writer
/// (u32 count, then per string u32 len + UTF-8 bytes).
fn dict_bytes(d: &Dictionary) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&(d.len() as u32).to_le_bytes());
    for s in d.values() {
        buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }
    buf
}

pub fn export_web_snapshot(snapshot_dir: &Path, out: &Path) -> Result<WebExportReport, String> {
    let manifest_text = std::fs::read_to_string(snapshot_dir.join("MANIFEST"))
        .map_err(|e| format!("read MANIFEST: {e}"))?;
    let snap = Snapshot::open(snapshot_dir)?;
    let dump_version = snap
        .table(22)
        .and_then(|t| {
            (0..t.rows()).find_map(|r| {
                if text_col(&t, 0).value_at(r) == "dump_version" {
                    Some(text_col(&t, 1).value_at(r).to_string())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| "unknown".to_string());

    let core_dir = out.join("core");
    std::fs::create_dir_all(&core_dir).map_err(|e| format!("mkdir core: {e}"))?;

    // ---- core: every table except patterns (6), files held
    // byte-identically in memory (written out packed below),
    // MANIFEST filtered to the same subset.
    let mut core_manifest = String::new();
    let mut core_files: Vec<String> = Vec::new();
    let mut core_data: Vec<Vec<u8>> = Vec::new(); // parallel to core_files
    let mut core_bytes: u64 = 0;
    for line in manifest_text.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        // Every structured line (table/col/def/fk/agg/...) carries
        // its table id as the second token; patterns (6) is
        // sharded, not copied, so all of its lines are dropped.
        if p.len() >= 2
            && matches!(p[0], "table" | "col" | "def" | "fk" | "agg" | "aggstate")
            && p[1] == "6"
        {
            continue;
        }
        if p.len() >= 2 && p[0] == "table" {
            core_manifest.push_str(line);
            core_manifest.push('\n');
            continue;
        }
        if p.len() >= 9 && p[0] == "col" {
            core_manifest.push_str(line);
            core_manifest.push('\n');
            for f in [p[4], p[5]] {
                if f != "-" && !core_files.contains(&f.to_string()) {
                    let bytes = std::fs::read(snapshot_dir.join(f))
                        .map_err(|e| format!("read {f}: {e}"))?;
                    core_bytes += bytes.len() as u64;
                    core_data.push(bytes);
                    core_files.push(f.to_string());
                }
            }
            continue;
        }
        // header lines (RULITE-MANIFEST, epoch, ...) carry over
        core_manifest.push_str(line);
        core_manifest.push('\n');
    }
    std::fs::write(core_dir.join("MANIFEST"), &core_manifest)
        .map_err(|e| format!("write core/MANIFEST: {e}"))?;
    core_files.push("MANIFEST".to_string());
    core_data.push(core_manifest.clone().into_bytes());
    core_bytes += core_manifest.len() as u64;

    // ---- packed core (v3): concatenate the core files in
    // coreFiles order into core.bin, with core_index.bin records
    // [nameLen u8][name][offset u64 LE][len u32 LE]. The bucket
    // files themselves are only written under
    // NHTSA_RULITE_EXPORT_WEB_KEEP_BUCKETS=1 (v2 A/B fallback).
    if std::env::var_os("NHTSA_RULITE_EXPORT_WEB_KEEP_BUCKETS").is_some() {
        for (name, bytes) in core_files.iter().zip(&core_data) {
            if name != "MANIFEST" {
                std::fs::write(core_dir.join(name), bytes)
                    .map_err(|e| format!("write core/{name}: {e}"))?;
            }
        }
    }
    let mut core_bin: Vec<u8> = Vec::with_capacity(core_bytes as usize);
    let mut core_index: Vec<u8> = Vec::new();
    for (name, bytes) in core_files.iter().zip(&core_data) {
        let offset = core_bin.len() as u64;
        core_index.push(name.len() as u8);
        core_index.extend_from_slice(name.as_bytes());
        core_index.extend_from_slice(&offset.to_le_bytes());
        core_index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        core_bin.extend_from_slice(bytes);
    }
    let core_bin_bytes = core_bin.len() as u64;
    let core_index_bytes = core_index.len() as u64;
    std::fs::write(out.join("core.bin"), &core_bin).map_err(|e| format!("write core.bin: {e}"))?;
    std::fs::write(out.join("core_index.bin"), &core_index)
        .map_err(|e| format!("write core_index.bin: {e}"))?;

    // ---- patterns: one self-contained shard per schema.
    let patterns = snap.table(6).ok_or("snapshot has no patterns table")?;
    let mut schemas: Vec<(i64, usize, usize)> = snap
        .pattern_schema_counts()
        .into_iter()
        .filter_map(|(sid, _)| {
            snap.range(6, sid, -1.0)
                .map(|(start, count)| (sid as i64, start, count))
        })
        .collect();
    schemas.sort_by_key(|(sid, _, _)| *sid);
    let mut shards: Vec<(i64, usize, u64)> = Vec::new();
    let mut shard_bytes_total: u64 = 0;
    let mut bin: Vec<u8> = Vec::new();
    let mut records: Vec<(u32, u32, u64, [u32; SHARD_BLOBS])> = Vec::new();
    for (sid, start, count) in &schemas {
        // Encode the shard's blobs in the fixed SHARD_BLOBS order:
        // per column (0..8) its .ccol, with a text column's .dict
        // immediately after. Lens land in the index record in the
        // same order (dict lens 0 for f64 columns).
        let mut lens = [0u32; SHARD_BLOBS];
        let mut slot = 0usize;
        let shard_start = bin.len() as u64;
        let mut shard_bytes: u64 = 0;
        for col in patterns.columns.iter() {
            let (cbytes, dbytes) = match col {
                Column::F64(v) => (ccol_bytes(&v[*start..*start + *count]), None),
                Column::Text(tc) => {
                    let mut dict = Dictionary::new();
                    let mut codes = Vec::with_capacity(*count);
                    for row in *start..*start + *count {
                        codes.push(dict.intern(tc.value_at(row)) as f64);
                    }
                    (ccol_bytes(&codes), Some(dict_bytes(&dict)))
                }
                Column::Vector(_) => return Err("patterns has a vector column".into()),
            };
            lens[slot] = cbytes.len() as u32;
            slot += 1;
            shard_bytes += cbytes.len() as u64;
            bin.extend_from_slice(&cbytes);
            if let Some(d) = dbytes {
                lens[slot] = d.len() as u32;
                slot += 1;
                shard_bytes += d.len() as u64;
                bin.extend_from_slice(&d);
            }
        }
        debug_assert_eq!(slot, SHARD_BLOBS);
        shard_bytes_total += shard_bytes;
        shards.push((*sid, *count, shard_bytes));
        records.push((*sid as u32, *count as u32, shard_start, lens));
    }
    std::fs::write(out.join("patterns.bin"), &bin)
        .map_err(|e| format!("write patterns.bin: {e}"))?;
    // patterns_index.bin: magic "PIDX1" + u32 count + records.
    let mut index = Vec::with_capacity(9 + records.len() * INDEX_RECORD_BYTES);
    index.extend_from_slice(b"PIDX1");
    index.extend_from_slice(&(records.len() as u32).to_le_bytes());
    for (sid, rows, start, lens) in &records {
        index.extend_from_slice(&sid.to_le_bytes());
        index.extend_from_slice(&rows.to_le_bytes());
        index.extend_from_slice(&start.to_le_bytes());
        for l in lens {
            index.extend_from_slice(&l.to_le_bytes());
        }
    }
    let index_bytes = index.len() as u64;
    std::fs::write(out.join("patterns_index.bin"), &index)
        .map_err(|e| format!("write patterns_index.bin: {e}"))?;

    let files = json!({
        "version": 3,
        "dumpVersion": dump_version,
        "coreManifest": "core/MANIFEST",
        "coreFiles": core_files,
        "coreBytes": core_bytes,
        "coreBin": "core.bin",
        "coreIndex": "core_index.bin",
        "coreBinBytes": core_bin_bytes,
        "coreIndexBytes": core_index_bytes,
        "patternsBin": "patterns.bin",
        "patternsIndex": "patterns_index.bin",
        "patternShardCount": shards.len(),
        "patternBytesTotal": shard_bytes_total,
        "patternIndexBytes": index_bytes,
    });
    std::fs::write(
        out.join("files.json"),
        serde_json::to_string_pretty(&files).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write files.json: {e}"))?;

    Ok(WebExportReport {
        dump_version,
        core_files: core_files.len(),
        core_bytes,
        core_bin_bytes,
        core_index_bytes,
        shard_count: shards.len(),
        shard_bytes_total,
        shards,
        index_bytes,
    })
}

/// Percentile helper for the CLI's shard-size report.
pub fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() as f64 * p) as usize).min(sorted.len() - 1)]
}

