// Full-decode web verification harness (Node).
// Loads the NEW wasm pkg + web snapshot v2 from disk (shard fetches
// simulated as byte-range reads of patterns.bin, exactly what the
// browser does with HTTP Range), decodes 11 diverse VINs, and diffs
// every field against the LIVE vPIC API (Extended + plain).
import { readFile } from "node:fs/promises";
const PKG = process.env.WASM_PKG_DIR ?? "/tmp/pkg-new";
const { default: init, VinDecoder } = await import(PKG + "/nhtsa_rulite_wasm.js");

const WEB = process.env.WEB_SNAPSHOT_V2 ?? "web-v2"; // dir produced by `nhtsa-rulite export-web`
const NOW_MS = 1765411200000; // 2026-12-11T00:00:00Z, golden-fixture clock
const NCSA = ["NCSABodyType", "NCSAMake", "NCSAModel", "NCSANote",
  "NCSAMappingException", "NCSAMapExcApprovedOn", "NCSAMapExcApprovedBy"];

const t0 = Date.now();
await init({ module_or_path: await readFile(PKG + "/nhtsa_rulite_wasm_bg.wasm") });
const dec = new VinDecoder();
const files = JSON.parse(await readFile(`${WEB}/files.json`, "utf8"));
dec.add_file("MANIFEST", await readFile(`${WEB}/core/MANIFEST`));
for (const name of files.coreFiles) {
  dec.add_file(name, await readFile(`${WEB}/core/${name}`));
}
const coreMs = Date.now() - t0;
const counts = JSON.parse(dec.open());
console.log("core open:", counts.opened, "core+init ms:", coreMs);

const tIdx = Date.now();
dec.add_patterns_index(await readFile(`${WEB}/patterns_index.bin`));
const indexMs = Date.now() - tIdx;
const bin = await readFile(`${WEB}/patterns.bin`);

const golden = JSON.parse(await readFile(
  "../../test/fixtures/vpic-golden.json", "utf8"));
const pick = [0, 40, 80, 120, 160, 200, 299].map((i) => golden.vins[i].vin);
const vins = [...new Set([
  "1HGCM82633A004352", "5YJ3E1EA7KF000001", "YV4BR00KXL1234567",
  "ZACCJABT0FPB71014", "KMTGB4SDDRU228042", ...pick,
])].slice(0, 12);
console.log("VINs:", vins.length);

const norm = (v) => String(v ?? "").toUpperCase().replace(/[^A-Z0-9]+/g, " ").trim().replace(/\s+/g, " ");

async function live(vin, extended) {
  const ep = extended ? "DecodeVinValuesExtended" : "DecodeVinValues";
  const r = await fetch(`https://vpic.nhtsa.dot.gov/api/vehicles/${ep}/${vin}?format=json`);
  const j = await r.json();
  return j.Results[0];
}

const perVin = [];
const fieldStats = new Map(); // field -> {match, matchEmpty, format, differs:[], notComparable}
let plainExtDiffs = 0;
for (const vin of vins) {
  const plan = JSON.parse(dec.plan_shards(vin, NOW_MS));
  let shardBytes = 0, shardCount = 0;
  const tShard = performance.now();
  for (const need of plan.needed) {
    if (need.staged) continue;
    shardBytes += need.len; shardCount++;
    dec.add_shard(need.schema_id, bin.subarray(need.start, need.start + need.len));
  }
  const shardMs = performance.now() - tShard;
  const tDec = performance.now();
  const values = JSON.parse(dec.decode_values(vin, NOW_MS));
  const decMs = performance.now() - tDec;
  const ext = await live(vin, true);
  const plain = await live(vin, false);
  // plain vs Extended: which keys differ in VALUES?
  const peDiff = Object.keys(ext).filter((k) => String(ext[k] ?? "") !== String(plain[k] ?? ""));
  if (peDiff.some((k) => !NCSA.includes(k))) plainExtDiffs++;
  const keys = [...new Set([...Object.keys(values), ...Object.keys(ext)])].sort();
  const row = { vin, shard_bytes: shardBytes, shard_count: shardCount, shard_ms: +shardMs.toFixed(2), decode_ms: +decMs.toFixed(2), fields: {} };
  for (const k of keys) {
    const off = values[k] ?? null;
    const lv = ext[k] ?? null;
    let st;
    if (NCSA.includes(k)) st = { s: "not_comparable", why: "private NCSA data, not in public dump" };
    else if (off === null) st = { s: "not_comparable", why: "offline output has no such key" };
    else if (lv === null) st = { s: "not_comparable", why: "live Values returns no such key" };
    else if (String(off) === String(lv)) st = { s: String(off) === "" ? "match_empty" : "match" };
    else if (norm(off) === norm(lv)) st = { s: "match_format", off, lv };
    else st = { s: "differs", off, lv, kind: off === "" ? "offline_empty" : lv === "" ? "live_empty" : "value_differs" };
    row.fields[k] = st;
    const agg = fieldStats.get(k) ?? { match: 0, match_empty: 0, match_format: 0, differs: [], not_comparable: 0 };
    if (st.s === "differs") agg.differs.push({ vin, off: st.off, lv: st.lv, kind: st.kind });
    else if (st.s === "not_comparable") agg.not_comparable++;
    else agg[st.s]++;
    fieldStats.set(k, agg);
  }
  perVin.push(row);
  const c = Object.values(row.fields).reduce((a, f) => (a[f.s] = (a[f.s] ?? 0) + 1, a), {});
  console.log(vin, JSON.stringify(c), `shards ${shardCount}/${shardBytes}B decode ${row.decode_ms}ms MY=${values.ModelYear} Model=${values.Model}`);
}

const summary = {
  generated_at: new Date().toISOString(),
  now_ms: NOW_MS,
  core_load_ms_node: coreMs, index_parse_ms_node: indexMs,
  vins: perVin.map(({ vin, shard_bytes, shard_count, decode_ms }) => ({ vin, shard_bytes, shard_count, decode_ms })),
  plain_vs_extended_non_ncsa_value_diffs_vins: plainExtDiffs,
  fields: Object.fromEntries([...fieldStats.entries()].sort().map(([k, v]) => [k, v])),
};
await import("node:fs").then((fs) => fs.writeFileSync(
  process.env.VERIFY_OUT ?? "report.json", JSON.stringify({ summary, perVin }, null, 1)));
const tot = [...fieldStats.values()].reduce((a, f) => ({
  match: a.match + f.match, match_empty: a.match_empty + f.match_empty,
  match_format: a.match_format + f.match_format, differs: a.differs + f.differs.length,
  not_comparable: a.not_comparable + f.not_comparable,
}), { match: 0, match_empty: 0, match_format: 0, differs: 0, not_comparable: 0 });
console.log("TOTALS over", Object.keys(summary.fields).length, "fields x", vins.length, "VINs:", JSON.stringify(tot));
