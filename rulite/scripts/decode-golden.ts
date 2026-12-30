#!/usr/bin/env bun
/**
 * TS reference decoder for the rulite differential gate.
 *
 * Decodes every VIN of the repo's golden fixture (test/fixtures/
 * vpic-golden.json — 300 VINs recorded from the live vPIC API) with
 * the TypeScript decoder (src/vpic/decode.ts) over the locally
 * built assets, recording each timestamp so Rust can reproduce the
 * run exactly. Two modes:
 *
 *   bun rulite/scripts/decode-golden.ts --out=build/ts-decode.json
 *       write [{vin, modelYear, nowMs, result}] for rulite/tests/decode_parity.rs
 *   bun rulite/scripts/decode-golden.ts --bench
 *       print per-VIN decode latency (mean/p50/p99) as JSON
 *
 * Offline: reads only build/assets + the fixture. No network.
 */

import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { decodeVin } from "../../src/vpic/decode";
import { VpicStore } from "../../src/vpic/store";
import { fsAssetReader } from "../../scripts/vpic/lib/fs-reader";

const root = resolve(import.meta.dirname ?? ".", "../..");
const arg = (name: string, fallback: string): string =>
  process.argv.find((a) => a.startsWith(`--${name}=`))?.slice(name.length + 3) ?? fallback;

const assetsDir = resolve(root, arg("assets", "build/assets"));
const goldenPath = resolve(root, arg("golden", "test/fixtures/vpic-golden.json"));
const now = new Date(arg("now", "2026-12-11T00:00:00.000Z"));
const bench = process.argv.includes("--bench");

interface GoldenFile {
  dumpVersion: string;
  vins: { vin: string; modelYear?: number }[];
}

const golden = JSON.parse(readFileSync(goldenPath, "utf-8")) as GoldenFile;
const store = new VpicStore(fsAssetReader(assetsDir));

if (bench) {
  // One warm pass (bucket files land in the store cache), then timed passes.
  for (const e of golden.vins) await decodeVin(store, e.vin, { modelYear: e.modelYear ?? null, now });
  const times: number[] = [];
  for (let round = 0; round < 3; round++) {
    for (const e of golden.vins) {
      const t = performance.now();
      await decodeVin(store, e.vin, { modelYear: e.modelYear ?? null, now });
      times.push(performance.now() - t);
    }
  }
  times.sort((a, b) => a - b);
  const pct = (p: number) => times[Math.min(times.length - 1, Math.floor((p / 100) * times.length))] ?? 0;
  const mean = times.reduce((a, b) => a + b, 0) / times.length;
  console.log(
    JSON.stringify({
      decoder: "ts",
      vins: golden.vins.length,
      samples: times.length,
      mean_ms: +mean.toFixed(3),
      p50_ms: +pct(50).toFixed(3),
      p99_ms: +pct(99).toFixed(3),
    })
  );
} else {
  const out = arg("out", "");
  if (!out) throw new Error("--out <file> is required (or pass --bench)");
  const results = [];
  // Keep the benchmark and the 300 recorded VINs unchanged. The same
  // descriptor should exercise both a matching year and error 12.
  const vin = "5YJ3E1EA6KF000000"; // Synthetic serial, valid check digit.
  const cases = [
    ...golden.vins.map((e) => ({ ...e, now })),
    { vin, modelYear: 2019, now },
    { vin, modelYear: 2018, now },
    // The upper model-year limit is the UTC calendar year + 2.
    { vin, modelYear: 2019, now: new Date("2016-12-31T23:59:59.999Z") },
    { vin, modelYear: 2019, now: new Date("2017-01-01T00:00:00.000Z") },
  ];
  for (const e of cases) {
    const modelYear = e.modelYear ?? null;
    const result = await decodeVin(store, e.vin, { modelYear, now: e.now });
    results.push({ vin: e.vin, modelYear, nowMs: e.now.getTime(), result });
  }
  writeFileSync(join(root, out), JSON.stringify(results));
  console.log(JSON.stringify({ wrote: out, vins: results.length, dumpVersion: golden.dumpVersion }));
}
