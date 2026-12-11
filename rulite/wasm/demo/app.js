// VIN decoder demo: loads the rulite web snapshot (static files,
// same origin) into a Rust WASM module and answers lookups locally.
// No API calls anywhere in this file — fetches are static assets only.
import init, { VinDecoder } from "./pkg/nhtsa_rulite_wasm.js";
import {
  createPromptAI, FALLBACK_SUGGESTIONS,
  extractLiveFields, diffFullFields, summarizeDiff,
} from "./prompt-ai.js";
import { createPersistence, manifestVersion } from "./persist.js";
import { registerWebMCPTools } from "./webmcp.js";

const $ = (id) => document.getElementById(id);
const status = $("status"), prog = $("prog"), loaded = $("loaded");

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

let decoder = null;
let lastDecode = null; // parsed result of the most recent VIN decode (for the AI layer)
let lastFullDecode = null; // flat decode_values of the most recent VIN (full decode)

// ---------------------------------------------------------------------------
// Optional on-device persistence (opt-in, OFF by default). When the user
// ticks the checkbox, the snapshot + WASM are saved in Cache Storage
// (IndexedDB fallback) under a MANIFEST-versioned cache name; later
// visits read cache-first. localStorage holds only the opt-in flag.
// See persist.js for the mechanism and its versioning rules.
// ---------------------------------------------------------------------------
const persist = createPersistence();
let assetTotal = 0, assetFromCache = 0;
let forceNetwork = false; // true for one boot when the saved copy is stale

async function assetBytes(url) {
  assetTotal++;
  if (forceNetwork) {
    const r = await fetch(url);
    if (!r.ok) throw new Error(`fetch failed (${r.status}): ${url}`);
    return new Uint8Array(await r.arrayBuffer());
  }
  const { bytes, fromCache } = await persist.fetchBytes(url);
  if (fromCache) assetFromCache++;
  return bytes;
}

async function boot() {
  const bootT0 = performance.now();
  // If a saved copy exists, peek at the live MANIFEST first (2.5 KB): a
  // different version means a new monthly snapshot was published, so this
  // one load goes to the network and the saved copy is replaced after.
  let manifest = null;
  let staleSave = false;
  const flag = persist.readFlag();
  if (persist.isEnabled() && flag) {
    let fresh = null;
    try {
      const r = await fetch("./snapshot/core/MANIFEST", { cache: "no-store" });
      if (r.ok) fresh = new Uint8Array(await r.arrayBuffer());
    } catch { /* offline: fall back to the saved copy below */ }
    if (fresh && manifestVersion(fresh) !== flag.version) {
      staleSave = true;
      forceNetwork = true;
      manifest = fresh;
    } else if (fresh) {
      manifest = fresh;
    }
  }
  const wasmBytes = await assetBytes("./pkg/nhtsa_rulite_wasm_bg.wasm");
  await init({ module_or_path: wasmBytes });
  decoder = new VinDecoder();
  if (!manifest) manifest = await assetBytes("./snapshot/core/MANIFEST");
  decoder.add_file("MANIFEST", manifest);
  const list = JSON.parse(new TextDecoder().decode(await assetBytes("./snapshot/files.json")));
  const coreFiles = list.coreFiles ?? list.files; // web snapshot v2 (v1 fallback)
  let done = 0, bytes = 0, assetUrls, fileCount;
  if (list.coreBin && list.coreIndex) {
    // Packed core: ONE fetch for the whole core plus its index, then
    // slice each bucket out of the in-memory buffer before add_file —
    // the WASM API is unchanged. Selected purely by files.json, so the
    // bucketed layout below stays available as the fallback / A-B path.
    const idxBuf = await assetBytes("./snapshot/" + list.coreIndex);
    const binBuf = await assetBytes("./snapshot/" + list.coreBin);
    let p = 0;
    while (p < idxBuf.length) {
      const nl = idxBuf[p]; p += 1;
      const name = new TextDecoder().decode(idxBuf.subarray(p, p + nl)); p += nl;
      const dv = new DataView(idxBuf.buffer, idxBuf.byteOffset + p);
      const off = Number(dv.getBigUint64(0, true));
      const len = dv.getUint32(8, true);
      p += 12;
      bytes += len;
      if (name !== "MANIFEST") decoder.add_file(name, binBuf.subarray(off, off + len));
      prog.value = Math.round((++done / coreFiles.length) * 100);
      status.textContent = "Loading snapshot (packed core)…";
    }
    assetUrls = ["./pkg/nhtsa_rulite_wasm_bg.wasm", "./snapshot/files.json",
      "./snapshot/core/MANIFEST", "./snapshot/" + list.coreIndex, "./snapshot/" + list.coreBin];
    fileCount = assetUrls.length;
  } else {
    for (const name of coreFiles) {
      const buf = await assetBytes("./snapshot/core/" + name);
      decoder.add_file(name, buf);
      bytes += buf.length;
      prog.value = Math.round((++done / coreFiles.length) * 100);
      status.textContent = `Loading snapshot files… ${done}/${coreFiles.length}`;
    }
    assetUrls = ["./pkg/nhtsa_rulite_wasm_bg.wasm", "./snapshot/files.json",
      ...coreFiles.map((f) => "./snapshot/core/" + f)];
    fileCount = coreFiles.length + 1;
  }
  const counts = JSON.parse(decoder.open());
  initAI();
  initPersistUI(assetUrls, manifest);
  if (staleSave) refreshSavedCopy(assetUrls, manifest);
  const total = Object.values(counts.rows_by_table_id).reduce((a, b) => a + b, 0);
  const bootMs = Math.round(performance.now() - bootT0);
  status.textContent = "Snapshot loaded — lookups and the full decode now run 100% locally in this page.";
  loaded.textContent =
    `${fileCount} static files, ${(bytes + manifest.length).toLocaleString()} bytes, ` +
    `${total.toLocaleString()} rows across ${Object.keys(counts.rows_by_table_id).length} tables. ` +
    `Loaded in ${bootMs.toLocaleString()} ms` +
    (assetFromCache ? ` — ${assetFromCache}/${assetTotal} files served from the copy saved on this device` : "") +
    `. No API was called: every response below is computed by the WASM module in your browser. ` +
    `The pattern table (44.5 MB across 25,374 per-schema shards) is NOT loaded: a full decode ` +
    `fetches only the shards of the VIN's own schemas (kilobytes) over HTTP Range.`;
  runVin();
}

// Replace a stale saved copy with the snapshot that was just loaded.
async function refreshSavedCopy(assetUrls, manifest) {
  try {
    const info = await persist.save({
      manifestBytes: manifest, manifestUrl: "./snapshot/core/MANIFEST", urls: assetUrls,
    });
    const el = $("persist-status");
    if (el) el.innerHTML = `<span class="ok">Saved copy updated</span> to the newly published snapshot ` +
      `(version ${esc(info.version)}, ${info.fileCount} files, saved ${new Date().toLocaleDateString()}).`;
    const clearBtn = $("persist-clear");
    if (clearBtn) clearBtn.hidden = false;
  } catch { /* keep the old state text; the toggle handler reports errors too */ }
}

async function initPersistUI(assetUrls, manifest) {
  const toggle = $("persist-toggle"), stat = $("persist-status"), clearBtn = $("persist-clear");
  if (!toggle || !stat) return;
  const fmtBytes = (n) => n == null ? "" : `${Number(n).toLocaleString()} bytes`;
  async function render(note) {
    if (!persist.backend) {
      toggle.disabled = true;
      toggle.checked = false;
      stat.innerHTML = `<span class="bad">On-device saving is not available in this browser</span> ` +
        `(no Cache Storage or IndexedDB — e.g. some private-browsing modes). The option is disabled; ` +
        `the demo still works, it just downloads on every visit.`;
      clearBtn.hidden = true;
      return;
    }
    const info = await persist.savedInfo();
    toggle.checked = persist.isEnabled();
    clearBtn.hidden = !info;
    if (note) { stat.innerHTML = note; return; }
    if (info && persist.isEnabled()) {
      let usage = "";
      try {
        const est = await navigator.storage.estimate();
        if (est && typeof est.usage === "number") usage = ` · this origin uses ~${fmtBytes(est.usage)} of storage`;
      } catch { /* estimate is optional */ }
      stat.innerHTML = `<span class="ok">Saved on this device</span> (${esc(info.backend === "idb" ? "IndexedDB" : "Cache Storage")}, ` +
        `cache <code>${esc(info.cacheName)}</code>) — ${info.fileCount} files, saved ${new Date(info.savedAt).toLocaleDateString()}${usage}. ` +
        `Next visits load from the saved copy first; if a new monthly snapshot is published, the saved copy is replaced automatically.`;
    } else {
      stat.textContent = "On-device saving is off: every visit downloads the ~8.9 MB core snapshot + WASM again " +
        "(pattern shards are fetched per VIN, in kilobytes, and are not part of the saved copy). " +
        "Tick the box to keep a copy in this browser (Cache Storage; localStorage stores only this choice, never data).";
    }
  }
  await render();
  toggle.addEventListener("change", async () => {
    if (toggle.checked) {
      toggle.disabled = true;
      try {
        const info = await persist.save({
          manifestBytes: manifest, manifestUrl: "./snapshot/core/MANIFEST", urls: assetUrls,
          onProgress: (d, t) => { stat.textContent = `Saving the snapshot on this device… ${d}/${t} files`; },
        });
        await render(`<span class="ok">Saved on this device</span> — ${info.fileCount} files, ${fmtBytes(info.totalBytes)} ` +
          `(cache <code>${esc(info.cacheName)}</code>). Future visits will load from this copy first.`);
      } catch (e) {
        toggle.checked = false;
        await render(`<span class="bad">Could not save on this device: ${esc(e.message || e)}</span> ` +
          `The demo is unaffected — it just downloads on every visit.`);
      } finally {
        toggle.disabled = false;
      }
    } else {
      await persist.removeSaved();
      await render();
    }
  });
  clearBtn.addEventListener("click", async () => {
    await persist.removeSaved();
    toggle.checked = false;
    await render();
  });
}

function timed(fn) {
  const t0 = performance.now();
  const out = fn();
  return [out, (performance.now() - t0).toFixed(2)];
}

// ---------------------------------------------------------------------------
// Full decode (the complete spVinDecode port in WASM). The pattern
// table is sharded per decode schema in snapshot/patterns.bin
// (44.5 MB total, 25,374 shards); the browser fetches ONLY the
// shards of the VIN's own candidate schemas — the decoder's own
// plan, median shard 1,173 bytes — via HTTP Range requests, and
// the WASM merges them in memory. The 1.5 MB shard index loads
// lazily on the first full decode. Shards stay staged for the
// session, so a second VIN of the same WMI fetches nothing.
// ---------------------------------------------------------------------------
let patternsIndexReady = false;

async function ensurePatternsIndex() {
  if (patternsIndexReady) return;
  const buf = await assetBytes("./snapshot/patterns_index.bin");
  decoder.add_patterns_index(buf);
  patternsIndexReady = true;
}

async function fetchShardRange(start, len) {
  const url = "./snapshot/patterns.bin";
  const r = await fetch(url, { headers: { Range: `bytes=${start}-${start + len - 1}` } });
  if (r.status === 206) return new Uint8Array(await r.arrayBuffer());
  if (r.ok) {
    // Server ignored the Range header: slice the shard out locally.
    const all = new Uint8Array(await r.arrayBuffer());
    return all.subarray(start, start + len);
  }
  throw new Error(`shard fetch failed (${r.status})`);
}

async function ensureFullDecode(vin) {
  await ensurePatternsIndex();
  const plan = JSON.parse(decoder.plan_shards(vin, Date.now()));
  const missing = (plan.needed ?? []).filter((n) => !n.staged);
  let bytes = 0;
  for (const need of missing) {
    const buf = await fetchShardRange(need.start, need.len);
    decoder.add_shard(need.schema_id, buf);
    bytes += need.len;
  }
  return {
    planned: (plan.needed ?? []).length,
    fetched: missing.length,
    fetchedBytes: bytes,
    wmiSchemaCount: plan.wmi_schema_count ?? 0,
  };
}

async function fullDecodeValues(vin) {
  const info = await ensureFullDecode(vin);
  const [raw, ms] = timed(() => decoder.decode_values(vin, Date.now()));
  const values = JSON.parse(raw);
  if (values.error) throw new Error(values.error);
  return { values, ms: Number(ms), ...info };
}

function runVin(vinValue) {
  if (!decoder) return;
  if (vinValue !== undefined) $("vin").value = vinValue;
  const vin = $("vin").value.trim().toUpperCase();
  const [raw, ms] = timed(() => decoder.decode_lookups(vin));
  const d = JSON.parse(raw);
  lastDecode = d;
  refreshSuggestions();
  const w = d.wmi || {};
  let html = `<p class="sub">computed locally in ${ms} ms · descriptor <code>${esc(d.descriptor)}</code> · ` +
    `check-digit exception: <b>${d.check_digit_exception}</b> · candidate schemas: <b>${d.candidate_schema_ids.length}</b></p>`;
  if (w.manufacturer_name) {
    html += `<table>
      <tr><th>WMI</th><td>${esc(w.wmi)}</td></tr>
      <tr><th>Manufacturer</th><td>${esc(w.manufacturer_name)}</td></tr>
      <tr><th>Vehicle type</th><td>${esc(w.vehicle_type_name)}</td></tr>
      <tr><th>Makes</th><td>${w.makes.map((m) => esc(m.name)).join(", ")}</td></tr>
      <tr><th>Model year (descriptor exception table)</th><td>${d.model_year_from_descriptor ?? "— (not an exception case; the year comes from the full pattern decode below)"}</td></tr>
    </table>`;
  } else {
    html += `<p class="bad">WMI not found in snapshot.</p>`;
  }
  if (d.valid_chars.length) {
    html += `<h3>Valid characters for model year ${esc(d.model_year_from_descriptor)}</h3><table>
      <tr><th>Pos</th><th>Allowed</th><th>Actual</th><th>Fits</th></tr>` +
      d.valid_chars.map((v) =>
        `<tr><td>${v.pos}</td><td><code>${esc(v.allowed)}</code></td><td>${esc(v.actual)}</td>` +
        `<td class="${v.ok ? "ok" : "bad"}">${v.ok ? "yes" : "no"}</td></tr>`).join("") +
      `</table>`;
  }
  html += `<details><summary>Raw JSON (lookups)</summary><pre>${esc(JSON.stringify(d, null, 1))}</pre></details>`;
  html += `<div id="full-out"><p class="sub">Running the full decode (fetching this VIN's pattern shards)…</p></div>`;
  $("vin-out").innerHTML = html;
  renderFullDecode(vin);
}

// The full decode panel: every non-empty field of the flat
// DecodeVinValues shape, produced by the same Rust decoder as the
// CLI — including Model and Model Year, which the lookups layer
// cannot select. Fields the public dataset cannot produce (the
// private NCSA fields) stay empty by construction; the compare
// panel below names that reason per field, and docs/FIELD_TRUTH.md
// carries the per-field truth table.
async function renderFullDecode(vin) {
  const box = $("full-out");
  if (!box) return;
  try {
    const { values, ms, fetched, fetchedBytes } = await fullDecodeValues(vin);
    lastFullDecode = values;
    const rows = Object.entries(values)
      .filter(([k, v]) => v !== "" && k !== "VIN")
      .map(([k, v]) => `<tr><th>${esc(k)}</th><td>${esc(v)}</td></tr>`)
      .join("");
    box.innerHTML =
      `<h3>Full decode — offline, in this page</h3>` +
      `<p class="sub">decoded locally in ${ms} ms · pattern shards fetched for this VIN: ` +
      `${fetched} (${fetchedBytes.toLocaleString()} bytes, HTTP Range) · ` +
      `make <b>${esc(values.Make || "—")}</b> · model <b>${esc(values.Model || "—")}</b> · ` +
      `model year <b>${esc(values.ModelYear || "—")}</b></p>` +
      `<table>${rows}</table>` +
      `<details><summary>Raw JSON (full decode, DecodeVinValues shape)</summary><pre>${esc(JSON.stringify(values, null, 1))}</pre></details>`;
  } catch (e) {
    box.innerHTML = `<p class="bad">Full decode failed: ${esc(e.message || e)}</p>`;
  }
}

function runWmi(wmiValue) {
  if (!decoder) return;
  if (wmiValue !== undefined) $("wmi").value = wmiValue;
  const [raw, ms] = timed(() => decoder.lookup_wmi($("wmi").value.trim()));
  const d = JSON.parse(raw);
  $("lookup-out").innerHTML = d.error
    ? `<p class="bad">${esc(d.error)}</p>`
    : `<p class="sub">computed locally in ${ms} ms</p>
       <p><b>${esc(d.manufacturer_name)}</b> — ${esc(d.vehicle_type_name)} ·
       makes: ${d.makes.map((m) => esc(m.name)).join(", ")} · ${d.schemas.length} decode schemas</p>
       <details><summary>Raw JSON</summary><pre>${esc(JSON.stringify(d, null, 1))}</pre></details>`;
}

function runMake(makeValue) {
  if (!decoder) return;
  if (makeValue !== undefined) $("make").value = makeValue;
  const [raw, ms] = timed(() => decoder.models_for_make($("make").value.trim()));
  const d = JSON.parse(raw);
  $("lookup-out").innerHTML = d.error
    ? `<p class="bad">${esc(d.error)}</p>`
    : `<p class="sub">computed locally in ${ms} ms</p>
       <p><b>${esc(d.make)}</b> (id ${esc(d.make_id)}): ${d.model_count} models</p>
       <p>${d.models.map((m) => esc(m.name)).join(" · ")}</p>`;
}

// ---------------------------------------------------------------------------
// On-device AI layer (Chrome Prompt API). Fully optional: any failure here
// must never affect the decoder above, so everything is wrapped defensively.
// ---------------------------------------------------------------------------
let ai = null;

function runSuggestion(s) {
  if (s.action === "decode_vin") runVin(s.argument);
  else if (s.action === "lookup_wmi") runWmi(s.argument);
  else if (s.action === "list_models") runMake(s.argument);
}

function renderChips(list) {
  const box = $("ai-chips");
  if (!box) return;
  box.innerHTML = "";
  for (const s of list) {
    const b = document.createElement("button");
    b.className = "chip";
    b.textContent = s.label;
    b.addEventListener("click", () => runSuggestion(s));
    box.appendChild(b);
  }
}

async function refreshSuggestions() {
  // Called after every decode. With a live AI session the model proposes
  // the chips; otherwise the static fallback chips stay in place.
  if (!ai || !ai.sessionReady || !lastDecode) return;
  try {
    const list = await ai.suggest(lastDecode);
    if (list.length) renderChips(list);
  } catch { /* keep whatever chips are already shown */ }
}

async function initAI() {
  try {
    const engine = {
      decodeLookups: (vin) => JSON.parse(decoder.decode_lookups(vin)),
      decodeVinFull: async (vin) => (await fullDecodeValues(vin)).values,
      lookupWmi: (wmi) => JSON.parse(decoder.lookup_wmi(wmi)),
      modelsForMake: (make) => JSON.parse(decoder.models_for_make(make)),
      compareWithLive, // adds the compare_with_live tool (needs network)
    };
    ai = createPromptAI(engine);
    // WebMCP: register the SAME tools the Prompt API uses — ai.tools
    // is the array createPromptAI built, so the registered handlers
    // are the identical objects — with the browser's agent surface:
    // document.modelContext on current builds, navigator.modelContext
    // on older ones. An AI agent in this browser can then call this
    // page's tools directly. Pure progressive enhancement: no
    // modelContext, no registration, nothing else changes.
    const webmcp = await registerWebMCPTools(engine, { tools: ai.tools });
    const report = await ai.detect();
    const card = $("ai-card");
    if (!report.prompt.present && !webmcp.available) return; // no agent surface at all: card stays hidden
    card.hidden = false;
    $("ai-webmcp").textContent = webmcp.available
      ? `WebMCP: available — ${webmcp.toolNames.length} tools registered ` +
        `(${webmcp.surfaces.map((s) => `${s.surface}.modelContext: ${s.registered.length}/${webmcp.toolNames.length}`).join(" · ")}), ` +
        `so an AI agent browsing in this browser can call this page's tools directly.`
      : `WebMCP: not available in this browser (no document.modelContext / navigator.modelContext). ` +
        `Agents can still use the Prompt API tools on this page, or the machine-readable manifest (footer: "For agents: tools.json").`;
    if (!report.prompt.present) {
      $("ai-status").textContent =
        "The Chrome Prompt API is not present in this browser, so the on-device chat is off — " +
        "but this page's tools are registered via WebMCP (above), and the decoder is unaffected.";
      return;
    }
    const fmt = (r) => !r.present ? "not present" : (r.availability ?? "present (availability unknown)");
    $("ai-apis").textContent =
      `Prompt API: ${fmt(report.prompt)} · Summarizer: ${fmt(report.summarizer)} · ` +
      `Language Detector: ${fmt(report.languageDetector)}`;
    renderChips(FALLBACK_SUGGESTIONS);
    if (report.prompt.availability === "unavailable") {
      $("ai-status").innerHTML =
        `<span class="bad">On-device AI is unavailable on this machine</span> ` +
        `(hardware or browser policy). The suggestion chips below still work — they are plain demo shortcuts.`;
      return; // AI controls stay hidden/disabled; decoder unaffected
    }
    const enableBtn = $("ai-enable");
    enableBtn.hidden = false;
    $("ai-status").textContent = report.prompt.availability === "available"
      ? "On-device model is ready. Enable it to explain decodes and answer questions using the tools."
      : "On-device model is not downloaded yet. Enabling starts the one-time download (a few GB), then everything runs offline.";
    enableBtn.addEventListener("click", async () => {
      enableBtn.disabled = true;
      const prog = $("ai-prog");
      try {
        const { toolsMode } = await ai.enable((loaded) => {
          if (typeof loaded === "number" && loaded >= 0 && loaded <= 1) {
            prog.hidden = false;
            prog.value = Math.round(loaded * 100);
          }
        });
        prog.hidden = true;
        enableBtn.hidden = true;
        $("ai-status").innerHTML = `<span class="ok">On-device AI enabled</span>` +
          (toolsMode ? " — with tool calling into the WASM engine." : " — tool calling unsupported in this build, so questions are grounded by pre-running the engine locally.");
        $("ai-explain").disabled = false;
        $("ai-ask").disabled = false;
        refreshSuggestions();
      } catch (e) {
        prog.hidden = true;
        enableBtn.disabled = false;
        $("ai-status").innerHTML = `<span class="bad">Could not enable on-device AI: ${esc(e.message || e)}</span>`;
      }
    });
    $("ai-explain").addEventListener("click", async () => {
      if (!lastDecode) return;
      const out = $("ai-out");
      out.textContent = "Thinking on-device…";
      try {
        out.textContent = await ai.explain(lastDecode);
        refreshSuggestions();
      } catch (e) {
        out.innerHTML = `<span class="bad">${esc(e.message || e)}</span>`;
      }
    });
    $("ai-ask").addEventListener("click", async () => {
      const q = $("ai-q").value.trim();
      if (!q) return;
      const out = $("ai-answer");
      out.textContent = "Asking the on-device model (it must call the tools)…";
      try {
        out.textContent = await ai.ask(q);
      } catch (e) {
        out.innerHTML = `<span class="bad">${esc(e.message || e)}</span>`;
      }
    });
  } catch { /* AI layer failed to initialize: demo continues without it */ }
}

// ---------------------------------------------------------------------------
// Realtime comparison with the live source data. This is the ONE feature
// that needs the network, and only when the user clicks the button: it
// fetches the same VIN from NHTSA's live vPIC API (primary reference) and
// from the production API, then diffs field-by-field against the offline
// snapshot result. A mismatch is labelled honestly: the live source may
// have been updated after the snapshot's 2026_11 dump.
// ---------------------------------------------------------------------------
const LIVE_SOURCES = [
  {
    id: "vpic", name: "NHTSA vPIC API (official)", role: "primary reference",
    url: (vin) => `https://vpic.nhtsa.dot.gov/api/vehicles/DecodeVinValuesExtended/${encodeURIComponent(vin)}?format=json`,
  },
  {
    id: "aikit", name: "data.ai-kit.net (production API)", role: "secondary reference",
    url: (vin) => `https://data.ai-kit.net/api/v1/vin/${encodeURIComponent(vin)}`,
  },
];

async function fetchLiveSource(src, vin) {
  const t0 = performance.now();
  try {
    const r = await fetch(src.url(vin));
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    const payload = await r.json();
    return { name: src.name, role: src.role, ok: true, ms: performance.now() - t0, fields: extractLiveFields(src.id, payload) };
  } catch (e) {
    return { name: src.name, role: src.role, ok: false, ms: performance.now() - t0, error: String(e.message || e) };
  }
}

async function compareWithLive(vin) {
  const { values, ms, fetched, fetchedBytes } = await fullDecodeValues(vin);
  lastFullDecode = values;
  const sources = [];
  for (const s of await Promise.all(LIVE_SOURCES.map((src) => fetchLiveSource(src, vin)))) {
    if (!s.ok) { sources.push(s); continue; }
    const fields = diffFullFields(values, s.fields);
    sources.push({ ...s, fields, summary: summarizeDiff(fields) });
  }
  return {
    vin, offline_ms: ms, offline_shards: { fetched, fetchedBytes },
    snapshot_dump: "vPICList_lite_2026_11", sources,
  };
}

function renderCompare(result) {
  let html = `<p class="sub">offline FULL decode: <b>${result.offline_ms} ms</b> (local WASM, snapshot dump ${esc(result.snapshot_dump)}; ` +
    `pattern shards fetched for this VIN: ${result.offline_shards.fetched} / ${result.offline_shards.fetchedBytes.toLocaleString()} bytes)</p>`;
  for (const s of result.sources) {
    html += `<h3>${esc(s.name)} <span class="sub">(${esc(s.role)})</span></h3>`;
    if (!s.ok) {
      html += `<p class="bad">Live fetch failed after ${s.ms.toFixed(0)} ms: ${esc(s.error)}</p>`;
      continue;
    }
    const sum = s.summary;
    html += `<p><b>${sum.matched}/${sum.comparable} comparable fields MATCH</b> · ` +
      `${sum.mismatched} DIFFERS · ${sum.notComparable} NOT COMPARABLE (reason at each field) · ` +
      `${sum.notReturnedBySource ?? 0} NOT RETURNED BY SOURCE (subset record, not counted above) · live response ${s.ms.toFixed(0)} ms</p>`;
    html += `<table><tr><th>Field</th><th>Offline (rulite)</th><th>Live</th><th>Status</th></tr>` +
      s.fields.map((f) => {
        const cls = f.status === "match" ? "ok" : f.status === "mismatch" ? "bad" : "";
        const label = f.status === "match" ? (f.bothEmpty ? "MATCH (both empty)" : "MATCH")
          : f.status === "mismatch" ? "DIFFERS"
          : f.status === "not_returned_by_source" ? "NOT RETURNED BY SOURCE" : "NOT COMPARABLE";
        return `<tr><td>${esc(f.field)}</td><td>${esc(f.offline ?? "—")}</td><td>${esc(f.live ?? "—")}</td>` +
          `<td class="${cls}"><b>${label}</b>${f.note ? `<br><span class="sub">${esc(f.note)}</span>` : ""}</td></tr>`;
      }).join("") + `</table>`;
  }
  $("compare-out").innerHTML = html;
}

$("go-compare").addEventListener("click", async () => {
  if (!decoder) return;
  const vin = $("vin").value.trim().toUpperCase();
  const btn = $("go-compare");
  btn.disabled = true;
  $("compare-out").innerHTML = `<p class="sub">Fetching live data for ${esc(vin)}…</p>`;
  try {
    renderCompare(await compareWithLive(vin));
  } catch (e) {
    $("compare-out").innerHTML = `<p class="bad">Comparison failed: ${esc(e.message || e)}</p>`;
  } finally {
    btn.disabled = false;
  }
});

$("go-vin").addEventListener("click", () => runVin());
$("go-wmi").addEventListener("click", () => runWmi());
$("go-make").addEventListener("click", () => runMake());
$("ex-volvo").addEventListener("click", () => { $("vin").value = "YV4BR00KXL1234567"; runVin(); });
$("ex-tesla").addEventListener("click", () => { $("vin").value = "5YJ3E1EA7KF317000"; runVin(); });

boot().catch((e) => { status.innerHTML = `<span class="bad">Failed to load: ${esc(e.message || e)}</span>`; });
