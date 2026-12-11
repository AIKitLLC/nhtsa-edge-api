//! End-to-end decode benchmark: Rust native offline decoder
//! over the rulite snapshot, on the repo's 300 golden VINs.
//!
//! Usage: cargo run --release --example bench_decode -- <snapshot-dir> [golden-fixture]
//!
//! The fixture defaults to ../test/fixtures/vpic-golden.json
//! relative to this crate. `now` is fixed at 2026-12-11 (same as
//! the differential gate) so runs are reproducible. Compare with
//! the TS decoder on the same VINs and clock:
//!   bun rulite/scripts/decode-golden.ts --bench

use nhtsa_rulite::decode::{decode_vin, DecodeOptions};
use nhtsa_rulite::Snapshot;
use std::time::Instant;

const NOW_MS: f64 = 1_796_947_200_000.0; // 2026-12-11T00:00:00.000Z

fn rss_mb() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("VmHWM:") {
            let kb: f64 = v
                .trim()
                .trim_end_matches(" kB")
                .trim()
                .parse()
                .unwrap_or(0.0);
            return kb / 1024.0;
        }
    }
    0.0
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: bench_decode <snapshot-dir>");
    let fixture = std::env::args().nth(2).unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../test/fixtures/vpic-golden.json"
        )
        .to_string()
    });
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&fixture).expect("read fixture")).unwrap();
    let vins: Vec<(String, Option<i64>)> = golden["vins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["vin"].as_str().unwrap().to_string(),
                e["modelYear"].as_i64(),
            )
        })
        .collect();

    let t = Instant::now();
    let snap = Snapshot::open(std::path::Path::new(&dir)).expect("open snapshot");
    let open_ms = t.elapsed().as_secs_f64() * 1e3;

    let decode_all = |snap: &Snapshot| -> Vec<f64> {
        vins.iter()
            .map(|(vin, year)| {
                let t = Instant::now();
                let r = decode_vin(
                    snap,
                    vin,
                    &DecodeOptions {
                        model_year: *year,
                        now_ms: NOW_MS,
                    },
                )
                .expect("decode");
                std::hint::black_box(r.elements.len());
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect()
    };

    let _ = decode_all(&snap); // warm-up (regex caches)
    let mut times: Vec<f64> = Vec::new();
    for _ in 0..3 {
        times.extend(decode_all(&snap));
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: usize| times[((p * times.len()) / 100).min(times.len() - 1)];
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "{{\"decoder\":\"rust\",\"vins\":{},\"samples\":{},\"open_ms\":{:.1},\"mean_ms\":{:.3},\"p50_ms\":{:.3},\"p99_ms\":{:.3},\"rss_mb\":{:.1}}}",
        vins.len(),
        times.len(),
        open_ms,
        mean,
        pct(50),
        pct(99),
        rss_mb()
    );
}
