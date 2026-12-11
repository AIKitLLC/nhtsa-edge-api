// prompt-ai.js — Chrome Prompt API (on-device Gemini Nano) layer for the
// rulite × NHTSA VIN decoder demo.
//
// Design rules:
//  1. Progressive enhancement only. The demo decodes VINs with WebAssembly
//     and works 100% without this module. If the Prompt API is missing or
//     reports "unavailable", the AI UI stays hidden/disabled and nothing
//     else changes.
//  2. The model never answers vehicle questions from memory. It gets four
//     tools whose execute() handlers call the same WASM engine the page
//     uses, and it is instructed to say "not in the snapshot" when a tool
//     result lacks the fact.
//  3. The model may only quote the numbers in BENCHMARKS below. They are
//     measured values (see docs/TUTORIAL_VIN_DECODER.md and PR #69/#73),
//     passed to the model as data — it is told never to invent others.
//
// The pure parts (BENCHMARKS, createTools, prompt builders, suggestion
// parsing) have no DOM/browser dependencies and are unit-tested in Node
// against the real WASM engine (test-prompt-tools.mjs). Session handling
// is isolated in createPromptAI() and feature-detects everything.

"use strict";

// ---------------------------------------------------------------------------
// The only numbers the model is allowed to quote. Measured, not marketing.
// ---------------------------------------------------------------------------
export const BENCHMARKS = {
  snapshot_full_bytes: 32964129, // full rulite snapshot, 23 tables incl. the ranges index
  json_assets_bytes: 143330807, // the vPIC JSON assets the snapshot replaces
  snapshot_size_vs_json: "4.5x smaller",
  web_snapshot_bytes: 8851794, // web core snapshot this page loads up front (all tables except patterns)
  wasm_module_bytes: 2083277, // nhtsa_rulite_wasm_bg.wasm (lookups + full decoder)
  patterns_total_bytes: 44534995, // all 25,374 pattern shards — never loaded whole
  patterns_index_bytes: 1522449, // shard index, loaded lazily on the first full decode
  pattern_shard_median_bytes: 1173, // a decode fetches only its VIN's candidate-schema shards
  rows_verified_cell_by_cell: 2421618,
  cell_diffs_found: 0,
  json_assets_regenerated_byte_identical: "5345 of 5345",
  decode_p50_ms_rust_native: 0.53,
  decode_p50_ms_typescript: 2.06,
  web_full_decode_ms_node: "2-92 per VIN (Node, incl. shard merge; the page prints its own measured time per decode)",
  lookup_wmi_microseconds_after_index: "3-4",
  lookup_wmi_microseconds_before_index: 60.3,
  differential_test_vins: 300,
  differential_field_diffs: 0,
  full_field_compare_2026_12_11: {
    vins: 11, fields_per_vin: 155, matched_cells: 1617, differs_cells: 0,
    not_comparable_cells: 88,
    not_comparable_fields: "the 7 private NCSA fields (not in the public dump) + PlantAddress (the live Values endpoints return no such key)",
    source: "docs/FIELD_TRUTH.md",
  },
};

export const SYSTEM_PROMPT = [
  "You are the assistant inside a VIN decoder demo. All vehicle data comes",
  "from the NHTSA vPIC dataset, stored as a compressed rulite snapshot and",
  "queried by a Rust WebAssembly module running locally in this browser tab.",
  "No server is involved in any lookup.",
  "",
  "Rules you must follow:",
  "1. Only state vehicle facts that appear in tool results or in data the",
  "   user pasted into this conversation. Never use your own knowledge",
  "   about cars, manufacturers, or VINs.",
  "2. Only quote performance or size numbers returned by the get_benchmarks",
  "   tool or given to you as measured facts. Never invent, round, or",
  "   estimate numbers.",
  "3. If a tool result does not contain the fact the user asked about, say",
  "   plainly that the local snapshot does not contain it.",
  "4. If asked whether the offline data is correct, call compare_with_live",
  "   and report its field counts exactly. A mismatch may mean the live",
  "   source was updated after the snapshot's dump — say so, and never",
  "   conclude the engine is wrong from a mismatch alone.",
  "5. Be concise and concrete.",
].join("\n");

// ---------------------------------------------------------------------------
// Tools. Shape follows the Prompt API LanguageModelTool dictionary:
// { name, description, inputSchema, execute } where execute() is invoked by
// the user agent and must resolve to a string. The engine is the page's
// WASM decoder, wrapped as { decodeLookups, lookupWmi, modelsForMake },
// each returning the engine's parsed JSON object.
// ---------------------------------------------------------------------------
const MAX_MODELS_IN_TOOL_RESULT = 40;
const MAX_SCHEMAS_IN_TOOL_RESULT = 20;

function asArgs(input) {
  // The UA may pass the arguments object directly or spread; normalize.
  if (Array.isArray(input)) return input[0] ?? {};
  return input ?? {};
}

function shapeWmiResult(d) {
  if (!d || d.error) return d;
  const out = { ...d };
  if (Array.isArray(d.schemas) && d.schemas.length > MAX_SCHEMAS_IN_TOOL_RESULT) {
    out.schemas = d.schemas.slice(0, MAX_SCHEMAS_IN_TOOL_RESULT);
    out.schemas_total = d.schemas.length;
    out.schemas_truncated = true;
  }
  return out;
}

function shapeModelsResult(d) {
  if (!d || d.error) return d;
  if (Array.isArray(d.models) && d.models.length > MAX_MODELS_IN_TOOL_RESULT) {
    return {
      ...d,
      models: d.models.slice(0, MAX_MODELS_IN_TOOL_RESULT).map((m) => m.name ?? m),
      models_truncated: true,
      note: `Showing the first ${MAX_MODELS_IN_TOOL_RESULT} of ${d.model_count} model names; model_count is the full total.`,
    };
  }
  return d;
}

export function createTools(engine) {
  const tools = [
    {
      name: "decode_lookups",
      description:
        "Decode the LOOKUPS for a full 17-character VIN using the local WASM engine: " +
        "manufacturer, vehicle type, makes, model-year descriptor info, check-digit " +
        "exception flag, candidate schema count, and valid characters per position. " +
        "This is NOT the full decode — it does not select the model or the model year. " +
        "For the decoded vehicle (make, model, model year, every attribute) use decode_vin_full.",
      inputSchema: {
        type: "object",
        properties: {
          vin: { type: "string", description: "The 17-character VIN, e.g. 1HGCM82633A004352" },
        },
        required: ["vin"],
      },
      execute: async (input) => {
        const { vin } = asArgs(input);
        return JSON.stringify(engine.decodeLookups(String(vin ?? "").trim().toUpperCase()));
      },
    },
    {
      name: "lookup_wmi",
      description:
        "Look up a 3-character World Manufacturer Identifier (WMI, the first 3 characters " +
        "of a VIN): manufacturer name, vehicle type, makes, and decode schemas. Use this " +
        "when the user asks who makes a WMI or what a WMI means.",
      inputSchema: {
        type: "object",
        properties: {
          wmi: { type: "string", description: "The 3-character WMI, e.g. 1HG or 5YJ" },
        },
        required: ["wmi"],
      },
      execute: async (input) => {
        const { wmi } = asArgs(input);
        return JSON.stringify(shapeWmiResult(engine.lookupWmi(String(wmi ?? "").trim().toUpperCase())));
      },
    },
    {
      name: "models_for_make",
      description:
        "List the models in the snapshot for a vehicle make (brand), e.g. Honda or Tesla. " +
        "Use this when the user asks which models a make has.",
      inputSchema: {
        type: "object",
        properties: {
          make: { type: "string", description: "The make name, e.g. Honda" },
        },
        required: ["make"],
      },
      execute: async (input) => {
        const { make } = asArgs(input);
        return JSON.stringify(shapeModelsResult(engine.modelsForMake(String(make ?? "").trim())));
      },
    },
    {
      name: "get_benchmarks",
      description:
        "Get the measured benchmark and proof numbers for this demo (snapshot sizes, " +
        "decode latency, lookup latency, verification results). These are the ONLY " +
        "numbers you may quote about performance, size, or correctness.",
      inputSchema: { type: "object", properties: {} },
      execute: async () => JSON.stringify(BENCHMARKS),
    },
  ];
  // Only present when the host page provides the full decoder. The
  // complete spVinDecode port in WASM: make, model, model year and
  // every decoded attribute, flat DecodeVinValues shape. The engine
  // lazily fetches only this VIN's pattern shards (kilobytes).
  if (typeof engine.decodeVinFull === "function") {
    tools.push({
      name: "decode_vin_full",
      description:
        "FULL offline decode of a 17-character VIN with the local WASM engine: make, model, " +
        "model year and every decoded attribute (the complete spVinDecode port), in the flat " +
        "DecodeVinValues shape. Use this when the user asks what a VIN decodes to, or asks " +
        "for its model or model year. Fields the public dataset cannot produce (e.g. the " +
        "private NCSA fields) come back empty — say so plainly if asked about them.",
      inputSchema: {
        type: "object",
        properties: {
          vin: { type: "string", description: "The 17-character VIN, e.g. 1HGCM82633A004352" },
        },
        required: ["vin"],
      },
      execute: async (input) => {
        const { vin } = asArgs(input);
        return JSON.stringify(await engine.decodeVinFull(String(vin ?? "").trim().toUpperCase()));
      },
    });
  }
  // Only present when the host page provides a live comparison (it needs
  // network, unlike every other tool). Lets the model verify the offline
  // snapshot against the live source itself instead of just praising it.
  if (typeof engine.compareWithLive === "function") {
    tools.push({
      name: "compare_with_live",
      description:
        "Compare the offline snapshot's FULL decode for a VIN against the LIVE source data " +
        "(NHTSA vPIC API and/or the production API), across EVERY field of the decode. " +
        "Returns per-field status: match, mismatch (both values shown), or not_comparable " +
        "with the specific reason for that field (e.g. private NCSA data that is not in the " +
        "public dump), plus timings. Requires network. When reporting a " +
        "mismatch, state that the live source may have been updated after the snapshot's 2026_11 " +
        "dump — never conclude the engine is wrong from a mismatch alone.",
      inputSchema: {
        type: "object",
        properties: {
          vin: { type: "string", description: "The 17-character VIN to verify against live data" },
        },
        required: ["vin"],
      },
      execute: async (input) => {
        const { vin } = asArgs(input);
        return JSON.stringify(await engine.compareWithLive(String(vin ?? "").trim().toUpperCase()));
      },
    });
  }
  return tools;
}

export async function executeToolByName(tools, name, args) {
  const tool = tools.find((t) => t.name === name);
  if (!tool) return JSON.stringify({ error: `unknown tool: ${name}` });
  try {
    return await tool.execute(args ?? {});
  } catch (e) {
    return JSON.stringify({ error: String(e && e.message ? e.message : e) });
  }
}

// ---------------------------------------------------------------------------
// Prompt builders (grounded: facts in, facts out).
// ---------------------------------------------------------------------------
export function buildExplainPrompt(decodeResult) {
  return [
    "Explain the VIN decode result below to a car enthusiast in 3-5 sentences.",
    "Then add one short paragraph starting with \"Why this is remarkable:\" that",
    "explains what is technically notable about HOW this decode was produced,",
    "using only the measured facts below (a compressed snapshot replacing a",
    "much larger JSON dataset, microsecond lookups, everything computed",
    "locally in the browser tab with no API call, and the verification proof).",
    "",
    "DECODE RESULT (the only vehicle facts you may use):",
    JSON.stringify(decodeResult),
    "",
    "MEASURED FACTS (the only numbers you may quote; do not invent others):",
    JSON.stringify(BENCHMARKS, null, 1),
  ].join("\n");
}

export const SUGGESTION_SCHEMA = {
  type: "object",
  properties: {
    suggestions: {
      type: "array",
      maxItems: 3,
      items: {
        type: "object",
        properties: {
          label: { type: "string", description: "Short button text for the suggestion" },
          action: {
            type: "string",
            enum: ["decode_vin", "lookup_wmi", "list_models"],
            description: "Which demo action the button runs",
          },
          argument: {
            type: "string",
            description: "A VIN for decode_vin, a 3-character WMI for lookup_wmi, or a make name for list_models",
          },
        },
        required: ["label", "action", "argument"],
      },
    },
  },
  required: ["suggestions"],
};

export function buildSuggestionPrompt(decodeResult) {
  return [
    "The user just decoded this VIN with the local engine:",
    JSON.stringify(decodeResult),
    "",
    "Propose up to 3 next actions the user can run in this demo, as JSON",
    "matching the provided schema. Prefer: list_models with the decoded",
    "vehicle's make, lookup_wmi with the decoded WMI, and decode_vin with a",
    "different example VIN of a contrasting vehicle type. Labels must be",
    "short (under 40 characters).",
  ].join("\n");
}

const SUGGESTION_ACTIONS = new Set(["decode_vin", "lookup_wmi", "list_models"]);

export function parseSuggestions(text) {
  if (typeof text !== "string") return [];
  const start = text.indexOf("{");
  const end = text.lastIndexOf("}");
  if (start < 0 || end <= start) return [];
  let parsed;
  try {
    parsed = JSON.parse(text.slice(start, end + 1));
  } catch {
    return [];
  }
  const list = Array.isArray(parsed?.suggestions) ? parsed.suggestions : [];
  return list
    .filter(
      (s) =>
        s && typeof s.label === "string" && s.label.trim() &&
        SUGGESTION_ACTIONS.has(s.action) &&
        typeof s.argument === "string" && s.argument.trim()
    )
    .slice(0, 3)
    .map((s) => ({ label: s.label.trim(), action: s.action, argument: s.argument.trim() }));
}

// Static chips used when the on-device model is unavailable or not yet
// enabled. They run the exact same demo actions as model suggestions.
export const FALLBACK_SUGGESTIONS = [
  { label: "Try a Tesla VIN", action: "decode_vin", argument: "5YJ3E1EA7KF317000" },
  { label: "List Honda models", action: "list_models", argument: "Honda" },
  { label: "Look up WMI 1HG", action: "lookup_wmi", argument: "1HG" },
];

// ---------------------------------------------------------------------------
// Realtime comparison against the live source data. The offline snapshot is
// a frozen dump (vPICList_lite_2026_11); the live APIs are NHTSA's current
// data. A mismatch is NOT automatically an engine bug: NHTSA may have
// updated the source after the dump was taken. Statuses are therefore
// match / mismatch (cause undecided, labelled as such) / not_comparable
// (with the specific per-field reason — see docs/FIELD_TRUTH.md for the
// full per-field truth table).
// ---------------------------------------------------------------------------
export function normalizeCompareValue(v) {
  if (v === null || v === undefined) return "";
  return String(v).toUpperCase().replace(/[^A-Z0-9]+/g, " ").trim().replace(/\s+/g, " ");
}

// Pull the flat field record out of a live payload. Handles both
// shapes: the official vPIC DecodeVinValuesExtended row (all 154
// keys, PascalCase element codes) and this project's production API
// at data.ai-kit.net, whose `.data.attributes` map uses the same
// element codes. The full-field diff below consumes this record.
export function extractLiveFields(sourceName, payload) {
  if (sourceName === "vpic") {
    return payload?.Results?.[0] ?? {};
  }
  return payload?.data?.attributes ?? {};
}

const MISMATCH_NOTE =
  "Differs. The live source may have been updated by NHTSA after the 2026_11 dump in the snapshot, " +
  "or this is a data discrepancy — do not conclude an engine error without further checks.";

// The 7 private NCSA fields: their values are NHTSA-internal mapping
// data, absent from the public vPIC dump, so NO offline decoder can
// produce them. Plain DecodeVinValues returns them empty, exactly
// like the offline decoder (verified over 11 VINs, 2026-12-11 —
// plain vs Extended differ only in these fields). See
// docs/FIELD_TRUTH.md §2.
export const NCSA_FIELDS = [
  "NCSABodyType", "NCSAMake", "NCSAModel", "NCSANote",
  "NCSAMappingException", "NCSAMapExcApprovedOn", "NCSAMapExcApprovedBy",
];
export const NCSA_NOTE =
  "Not comparable: private NCSA mapping data — not in the public vPIC dump, so no offline " +
  "decoder can produce it. The plain DecodeVinValues endpoint returns this field empty, " +
  "exactly like the offline decoder.";
const NO_LIVE_KEY_NOTE =
  "Not comparable: the live Values endpoints do not return this field at all; the offline " +
  "decoder does produce it when a pattern sets it, so there is no live counterpart to diff.";
const NO_OFFLINE_KEY_NOTE =
  "Not comparable: the offline decoder does not produce this field.";
const PATTERNLESS_NOTE =
  "This VIN's WMI has no pattern rows in the public dump (the offline decode reports error 8, " +
  "'no detailed data available'), while the live service resolves this field from data outside " +
  "the published pattern tables — a known coverage class (docs/FIELD_TRUTH.md §4). ";

// Full-field diff: offline decode_values (flat DecodeVinValues
// shape) vs a live flat record. EVERY key of either side appears,
// with one of three statuses — match / mismatch (labelled DIFFERS
// in the UI, both values shown) / not_comparable (with the specific
// reason for that field, never a generic label).
export function diffFullFields(offline, live) {
  const keys = [...new Set([...Object.keys(offline ?? {}), ...Object.keys(live ?? {})])].sort();
  const patternless = String(offline?.ErrorCode ?? "").split(",").map((s) => s.trim()).includes("8");
  return keys.map((field) => {
    const off = offline?.[field];
    const lv = live?.[field];
    if (NCSA_FIELDS.includes(field)) {
      return { field, offline: off ?? null, live: lv ?? null, status: "not_comparable", note: NCSA_NOTE };
    }
    if (lv === undefined) {
      return { field, offline: off ?? null, live: null, status: "not_comparable", note: NO_LIVE_KEY_NOTE };
    }
    if (off === undefined) {
      return { field, offline: null, live: lv, status: "not_comparable", note: NO_OFFLINE_KEY_NOTE };
    }
    const o = String(off ?? ""), l = String(lv ?? "");
    if (o === l) {
      return { field, offline: off, live: lv, status: "match", bothEmpty: o === "", note: "" };
    }
    if (normalizeCompareValue(o) === normalizeCompareValue(l)) {
      return { field, offline: off, live: lv, status: "match", note: "Same value; differs only in case/punctuation." };
    }
    let note = MISMATCH_NOTE;
    if (patternless) note = PATTERNLESS_NOTE + MISMATCH_NOTE;
    else if (o === "") note = "Offline decoder produced no value; live has one. " + MISMATCH_NOTE;
    else if (l === "") note = "Live source returned no value; offline has one. " + MISMATCH_NOTE;
    return { field, offline: off, live: lv, status: "mismatch", note };
  });
}

// Legacy 5-field diff over decode_lookups output (kept for the
// examples/tests that use it; the demo's compare panel uses
// diffFullFields over the full decode).
export function diffVinFields(offline, live) {
  const wmi = offline?.wmi ?? {};
  const fields = [];
  const cmp = (field, offlineVal, liveVal, note) => {
    if (offlineVal === null || offlineVal === undefined || offlineVal === "") {
      fields.push({ field, offline: offlineVal ?? null, live: liveVal ?? null, status: "not_comparable", note });
    } else if (liveVal === null || liveVal === undefined || liveVal === "") {
      fields.push({ field, offline: offlineVal, live: null, status: "not_comparable", note: "Live source returned no value for this field." });
    } else {
      const match = normalizeCompareValue(offlineVal) === normalizeCompareValue(liveVal);
      fields.push({ field, offline: offlineVal, live: liveVal, status: match ? "match" : "mismatch", note: match ? "" : MISMATCH_NOTE });
    }
  };
  cmp("manufacturer", wmi.manufacturer_name ?? null, live.Manufacturer ?? live.manufacturer);
  const liveMake = live.Make ?? live.make;
  const liveMakeNorm = normalizeCompareValue(liveMake);
  const makeHit = (wmi.makes ?? []).some((m) => normalizeCompareValue(m.name) === liveMakeNorm);
  fields.push({
    field: "make",
    offline: (wmi.makes ?? []).map((m) => m.name).join(", ") || null,
    live: liveMake ?? null,
    status: liveMake ? (makeHit ? "match" : "mismatch") : "not_comparable",
    note: liveMake && !makeHit ? MISMATCH_NOTE : "",
  });
  cmp("vehicle_type", wmi.vehicle_type_name ?? null, live.VehicleType ?? live.vehicleType);
  cmp("model_year", offline?.model_year_from_descriptor ?? null, live.ModelYear ?? live.modelYear,
    "Not comparable in the lookups-only view: use the full decode (decode_vin_full) for the model year.");
  fields.push({
    field: "model", offline: null, live: live.Model ?? live.model ?? null, status: "not_comparable",
    note: "Not comparable in the lookups-only view: model selection is part of the full decode (decode_vin_full).",
  });
  return fields;
}

export function summarizeDiff(fields) {
  const s = { matched: 0, mismatched: 0, notComparable: 0, comparable: 0 };
  for (const f of fields) {
    if (f.status === "match") s.matched++;
    else if (f.status === "mismatch") s.mismatched++;
    else s.notComparable++;
  }
  s.comparable = s.matched + s.mismatched;
  return s;
}

// ---------------------------------------------------------------------------
// Grounded fallback for browsers where session tools are not supported:
// pre-run the engine locally for facts the question visibly asks about,
// then hand the model those results as its only source.
// ---------------------------------------------------------------------------
export function prefetchForQuestion(engine, question) {
  const q = String(question ?? "");
  const facts = [];
  const vinMatch = q.toUpperCase().match(/\b[A-HJ-NPR-Z0-9]{17}\b/);
  if (vinMatch) {
    try {
      facts.push({ tool: "decode_lookups", args: { vin: vinMatch[0] }, result: engine.decodeLookups(vinMatch[0]) });
    } catch { /* engine errors surface as "no facts" below */ }
  }
  const wmiMatch = q.toUpperCase().match(/\bWMI\s+([A-HJ-NPR-Z0-9]{3})\b/);
  if (wmiMatch) {
    try {
      facts.push({ tool: "lookup_wmi", args: { wmi: wmiMatch[1] }, result: shapeWmiResult(engine.lookupWmi(wmiMatch[1])) });
    } catch { /* ignore */ }
  }
  const makeMatch = q.match(/\bmodels?\s+(?:of|for)\s+([A-Za-z][A-Za-z -]{1,30})/i) ||
    q.match(/\bmodels?\s+does\s+([A-Za-z]+)\s+make\b/i) ||
    q.match(/\b([A-Za-z][A-Za-z -]{1,30})\s+models?\b/i);
  if (makeMatch) {
    try {
      facts.push({ tool: "models_for_make", args: { make: makeMatch[1].trim() }, result: shapeModelsResult(engine.modelsForMake(makeMatch[1].trim())) });
    } catch { /* ignore */ }
  }
  if (/\b(benchmark|fast|speed|latency|size|proof|verified|diff)\b/i.test(q)) {
    facts.push({ tool: "get_benchmarks", args: {}, result: BENCHMARKS });
  }
  return facts;
}

export function buildGroundedQuestionPrompt(question, facts) {
  return [
    "Answer the user's question using ONLY the tool results below, which were",
    "just produced by the local WASM engine. If the results do not contain",
    "the answer, say plainly that the local snapshot does not contain it and",
    "suggest the user run a decode, a WMI lookup, or a make search instead.",
    "",
    "TOOL RESULTS:",
    JSON.stringify(facts, null, 1),
    "",
    "MEASURED FACTS (the only numbers you may quote):",
    JSON.stringify(BENCHMARKS, null, 1),
    "",
    `QUESTION: ${question}`,
  ].join("\n");
}

// ---------------------------------------------------------------------------
// Availability detection. Never throws; absent APIs report present:false.
// ---------------------------------------------------------------------------
async function probeAvailability(ctor) {
  if (typeof ctor !== "function" || typeof ctor.availability !== "function") {
    return { present: false, availability: null };
  }
  try {
    return { present: true, availability: await ctor.availability() };
  } catch {
    return { present: true, availability: null };
  }
}

export async function detectBuiltInAI() {
  const g = globalThis;
  const [prompt, summarizer, languageDetector] = await Promise.all([
    probeAvailability(g.LanguageModel),
    probeAvailability(g.Summarizer),
    probeAvailability(g.LanguageDetector),
  ]);
  return { prompt, summarizer, languageDetector };
}

// ---------------------------------------------------------------------------
// Session factory + high-level API. Browser-only; every entry point
// feature-detects and fails with a plain Error the UI can show.
// ---------------------------------------------------------------------------
export async function promptStructured(session, text, schema) {
  try {
    return await session.prompt(text, { responseConstraint: schema });
  } catch {
    try {
      return await session.prompt(text, { responseFormat: schema });
    } catch {
      return await session.prompt(text);
    }
  }
}

function extractToolCalls(result) {
  const calls = [];
  const walk = (node) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach(walk);
    if (node.type === "tool-call" || node.type === "toolCall") {
      const name = node.name ?? node.toolName;
      const args = node.arguments ?? node.input ?? node.args ?? {};
      if (name) calls.push({ name, args: typeof args === "string" ? safeParse(args) : args });
    }
    Object.values(node).forEach(walk);
  };
  walk(result);
  return calls;
}

function safeParse(s) {
  try { return JSON.parse(s); } catch { return {}; }
}

export function createPromptAI(engine) {
  const tools = createTools(engine);
  let session = null;
  let toolsMode = false;

  async function newSession(withTools, onProgress) {
    const LM = globalThis.LanguageModel;
    if (typeof LM !== "function") {
      throw new Error("The Prompt API (LanguageModel) is not available in this browser.");
    }
    const options = {
      initialPrompts: [{ role: "system", content: SYSTEM_PROMPT }],
      expectedInputs: [{ type: "text" }],
      expectedOutputs: [{ type: "text" }],
    };
    if (withTools) options.tools = tools;
    if (onProgress) {
      options.monitor = (m) => {
        m.addEventListener("downloadprogress", (e) => onProgress(e.loaded));
      };
    }
    return LM.create(options);
  }

  return {
    tools,
    get sessionReady() { return session !== null; },
    get toolsMode() { return toolsMode; },
    detect: detectBuiltInAI,

    // Must be called from a user gesture: session creation is what starts
    // the Gemini Nano download when availability is "downloadable".
    async enable(onProgress) {
      try {
        session = await newSession(true, onProgress);
        toolsMode = true;
      } catch {
        session = await newSession(false, onProgress);
        toolsMode = false;
      }
      return { toolsMode };
    },

    async explain(decodeResult) {
      if (!session) throw new Error("On-device AI is not enabled yet.");
      return session.prompt(buildExplainPrompt(decodeResult));
    },

    async suggest(decodeResult) {
      if (!session) throw new Error("On-device AI is not enabled yet.");
      const text = await promptStructured(session, buildSuggestionPrompt(decodeResult), SUGGESTION_SCHEMA);
      return parseSuggestions(text);
    },

    async ask(question) {
      if (!session) throw new Error("On-device AI is not enabled yet.");
      if (toolsMode) {
        const result = await session.prompt(String(question));
        if (typeof result === "string") return result;
        // Open-loop builds: the model returns tool-call requests instead of
        // executing them. Run them through the same handlers and follow up.
        const calls = extractToolCalls(result);
        if (calls.length) {
          const results = [];
          for (const c of calls) {
            results.push({ tool: c.name, result: safeParse(await executeToolByName(tools, c.name, c.args)) });
          }
          const followUp = await session.prompt(buildGroundedQuestionPrompt(question, results));
          return typeof followUp === "string" ? followUp : JSON.stringify(followUp);
        }
        return JSON.stringify(result);
      }
      const facts = prefetchForQuestion(engine, question);
      return session.prompt(buildGroundedQuestionPrompt(question, facts));
    },
  };
}
