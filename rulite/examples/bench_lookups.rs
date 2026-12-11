//! Lookup micro-benchmarks for the vPIC rulite snapshot.
//!
//! Usage: cargo run --release --example bench_lookups -- <snapshot-dir>
//!
//! Reports open time, peak RSS and per-lookup latency (mean over
//! repeated runs) for the lookups a VIN decode is built from, as
//! JSON lines. Used for the BEFORE/AFTER tables in docs/RULITE.md:
//! run it against a snapshot built by the code you want to measure.

use nhtsa_rulite::Snapshot;
use std::time::Instant;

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

fn bench<T>(name: &str, iters: usize, mut f: impl FnMut() -> T) -> (f64, f64) {
    // warm-up
    let _ = f();
    let t = Instant::now();
    for _ in 0..iters {
        std::hint::black_box(f());
    }
    let total_us = t.elapsed().as_secs_f64() * 1e6;
    let mean = total_us / iters as f64;
    println!("{{\"bench\":\"{name}\",\"iters\":{iters},\"mean_us\":{mean:.2},\"total_us\":{total_us:.0}}}");
    (mean, total_us)
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: bench_lookups <snapshot-dir>");
    let t = Instant::now();
    let snap = Snapshot::open(std::path::Path::new(&dir)).expect("open snapshot");
    println!(
        "{{\"bench\":\"open\",\"ms\":{:.1},\"rss_mb\":{:.1}}}",
        t.elapsed().as_secs_f64() * 1e3,
        rss_mb()
    );

    bench("lookup_wmi_1HG", 2000, || snap.lookup_wmi("1HG"));
    bench("lookup_wmi_miss", 2000, || snap.lookup_wmi("ZZZ"));
    bench("models_for_make_Honda", 2000, || {
        snap.models_for_make("Honda")
    });

    // Hottest schema = the schema_id with the most pattern rows.
    // (Setup scan only; not itself benchmarked.)
    let counts = snap.pattern_schema_counts();
    let (hot_schema, hot_rows) = counts
        .iter()
        .max_by_key(|(_, n)| *n)
        .map(|(s, n)| (*s, *n))
        .unwrap_or((0.0, 0));
    println!("{{\"bench\":\"hot_schema\",\"schema_id\":{hot_schema},\"pattern_rows\":{hot_rows}}}");
    bench("patterns_for_schema_hot", 200, || {
        snap.patterns_for_schema(hot_schema)
    });
    bench("patterns_for_schema_cold", 2000, || {
        snap.patterns_for_schema(1.0)
    });

    bench("decode_lookups_full_vin", 200, || {
        snap.decode_lookups("1HGCM82633A004352")
    });
    println!("{{\"bench\":\"rss_end\",\"rss_mb\":{:.1}}}", rss_mb());
}
