//! Differential gate: Rust decoder vs TypeScript decoder.
//!
//! Decodes every VIN of the repo's golden fixture
//! (test/fixtures/vpic-golden.json — 300 VINs recorded from the
//! live vPIC API, the same fixture test/vpic/golden.test.ts locks
//! the TS decoder against) with BOTH decoders at matching timestamps
//! and compares the full DecodeResult field by field.
//!
//! The TS reference is produced by rulite/scripts/decode-golden.ts:
//!   bun rulite/scripts/decode-golden.ts --out=build/ts-decode.json
//! (the rulite CI workflow runs it before cargo test). Without
//! assets or the reference file this test SKIPS, like parity.rs.

use nhtsa_rulite::decode::{decode_vin, DecodeOptions};
use nhtsa_rulite::{build_snapshot, Snapshot};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn assets_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("VPIC_ASSETS_DIR") {
        let p = PathBuf::from(d);
        if p.join("core.json").exists() {
            return Some(p);
        }
    }
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/assets/vpic");
    if p.join("core.json").exists() {
        Some(p)
    } else {
        None
    }
}

fn ts_reference() -> Option<Vec<Value>> {
    let candidates = [
        std::env::var("VPIC_TS_DECODE_JSON").ok().map(PathBuf::from),
        Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/ts-decode.json")),
    ];
    for p in candidates.into_iter().flatten() {
        if p.exists() {
            let s = std::fs::read_to_string(&p).expect("read TS reference");
            return Some(serde_json::from_str(&s).expect("parse TS reference"));
        }
    }
    None
}

/// Deep-compare two JSON values; numbers compare as f64 (the TS
/// side has only f64; the Rust side emits integers). Returns a
/// description of the first difference found under `path`.
fn diff(path: &str, a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (xf, yf) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if xf == yf {
                None
            } else {
                Some(format!("{path}: rust={xf} ts={yf}"))
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: array len rust={} ts={}", x.len(), y.len()));
            }
            for (i, (u, v)) in x.iter().zip(y.iter()).enumerate() {
                if let Some(d) = diff(&format!("{path}[{i}]"), u, v) {
                    return Some(d);
                }
            }
            None
        }
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let d = diff(
                    &format!("{path}.{k}"),
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                );
                if d.is_some() {
                    return d;
                }
            }
            None
        }
        _ => {
            if a == b {
                None
            } else {
                Some(format!("{path}: rust={a} ts={b}"))
            }
        }
    }
}

#[test]
fn rust_decode_matches_ts_decode_on_golden_vins() {
    let Some(assets) = assets_dir() else {
        eprintln!("SKIP: no vPIC assets (run `pnpm build:data` or set VPIC_ASSETS_DIR)");
        return;
    };
    let Some(reference) = ts_reference() else {
        eprintln!(
            "SKIP: no TS reference (run `bun rulite/scripts/decode-golden.ts --out=build/ts-decode.json`)"
        );
        return;
    };
    assert_eq!(reference.len(), 304, "300 golden VINs + 4 year cases");

    let out = std::env::temp_dir().join(format!("nhtsa-rulite-decode-{}", std::process::id()));
    build_snapshot(&assets, &out).expect("build_snapshot");
    let snap = Snapshot::open(&out).expect("open snapshot");

    let mut failures: Vec<String> = Vec::new();
    for entry in &reference {
        let vin = entry["vin"].as_str().unwrap();
        let model_year = entry["modelYear"].as_i64();
        let rust = decode_vin(
            &snap,
            vin,
            &DecodeOptions {
                model_year,
                now_ms: entry["nowMs"].as_f64().expect("reference timestamp"),
            },
        )
        .unwrap_or_else(|e| panic!("decode {vin}: {e}"));
        let rust_json = serde_json::to_value(&rust).unwrap();
        if let Some(d) = diff(vin, &rust_json, &entry["result"]) {
            failures.push(format!("{d} (year={model_year:?}, now={})", entry["nowMs"]));
        }
    }
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from the TS decoder:\n{}",
        failures.len(),
        reference.len(),
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
