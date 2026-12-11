// Node test for webmcp.js + tools.json against the REAL shipped
// prompt-ai.js tool definitions. Run: node test-webmcp.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createTools } from "./prompt-ai.js";
import { detectWebMCP, registerWebMCPTools } from "./webmcp.js";

let passed = 0;
const ok = (cond, msg) => { assert.ok(cond, msg); passed++; console.log("ok -", msg); };

// Stub engine exposing every capability, so createTools yields all 6 tools.
const engine = {
  decodeLookups: (vin) => ({ vin, wmi: { manufacturer_name: "STUB MOTORS" } }),
  lookupWmi: (wmi) => ({ wmi, manufacturer_name: "STUB MOTORS", makes: [{ name: "Stub" }] }),
  modelsForMake: (make) => ({ make, model_count: 2, models: [{ name: "S1" }, { name: "S2" }] }),
  decodeVinFull: async (vin) => ({ VIN: vin, Make: "Stub", Model: "S1", ModelYear: "2020" }),
  compareWithLive: async (vin) => ({ vin, sources: [] }),
};
const expectedTools = createTools(engine);
const expectedNames = expectedTools.map((t) => t.name);
assert.deepEqual(expectedNames, [
  "decode_lookups", "lookup_wmi", "models_for_make",
  "get_benchmarks", "decode_vin_full", "compare_with_live",
]);
passed++; console.log("ok - stub engine yields all 6 tools");

// --- detectWebMCP ---
assert.deepEqual(detectWebMCP({}), { document: false, navigator: false, available: false });
passed++; console.log("ok - detect: empty host → nothing available");
{
  const host = { navigator: { modelContext: { registerTool() {} } } };
  assert.deepEqual(detectWebMCP(host), { document: false, navigator: true, available: true });
  passed++; console.log("ok - detect: navigator-only surface");
}
{
  const host = { document: { modelContext: {} }, navigator: {} };
  assert.deepEqual(detectWebMCP(host), { document: false, navigator: false, available: false });
  passed++; console.log("ok - detect: modelContext without registerTool does not count");
}

// --- registerWebMCPTools: both surfaces, recording mocks ---
function recordingSurface() {
  const defs = new Map();
  return {
    defs,
    async registerTool(def) { defs.set(def.name, def); },
  };
}
{
  const docSurface = recordingSurface();
  const navSurface = recordingSurface();
  const host = {
    document: { modelContext: docSurface },
    navigator: { modelContext: navSurface },
  };
  const status = await registerWebMCPTools(engine, { host, tools: expectedTools });
  ok(status.available === true, "register: available with both surfaces");
  assert.deepEqual(status.toolNames, expectedNames); passed++;
  console.log("ok - register: toolNames match createTools");
  assert.equal(status.surfaces.length, 2); passed++;
  console.log("ok - register: both surfaces reported");
  for (const s of status.surfaces) {
    assert.deepEqual(s.registered, expectedNames);
    assert.deepEqual(s.failed, []);
  }
  passed++; console.log("ok - register: all 6 tools on both surfaces, no failures");

  // Same handler reference as the Prompt API tools — no forked logic.
  for (const surface of [docSurface, navSurface]) {
    for (const t of expectedTools) {
      assert.equal(surface.defs.get(t.name).execute, t.execute);
    }
  }
  passed++; console.log("ok - registered execute() is the SAME function as createTools' handler");

  // Annotations: all read-only; only compare_with_live is open-world.
  for (const surface of [docSurface, navSurface]) {
    for (const t of expectedTools) {
      const ann = surface.defs.get(t.name).annotations;
      assert.equal(ann.readOnlyHint, true);
      assert.equal(ann.openWorldHint, t.name === "compare_with_live");
    }
  }
  passed++; console.log("ok - annotations: readOnlyHint everywhere, openWorldHint only on compare_with_live");

  // Execute through a REGISTERED handler (document surface).
  const wmiOut = JSON.parse(await docSurface.defs.get("lookup_wmi").execute({ wmi: "1HG" }));
  assert.equal(wmiOut.manufacturer_name, "STUB MOTORS"); passed++;
  console.log("ok - execute via registered lookup_wmi returns engine JSON");
  const fullOut = JSON.parse(await docSurface.defs.get("decode_vin_full").execute({ vin: "1HGCM82633A004352" }));
  assert.equal(fullOut.Make, "Stub"); passed++;
  console.log("ok - execute via registered decode_vin_full (async handler) works");
  const benchOut = JSON.parse(await navSurface.defs.get("get_benchmarks").execute({}));
  assert.equal(benchOut.cell_diffs_found, 0); passed++;
  console.log("ok - execute via registered get_benchmarks returns measured facts");
}

// --- registerWebMCPTools: a surface that throws on one tool ---
{
  const host = {
    document: {
      modelContext: {
        registerTool(def) {
          if (def.name === "get_benchmarks") throw new Error("boom");
        },
      },
    },
  };
  const status = await registerWebMCPTools(engine, { host });
  assert.equal(status.available, true); passed++;
  console.log("ok - throwing surface: still available");
  assert.equal(status.surfaces.length, 1); passed++;
  assert.equal(status.surfaces[0].registered.length, 5); passed++;
  assert.deepEqual(status.surfaces[0].failed.map((f) => f.name), ["get_benchmarks"]); passed++;
  console.log("ok - throwing surface: failure isolated to the one tool, other 5 registered");
}

// --- registerWebMCPTools: no surface at all ---
{
  const status = await registerWebMCPTools(engine, { host: {} });
  assert.equal(status.available, false);
  assert.deepEqual(status.surfaces, []);
  passed++; console.log("ok - no surface: available=false, no registrations, no throw");
}

// --- tools.json manifest consistency with the shipped definitions ---
{
  const manifest = JSON.parse(readFileSync(new URL("./tools.json", import.meta.url), "utf8"));
  assert.equal(manifest.name, "io.github.AIKitLLC/nhtsa-rulite"); passed++;
  console.log("ok - manifest: registry name matches server.json");
  assert.deepEqual(manifest.tools.map((t) => t.name), expectedNames); passed++;
  console.log("ok - manifest: tool list == createTools tool list (names + order)");
  for (const mt of manifest.tools) {
    const real = expectedTools.find((t) => t.name === mt.name);
    assert.equal(mt.description, real.description, `description drift on ${mt.name}`);
    assert.deepEqual(mt.inputSchema, real.inputSchema, `inputSchema drift on ${mt.name}`);
    assert.ok(mt.guide?.why && mt.guide?.what && mt.guide?.how, `guide WHY/WHAT/HOW on ${mt.name}`);
    assert.equal(mt.annotations.readOnlyHint, true);
    assert.equal(mt.annotations.openWorldHint, mt.name === "compare_with_live");
  }
  passed++; console.log("ok - manifest: descriptions + inputSchemas identical to shipped tools; guide WHY/WHAT/HOW present");
  const mcp = manifest.agentSurfaces.find((s) => s.kind === "mcp-server");
  assert.ok(mcp && /loader pending/.test(mcp.status) && /rul-sqlite\/issues\/141/.test(mcp.trackingIssue));
  passed++; console.log("ok - manifest: MCP channel states 'catalog ready, loader pending' + #141");
  const webmcp = manifest.agentSurfaces.find((s) => s.kind === "webmcp");
  assert.ok(webmcp && /document\.modelContext/.test(webmcp.detail) && /navigator\.modelContext/.test(webmcp.detail));
  passed++; console.log("ok - manifest: WebMCP surface documents both modelContext variants");
  assert.ok(manifest.links.catalog.includes("catalog.json")); passed++;
  console.log("ok - manifest: links.catalog points at catalog.json");
}

console.log(`\nALL PASS (${passed} assertion groups)`);
