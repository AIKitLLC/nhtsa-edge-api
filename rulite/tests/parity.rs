//! Parity gates for the vPIC rulite snapshot.
//!
//! (a) Row-count parity: every snapshot table's row count equals
//!     an independent count taken straight from the JSON assets
//!     (the same counting the 2026-12-11 spike did in Python).
//! (b) Lookup parity: sampled WMI records and make->models lists
//!     from the snapshot equal the JSON assets (the data the TS
//!     decode path reads today).
//! (c) CLI smoke: the shipped binary answers `catalog`,
//!     `catalog --search` and `lookup-wmi` with parseable JSON.
//!
//! The heavy test needs the built vPIC assets (`pnpm build:data`,
//! or the repo CI's asset build). Without them it SKIPS (prints
//! why) so a bare `cargo test` stays green; with them it is a real
//! gate. Assets dir: $VPIC_ASSETS_DIR, else ../../build/assets/vpic
//! relative to this crate.

use nhtsa_rulite::{build_snapshot, catalog, Snapshot};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn read_json(p: &Path) -> Value {
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("parse {}: {e}", p.display()))
}

fn list_json(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    v.sort();
    v
}

/// Independent per-table row counts from the JSON assets alone.
fn asset_counts(a: &Path) -> BTreeMap<String, usize> {
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |k: &str, n: usize| *c.entry(k.to_string()).or_default() += n;

    let makes = read_json(&a.join("catalog/makes.json"));
    add("makes", makes.as_array().unwrap().len());
    for f in list_json(&a.join("catalog/models")) {
        let b = read_json(&f);
        for lst in b.as_object().unwrap().values() {
            add("models", lst.as_array().unwrap().len());
        }
    }
    let core = read_json(&a.join("core.json"));
    add("elements", core["elements"].as_array().unwrap().len());
    add("error_codes", core["errorCodes"].as_array().unwrap().len());
    add("conversions", core["conversions"].as_array().unwrap().len());
    add("core_meta", 1 + core["buckets"].as_object().unwrap().len());
    add("defaults", core["defaults"].as_array().unwrap().len());
    for lst in core["engineModels"].as_object().unwrap().values() {
        add("engine_patterns", lst.as_array().unwrap().len());
    }
    add(
        "vin_descriptors",
        core["vinDescriptors"].as_object().unwrap().len(),
    );

    for f in list_json(&a.join("wmi")) {
        let b = read_json(&f);
        for r in b.as_object().unwrap().values() {
            add("wmi", 1);
            add("wmi_makes", r["makes"].as_array().unwrap().len());
            add("wmi_schemas", r["schemas"].as_array().unwrap().len());
            add(
                "wmi_checkdigit",
                r["checkDigitExceptions"].as_array().unwrap().len(),
            );
            for posmap in r["validCharsByYear"].as_object().unwrap().values() {
                add("valid_chars", posmap.as_object().unwrap().len());
            }
        }
    }
    for f in list_json(&a.join("schema")) {
        let b = read_json(&f);
        for rec in b["schemas"].as_object().unwrap().values() {
            add("schemas", 1);
            add("patterns", rec["patterns"].as_array().unwrap().len());
        }
        for makes in b["modelMakes"].as_object().unwrap().values() {
            add("model_makes", makes.as_array().unwrap().len());
        }
    }
    for f in list_json(&a.join("spec")) {
        let b = read_json(&f);
        for lst in b["byMake"].as_object().unwrap().values() {
            for s in lst.as_array().unwrap() {
                add("spec_schemas", 1);
                add("spec_models", s["modelIds"].as_array().unwrap().len());
                add("spec_years", s["years"].as_array().unwrap().len());
                for g in s["groups"].as_array().unwrap() {
                    add("spec_keys", g["keys"].as_array().unwrap().len());
                    add("spec_values", g["values"].as_array().unwrap().len());
                }
            }
        }
    }
    c
}

#[test]
fn catalog_is_complete_and_agent_readable() {
    let cat = catalog();
    let tables = cat["tables"].as_array().expect("catalog.tables");
    assert_eq!(tables.len(), 23, "catalog must describe all 23 tables");
    for t in tables {
        for key in ["name", "description", "why", "what", "how", "caveats"] {
            assert!(t.get(key).is_some(), "table {} missing {key}", t["name"]);
        }
        let cols = t["what"]["columns"].as_array().expect("what.columns");
        assert!(!cols.is_empty(), "table {} has no columns", t["name"]);
        for c in cols {
            assert!(c.get("meaning").is_some(), "column without meaning: {c}");
        }
    }
    let ops = cat["operations"].as_array().expect("catalog.operations");
    assert_eq!(ops.len(), 5);
    for op in ops {
        // the rulite-mcp catalog-entry shape
        for key in ["name", "channel", "description", "input_schema"] {
            assert!(op.get(key).is_some(), "op {} missing {key}", op["name"]);
        }
    }
    assert_eq!(cat["examples"].as_array().unwrap().len(), 4);
}

#[test]
fn snapshot_parity_against_json_assets() {
    let Some(assets) = assets_dir() else {
        eprintln!("SKIP: no vPIC assets (run `pnpm build:data` or set VPIC_ASSETS_DIR)");
        return;
    };
    let out = std::env::temp_dir().join(format!("nhtsa-rulite-parity-{}", std::process::id()));
    let rep = build_snapshot(&assets, &out).expect("build_snapshot");
    let snap = Snapshot::open(&out).expect("open snapshot");

    // (a) row-count parity, all tables except `ranges` (the
    // index's own size is a build artifact; its correctness is
    // exercised by every lookup below and by the range-sum check)
    let expect = asset_counts(&assets);
    let got: BTreeMap<String, usize> = rep.rows.iter().cloned().collect();
    assert_eq!(expect.len(), 22, "asset counting must cover all tables");
    for (name, n) in &expect {
        assert_eq!(got.get(name), Some(n), "row-count parity failed for {name}");
    }
    // ranges: the table-6 (patterns) blocks must tile the whole
    // patterns table exactly.
    assert!(
        snap.range_count() > 0,
        "snapshot must carry the ranges index"
    );
    let mut tiled = 0usize;
    for (sid, n) in snap.pattern_schema_counts() {
        let (start, count) = snap
            .range(6, sid, -1.0)
            .unwrap_or_else(|| panic!("no patterns range for schema {sid}"));
        assert_eq!(count, n, "patterns range count for schema {sid}");
        assert!(start + count <= got["patterns"]);
        tiled += count;
    }
    assert_eq!(
        tiled, got["patterns"],
        "patterns ranges must tile the table"
    );

    // (b) lookup parity — WMI sample: every 499th WMI (sorted) +
    // the two known anchors; >= 20 samples by construction.
    let mut wmis: Vec<(String, Value)> = Vec::new();
    for f in list_json(&assets.join("wmi")) {
        let b = read_json(&f);
        for (wmi, r) in b.as_object().unwrap() {
            wmis.push((wmi.clone(), r.clone()));
        }
    }
    wmis.sort_by(|a, b| a.0.cmp(&b.0));
    let mut sample: Vec<&(String, Value)> = wmis.iter().step_by(499).collect();
    for anchor in ["1HG", "5YJ"] {
        if let Some(r) = wmis.iter().find(|(w, _)| w == anchor) {
            if !sample.contains(&r) {
                sample.push(r);
            }
        }
    }
    assert!(sample.len() >= 20, "WMI sample too small: {}", sample.len());
    for (wmi, rec) in &sample {
        let info = snap
            .lookup_wmi(wmi)
            .unwrap_or_else(|| panic!("snapshot missing WMI {wmi}"));
        assert_eq!(
            info.manufacturer_name,
            rec["manufacturerName"].as_str().unwrap_or(""),
            "manufacturer parity for {wmi}"
        );
        let mut asset_makes: Vec<(f64, String)> = rec["makes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m[0].as_f64().unwrap(), m[1].as_str().unwrap().to_string()))
            .collect();
        let mut snap_makes = info.makes.clone();
        asset_makes.sort_by(|a, b| a.0.total_cmp(&b.0));
        snap_makes.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(snap_makes, asset_makes, "makes parity for {wmi}");
        assert_eq!(
            info.schemas.len(),
            rec["schemas"].as_array().unwrap().len(),
            "schema-link parity for {wmi}"
        );
    }

    // (b2) make -> models parity on a sample of makes
    let makes = read_json(&assets.join("catalog/makes.json"));
    let makes = makes.as_array().unwrap();
    let mut asset_models: BTreeMap<i64, Vec<(f64, String)>> = BTreeMap::new();
    for f in list_json(&assets.join("catalog/models")) {
        let b = read_json(&f);
        for (mid, lst) in b.as_object().unwrap() {
            for m in lst.as_array().unwrap() {
                asset_models.entry(mid.parse().unwrap()).or_default().push((
                    m["id"].as_f64().unwrap(),
                    m["name"].as_str().unwrap().to_string(),
                ));
            }
        }
    }
    let make_sample: Vec<&Value> = makes.iter().step_by(499).collect();
    assert!(
        make_sample.len() >= 20,
        "make sample: {}",
        make_sample.len()
    );
    for m in make_sample {
        let name = m["name"].as_str().unwrap();
        let id = m["id"].as_f64().unwrap();
        let (sid, _sname, mut models) = snap
            .models_for_make(name)
            .unwrap_or_else(|| panic!("snapshot missing make {name}"));
        assert_eq!(sid, id, "make id parity for {name}");
        let mut expect = asset_models.get(&(id as i64)).cloned().unwrap_or_default();
        models.sort_by(|a, b| a.0.total_cmp(&b.0));
        expect.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(models, expect, "models parity for {name}");
    }

    // (c) CLI smoke against the same snapshot
    let bin = env!("CARGO_BIN_EXE_nhtsa-rulite");
    let run = |args: &[&str]| -> Value {
        let o = Command::new(bin).args(args).output().expect("run CLI");
        assert!(
            o.status.success(),
            "CLI {args:?} failed: {}",
            String::from_utf8_lossy(&o.stdout)
        );
        serde_json::from_slice(&o.stdout).expect("CLI output is JSON")
    };
    let cat = run(&["catalog"]);
    assert_eq!(cat["tables"].as_array().unwrap().len(), 23);
    let search = run(&["catalog", "--search", "wmi manufacturer lookup"]);
    assert!(
        search["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "lookup_wmi"),
        "catalog search must surface lookup_wmi"
    );
    let snap_s = out.to_str().unwrap();
    let wmi = run(&["lookup-wmi", "1HG", "--snapshot", snap_s]);
    assert!(wmi["manufacturer_name"].as_str().unwrap().contains("HONDA"));
    let dec = run(&["decode-lookups", "1HGCM82633A004352", "--snapshot", snap_s]);
    assert_eq!(dec["vin"], "1HGCM82633A004352");
    assert!(dec["note"].as_str().unwrap().contains("NOT a full decode"));
    // full decode smoke (the differential gate is decode_parity.rs)
    let full = run(&[
        "decode",
        "1HGCM82633A004352",
        "--now",
        "2026-12-11T00:00:00.000Z",
        "--snapshot",
        snap_s,
    ]);
    assert_eq!(full["manufacturerId"], "988");
    let make = full["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["elementId"] == 26)
        .expect("Make element");
    assert_eq!(make["value"], "HONDA");

    let _ = std::fs::remove_dir_all(&out);
}
