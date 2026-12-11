// VIN decoder demo: loads the rulite web snapshot (static files,
// same origin) into a Rust WASM module and answers lookups locally.
// No API calls anywhere in this file — fetches are static assets only.
import init, { VinDecoder } from "./pkg/nhtsa_rulite_wasm.js";
import {
  createPromptAI, FALLBACK_SUGGESTIONS,
  extractLiveFields, diffVinFields, summarizeDiff,
} from "./prompt-ai.js";

const $ = (id) => document.getElementById(id);
const status = $("status"), prog = $("prog"), loaded = $("loaded");

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

let decoder = null;
let lastDecode = null; // parsed result of the most recent VIN decode (for the AI layer)

async function boot() {
  await init({ module_or_path: "./pkg/nhtsa_rulite_wasm_bg.wasm" });
  decoder = new VinDecoder();
  const manResp = await fetch("./snapshot/MANIFEST");
  if (!manResp.ok) throw new Error("MANIFEST fetch failed");
  const manifest = new Uint8Array(await manResp.arrayBuffer());
  decoder.add_file("MANIFEST", manifest);
  const list = await (await fetch("./snapshot/files.json")).json();
  let done = 0, bytes = 0;
  for (const name of list.files) {
    const r = await fetch("./snapshot/" + name);
    if (!r.ok) throw new Error("fetch failed: " + name);
    const buf = new Uint8Array(await r.arrayBuffer());
    decoder.add_file(name, buf);
    bytes += buf.length;
    prog.value = Math.round((++done / list.files.length) * 100);
    status.textContent = `Loading snapshot files… ${done}/${list.files.length}`;
  }
  const counts = JSON.parse(decoder.open());
  initAI();
  const total = Object.values(counts.rows_by_table_id).reduce((a, b) => a + b, 0);
  status.textContent = "Snapshot loaded — all lookups now run 100% locally in this page.";
  loaded.textContent =
    `${list.files.length + 1} static files, ${(bytes + manifest.length).toLocaleString()} bytes, ` +
    `${total.toLocaleString()} rows across ${Object.keys(counts.rows_by_table_id).length} tables. ` +
    `No API was called: every response below is computed by the WASM module in your browser.`;
  runVin();
}

function timed(fn) {
  const t0 = performance.now();
  const out = fn();
  return [out, (performance.now() - t0).toFixed(2)];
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
      <tr><th>Model year (descriptor exception table)</th><td>${d.model_year_from_descriptor ?? "— (not an exception case; year comes from pattern decode, not ported yet)"}</td></tr>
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
  html += `<details><summary>Raw JSON</summary><pre>${esc(JSON.stringify(d, null, 1))}</pre></details>`;
  $("vin-out").innerHTML = html;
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
      lookupWmi: (wmi) => JSON.parse(decoder.lookup_wmi(wmi)),
      modelsForMake: (make) => JSON.parse(decoder.models_for_make(make)),
      compareWithLive, // adds the compare_with_live tool (needs network)
    };
    ai = createPromptAI(engine);
    const report = await ai.detect();
    const card = $("ai-card");
    if (!report.prompt.present) return; // no Prompt API: card stays hidden
    card.hidden = false;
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
  const [raw, offlineMs] = timed(() => decoder.decode_lookups(vin));
  const offline = JSON.parse(raw);
  lastDecode = offline;
  const sources = [];
  for (const s of await Promise.all(LIVE_SOURCES.map((src) => fetchLiveSource(src, vin)))) {
    if (!s.ok) { sources.push(s); continue; }
    const fields = diffVinFields(offline, s.fields);
    sources.push({ ...s, fields, summary: summarizeDiff(fields) });
  }
  return { vin, offline_ms: Number(offlineMs), snapshot_dump: "vPICList_lite_2026_11", sources };
}

function renderCompare(result) {
  let html = `<p class="sub">offline lookup: <b>${result.offline_ms} ms</b> (local WASM, snapshot dump ${esc(result.snapshot_dump)})</p>`;
  for (const s of result.sources) {
    html += `<h3>${esc(s.name)} <span class="sub">(${esc(s.role)})</span></h3>`;
    if (!s.ok) {
      html += `<p class="bad">Live fetch failed after ${s.ms.toFixed(0)} ms: ${esc(s.error)}</p>`;
      continue;
    }
    const sum = s.summary;
    html += `<p><b>${sum.matched}/${sum.comparable} comparable fields match</b> · ` +
      `${sum.mismatched} differ · ${sum.notComparable} not comparable · live response ${s.ms.toFixed(0)} ms</p>`;
    html += `<table><tr><th>Field</th><th>Offline (rulite)</th><th>Live</th><th>Status</th></tr>` +
      s.fields.map((f) => {
        const cls = f.status === "match" ? "ok" : f.status === "mismatch" ? "bad" : "";
        const label = f.status === "match" ? "match" : f.status === "mismatch" ? "DIFFERS" : "not comparable";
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
