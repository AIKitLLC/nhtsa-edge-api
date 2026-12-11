//! nhtsa-rulite CLI — build and query the vPIC rulite snapshot.
//!
//! Usage:
//!   nhtsa-rulite build --assets <dir> --out <dir>
//!   nhtsa-rulite lookup-wmi <WMI> [--snapshot <dir>]
//!   nhtsa-rulite models <make name|id> [--snapshot <dir>]
//!   nhtsa-rulite decode-lookups <VIN> [--snapshot <dir>]
//!   nhtsa-rulite decode <VIN> [--year <YYYY>] [--now <ISO8601>] [--snapshot <dir>]
//!   nhtsa-rulite export-web <snapshot dir> <out dir>
//!   nhtsa-rulite catalog [--search <query>]
//!
//! Every command prints one JSON object to stdout. The snapshot
//! dir defaults to $NHTSA_RULITE_SNAPSHOT or ./snapshot.
//! `catalog` needs no snapshot: it prints the agent catalog
//! (catalog.json) that ships with this crate.
//!
//! `decode` is the full offline VIN decoder (the Rust port of
//! src/vpic/decode.ts, reading the snapshot through the ranges
//! index): no network, no JSON assets. --now fixes the clock
//! (for reproducible runs/tests); default is the current time.

use nhtsa_rulite::decode::{decode_vin, DecodeOptions};
use nhtsa_rulite::{build_snapshot, catalog, catalog_search, Snapshot};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::exit;

fn fail(msg: &str) -> ! {
    println!("{}", json!({"error": msg}));
    exit(1)
}

fn take_flag(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn positional(args: &[String], skip: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i].starts_with("--") {
            i += 2;
        } else {
            out.push(args[i].clone());
            i += 1;
        }
    }
    out.into_iter().skip(skip).collect()
}

/// Parse "YYYY-MM-DDTHH:MM:SS(.mmm)(Z|±HH:MM)" to epoch millis.
/// Only the shapes the CLI/tests pass; returns None otherwise.
fn parse_iso_ms(s: &str) -> Option<f64> {
    let s = s.trim();
    let (date, time) = s.split_once('T').or_else(|| s.split_once(' '))?;
    let mut ymd = date.split('-');
    let (y, mo, d): (i64, i64, i64) = (
        ymd.next()?.parse().ok()?,
        ymd.next()?.parse().ok()?,
        ymd.next()?.parse().ok()?,
    );
    let time = time.trim_end_matches('Z');
    let (time, offset_min) = match time.rfind(['+', '-']) {
        Some(i) if i > 8 => {
            let (t, off) = time.split_at(i);
            let sign = if time.as_bytes()[i] == b'-' { -1 } else { 1 };
            let mut parts = off[1..].split(':');
            let oh: i64 = parts.next()?.parse().ok()?;
            let om: i64 = parts.next().unwrap_or("0").parse().ok()?;
            (t, sign * (oh * 60 + om))
        }
        _ => (time, 0),
    };
    let mut hms = time.split(':');
    let (hh, mm) = (
        hms.next()?.parse::<i64>().ok()?,
        hms.next()?.parse::<i64>().ok()?,
    );
    let (ss, ms) = match hms.next() {
        Some(sec) => match sec.split_once('.') {
            Some((s2, frac)) => (
                s2.parse::<i64>().ok()?,
                format!("{:0<3}", &frac[..frac.len().min(3)])
                    .parse::<i64>()
                    .ok()?,
            ),
            None => (sec.parse::<i64>().ok()?, 0),
        },
        None => (0, 0),
    };
    // days from civil (Howard Hinnant), same as the builder
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let local = (((days * 24 + hh) * 60 + mm) * 60 + ss) * 1000 + ms;
    Some((local - offset_min * 60_000) as f64)
}

fn snapshot_path(args: &[String]) -> PathBuf {
    take_flag(args, "--snapshot")
        .or_else(|| std::env::var("NHTSA_RULITE_SNAPSHOT").ok())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("snapshot"))
}

fn open(args: &[String]) -> Snapshot {
    let dir = snapshot_path(args);
    Snapshot::open(&dir).unwrap_or_else(|e| fail(&format!("open snapshot {}: {e}", dir.display())))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    match cmd {
        "build" => {
            let assets = take_flag(&args, "--assets")
                .unwrap_or_else(|| fail("build needs --assets <dir> (the vpic assets dir)"));
            let out = take_flag(&args, "--out")
                .unwrap_or_else(|| fail("build needs --out <dir> (snapshot output dir)"));
            match build_snapshot(&PathBuf::from(&assets), &PathBuf::from(&out)) {
                Ok(rep) => println!(
                    "{}",
                    json!({
                        "snapshot": out,
                        "total_rows": rep.total_rows,
                        "live_bytes": rep.live_bytes,
                        "elapsed_ms": rep.elapsed_ms,
                        "tables": rep.rows.iter().map(|(n, c)| json!({"name": n, "rows": c})).collect::<Vec<_>>(),
                    })
                ),
                Err(e) => fail(&e),
            }
        }
        "lookup-wmi" => {
            let pos = positional(&args, 1);
            let wmi = pos
                .first()
                .unwrap_or_else(|| fail("lookup-wmi needs a WMI argument"));
            let snap = open(&args);
            match snap.lookup_wmi(wmi) {
                Some(info) => println!("{}", info.to_json()),
                None => fail(&format!("WMI {wmi} not found in snapshot")),
            }
        }
        "models" => {
            let pos = positional(&args, 1);
            let make = pos
                .first()
                .unwrap_or_else(|| fail("models needs a make name or id"));
            let snap = open(&args);
            match snap.models_for_make(make) {
                Some((id, name, models)) => println!(
                    "{}",
                    json!({
                        "make_id": id,
                        "make": name,
                        "model_count": models.len(),
                        "models": models.iter().map(|(mid, n)| json!({"model_id": mid, "name": n})).collect::<Vec<_>>(),
                    })
                ),
                None => fail(&format!("make {make} not found in snapshot")),
            }
        }
        "decode-lookups" => {
            let pos = positional(&args, 1);
            let vin = pos
                .first()
                .unwrap_or_else(|| fail("decode-lookups needs a VIN argument"));
            let snap = open(&args);
            println!("{}", snap.decode_lookups(vin));
        }
        "decode" => {
            let pos = positional(&args, 1);
            let vin = pos
                .first()
                .unwrap_or_else(|| fail("decode needs a VIN argument"));
            let year = take_flag(&args, "--year").map(|y| {
                y.parse::<i64>()
                    .unwrap_or_else(|_| fail("--year must be a number"))
            });
            let now_ms = match take_flag(&args, "--now") {
                Some(iso) => parse_iso_ms(&iso).unwrap_or_else(|| {
                    fail("--now must be ISO8601, e.g. 2026-12-11T00:00:00.000Z")
                }),
                None => std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as f64)
                    .unwrap_or(0.0),
            };
            let snap = open(&args);
            match decode_vin(
                &snap,
                vin,
                &DecodeOptions {
                    model_year: year,
                    now_ms,
                },
            ) {
                Ok(result) => println!(
                    "{}",
                    serde_json::to_string(&result).unwrap_or_else(|e| fail(&e.to_string()))
                ),
                Err(e) => fail(&e),
            }
        }
        "export-web" => {
            let pos = positional(&args, 1);
            let (snap_dir, out_dir) = match (pos.first(), pos.get(1)) {
                (Some(s), Some(o)) => (PathBuf::from(s), PathBuf::from(o)),
                _ => fail("export-web needs <snapshot dir> and <out dir>"),
            };
            match nhtsa_rulite::web_export::export_web_snapshot(&snap_dir, &out_dir) {
                Ok(rep) => {
                    let mut sizes: Vec<u64> = rep.shards.iter().map(|(_, _, b)| *b).collect();
                    sizes.sort_unstable();
                    let pct = |p: f64| nhtsa_rulite::web_export::percentile(&sizes, p);
                    println!(
                        "{}",
                        json!({
                            "dump_version": rep.dump_version,
                            "core_files": rep.core_files,
                            "core_bytes": rep.core_bytes,
                            "core_bin_bytes": rep.core_bin_bytes,
                            "core_index_bytes": rep.core_index_bytes,
                            "pattern_shards": rep.shard_count,
                            "pattern_shard_bytes_total": rep.shard_bytes_total,
                            "pattern_index_bytes": rep.index_bytes,
                            "shard_bytes": {
                                "min": sizes.first().copied().unwrap_or(0),
                                "median": pct(0.5),
                                "p95": pct(0.95),
                                "p99": pct(0.99),
                                "max": sizes.last().copied().unwrap_or(0),
                            },
                            "out": out_dir.display().to_string(),
                        })
                    );
                }
                Err(e) => fail(&e),
            }
        }
        "catalog" => {
            if let Some(q) = take_flag(&args, "--search") {
                let results = catalog_search(&q);
                println!(
                    "{}",
                    json!({"query": q, "count": results.len(), "results": results})
                );
            } else {
                let cat: Value = catalog();
                println!("{cat}");
            }
        }
        _ => {
            eprintln!(
                "usage: nhtsa-rulite <build|lookup-wmi|models|decode-lookups|decode|catalog> [args]"
            );
            exit(2);
        }
    }
}
