//! nhtsa-rulite CLI — build and query the vPIC rulite snapshot.
//!
//! Usage:
//!   nhtsa-rulite build --assets <dir> --out <dir>
//!   nhtsa-rulite lookup-wmi <WMI> [--snapshot <dir>]
//!   nhtsa-rulite models <make name|id> [--snapshot <dir>]
//!   nhtsa-rulite decode-lookups <VIN> [--snapshot <dir>]
//!   nhtsa-rulite catalog [--search <query>]
//!
//! Every command prints one JSON object to stdout. The snapshot
//! dir defaults to $NHTSA_RULITE_SNAPSHOT or ./snapshot.
//! `catalog` needs no snapshot: it prints the agent catalog
//! (catalog.json) that ships with this crate.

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
                "usage: nhtsa-rulite <build|lookup-wmi|models|decode-lookups|catalog> [args]"
            );
            exit(2);
        }
    }
}
