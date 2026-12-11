//! Factorisation probe (spike V4): store patterns as
//! refs (schema_id, pattern_id, tuple_ref, changed_on_ms) into a
//! shared tuple table (keys, element_id, attribute_id, resolved,
//! resolved_is_null), compressed, and report the live size.
//! Compare with the flat patterns table: 24,111,621 live bytes in
//! the PR #69 snapshot (spike measurement).
//!
//! Usage: cargo run --release --example factor_probe -- <assets-dir> <out-dir>

use rulite_store::{ColKind, ColumnBatch, ColumnDef, Store};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn defs(cols: &[(&str, ColKind)]) -> Vec<ColumnDef> {
    cols.iter()
        .map(|(n, k)| ColumnDef {
            name: n.to_string(),
            kind: *k,
        })
        .collect()
}

fn main() {
    let assets = PathBuf::from(std::env::args().nth(1).unwrap());
    let out = PathBuf::from(std::env::args().nth(2).unwrap());
    let _ = std::fs::remove_dir_all(&out);
    let store = Store::open_compressed(&out).unwrap();
    store
        .create_table(
            1,
            "pattern_tuples",
            defs(&[
                ("keys", ColKind::Text),
                ("element_id", ColKind::F64),
                ("attribute_id", ColKind::Text),
                ("resolved", ColKind::Text),
                ("resolved_is_null", ColKind::F64),
            ]),
            vec![],
        )
        .unwrap();
    store
        .create_table(
            2,
            "pattern_refs",
            defs(&[
                ("schema_id", ColKind::F64),
                ("pattern_id", ColKind::F64),
                ("tuple_ref", ColKind::F64),
                ("changed_on_ms", ColKind::F64),
            ]),
            vec![],
        )
        .unwrap();

    let mut files: Vec<PathBuf> = std::fs::read_dir(assets.join("schema"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();

    let mut tuples: HashMap<(String, i64, String, String, bool), f64> = HashMap::new();
    let (mut tk, mut te, mut ta, mut tr, mut tn) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut rs, mut rp, mut rt, mut rc) = (vec![], vec![], vec![], vec![]);
    // Same civil-days parse as the crate's parse_ts (the probe
    // must carry the real 724k-distinct changedOn values, or the
    // refs table compresses unrealistically well).
    let parse_ts = |v: &Value| -> f64 {
        let Some(s) = v.as_str() else { return -1.0 };
        if s.len() < 19 {
            return -1.0;
        }
        let num = |a: usize, n: usize| -> i64 { s[a..a + n].parse().unwrap_or(0) };
        let (y, m, d) = (num(0, 4), num(5, 2), num(8, 2));
        let (hh, mm, ss) = (num(11, 2), num(14, 2), num(17, 2));
        let ms: i64 = if s.len() >= 23 { num(20, 3) } else { 0 };
        let yy = if m <= 2 { y - 1 } else { y };
        let era = if yy >= 0 { yy } else { yy - 399 } / 400;
        let yoe = yy - era * 400;
        let mp = (m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146097 + doe - 719468;
        (((days * 24 + hh) * 60 + mm) * 60 + ss) as f64 * 1000.0 + ms as f64
    };
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let b: Value = serde_json::from_str(&text).unwrap();
        for (sid, rec) in b["schemas"].as_object().unwrap() {
            let sidf: f64 = sid.parse().unwrap();
            for p in rec["patterns"].as_array().unwrap() {
                let key = (
                    p[1].as_str().unwrap().to_string(),
                    p[2].as_f64().unwrap() as i64,
                    p[3].as_str().unwrap().to_string(),
                    p[4].as_str().unwrap_or("").to_string(),
                    p[4].is_null(),
                );
                let tref = *tuples.entry(key.clone()).or_insert_with(|| {
                    tk.push(key.0.clone());
                    te.push(key.1 as f64);
                    ta.push(key.2.clone());
                    tr.push(key.3.clone());
                    tn.push(if key.4 { 1.0 } else { 0.0 });
                    (tk.len() - 1) as f64
                });
                rs.push(sidf);
                rp.push(p[0].as_f64().unwrap());
                rt.push(tref);
                rc.push(parse_ts(&p[5]));
            }
        }
    }
    println!("tuples: {}, refs: {}", tk.len(), rs.len());
    store
        .append(
            1,
            vec![
                ColumnBatch::Text(tk),
                ColumnBatch::F64(te),
                ColumnBatch::Text(ta),
                ColumnBatch::Text(tr),
                ColumnBatch::F64(tn),
            ],
        )
        .unwrap();
    store
        .append(
            2,
            vec![
                ColumnBatch::F64(rs),
                ColumnBatch::F64(rp),
                ColumnBatch::F64(rt),
                ColumnBatch::F64(rc),
            ],
        )
        .unwrap();
    drop(store);
    let live = nhtsa_rulite::live_size(&out);
    println!("factored live bytes: {live} (flat patterns: 24,111,621)");
    let _ = Path::new(&out);
}
