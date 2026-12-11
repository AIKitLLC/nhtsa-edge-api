// VIN decoder demo: loads the rulite web snapshot (static files,
// same origin) into a Rust WASM module and answers lookups locally.
// No API calls anywhere in this file — fetches are static assets only.
import init, { VinDecoder } from "./pkg/nhtsa_rulite_wasm.js";

const $ = (id) => document.getElementById(id);
const status = $("status"), prog = $("prog"), loaded = $("loaded");

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

let decoder = null;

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

function runVin() {
  if (!decoder) return;
  const vin = $("vin").value.trim().toUpperCase();
  const [raw, ms] = timed(() => decoder.decode_lookups(vin));
  const d = JSON.parse(raw);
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

function runWmi() {
  if (!decoder) return;
  const [raw, ms] = timed(() => decoder.lookup_wmi($("wmi").value.trim()));
  const d = JSON.parse(raw);
  $("lookup-out").innerHTML = d.error
    ? `<p class="bad">${esc(d.error)}</p>`
    : `<p class="sub">computed locally in ${ms} ms</p>
       <p><b>${esc(d.manufacturer_name)}</b> — ${esc(d.vehicle_type_name)} ·
       makes: ${d.makes.map((m) => esc(m.name)).join(", ")} · ${d.schemas.length} decode schemas</p>
       <details><summary>Raw JSON</summary><pre>${esc(JSON.stringify(d, null, 1))}</pre></details>`;
}

function runMake() {
  if (!decoder) return;
  const [raw, ms] = timed(() => decoder.models_for_make($("make").value.trim()));
  const d = JSON.parse(raw);
  $("lookup-out").innerHTML = d.error
    ? `<p class="bad">${esc(d.error)}</p>`
    : `<p class="sub">computed locally in ${ms} ms</p>
       <p><b>${esc(d.make)}</b> (id ${esc(d.make_id)}): ${d.model_count} models</p>
       <p>${d.models.map((m) => esc(m.name)).join(" · ")}</p>`;
}

$("go-vin").addEventListener("click", runVin);
$("go-wmi").addEventListener("click", runWmi);
$("go-make").addEventListener("click", runMake);
$("ex-volvo").addEventListener("click", () => { $("vin").value = "YV4BR00KXL1234567"; runVin(); });
$("ex-tesla").addEventListener("click", () => { $("vin").value = "5YJ3E1EA7KF317000"; runVin(); });

boot().catch((e) => { status.innerHTML = `<span class="bad">Failed to load: ${esc(e.message || e)}</span>`; });
