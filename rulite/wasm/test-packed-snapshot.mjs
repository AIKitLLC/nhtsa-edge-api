// Exercise the generated wasm32 package offline. The host build of rulite-columns
// can decode Zstd even when the WebAssembly build cannot.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";

const [pkg, web, reference] = process.argv.slice(2);
const read = (file) => readFileSync(join(web, file));
const { default: init, VinDecoder } = await import(pathToFileURL(resolve(pkg, "nhtsa_rulite_wasm.js")));
await init({ module_or_path: readFileSync(join(pkg, "nhtsa_rulite_wasm_bg.wasm")) });
const decoder = new VinDecoder();

// Replay the v3 packed core and the lazy pattern ranges from export-web.
const files = JSON.parse(read("files.json"));
const index = read(files.coreIndex);
const core = read(files.coreBin);
for (let p = 0; p < index.length; ) {
  const length = index[p++];
  const name = index.toString("utf8", p, p + length);
  p += length;
  const offset = Number(index.readBigUInt64LE(p));
  const size = index.readUInt32LE(p + 8);
  p += 12;
  decoder.add_file(name, core.subarray(offset, offset + size));
}
decoder.open();
decoder.add_patterns_index(read(files.patternsIndex));
const patterns = read(files.patternsBin);

// The JS API has no explicit model-year argument.
const cases = JSON.parse(readFileSync(reference)).filter((entry) => entry.modelYear === null);
assert.ok(cases.length > 0, "missing TypeScript decode reference cases");
for (const [i, { vin, nowMs, result }] of cases.entries()) {
  const plan = JSON.parse(decoder.plan_shards(vin, nowMs));
  for (const { staged, schema_id, start, len } of plan.needed) {
    if (!staged) decoder.add_shard(schema_id, patterns.subarray(start, start + len));
  }
  const actual = JSON.parse(decoder.decode(vin, nowMs));
  assert.ok(isDeepStrictEqual(actual, result), `decode mismatch at case ${i}`);
}
console.log(`wasm32 matched ${cases.length} TypeScript reference cases`);
