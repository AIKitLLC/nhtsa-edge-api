# Prompt API tools — an on-device LLM calling a WASM VIN decoder

A copy-paste example of Chrome's built-in **Prompt API** (Gemini Nano,
on-device) using **tools** to call a **WebAssembly** VIN decoder — the same
engine and data as the live demo at
<https://aikitllc.github.io/nhtsa-edge-api/>.

No API key, no server, no network calls for data: the LLM runs on the
user's machine, and every vehicle fact it can state comes out of the WASM
module in the same tab.

## WHY

Two offline technologies compose well:

- A whole reference dataset (NHTSA vPIC) compressed into a 31,630,023-byte
  rulite snapshot — 4.5× smaller than the 143,330,807 bytes of JSON assets
  it replaces — queried in the browser by a 292,914-byte Rust WASM module,
  with WMI lookups in ~3–4 µs after indexing.
- An on-device LLM that is good at language and bad at facts.

Tools are the seam: the model decides *what to ask*, the WASM engine
decides *what is true*. The model never answers vehicle questions from
memory, and it may only quote the measured numbers the `get_benchmarks`
tool returns.

## WHAT

| File | Role |
| --- | --- |
| `index.html` | The whole example: boots the WASM engine, checks availability, wires the AI layer. ~200 lines. |
| `prompt-ai.js` | The reusable module (loaded here from the live demo; copy it next to the HTML to self-host). Tool declarations, grounded prompt builders, suggestion schema, availability detection, session factory. |

The four tools (Prompt API `LanguageModelTool` shape — `name`,
`description`, `inputSchema`, and an `execute` the user agent calls, which
must resolve to a string):

| Tool | Engine call | Returns |
| --- | --- | --- |
| `decode_lookups` | `VinDecoder.decode_lookups(vin)` | Manufacturer, makes, descriptor year info, check-digit flag, valid chars |
| `lookup_wmi` | `VinDecoder.lookup_wmi(wmi)` | Manufacturer, vehicle type, makes, schema count |
| `models_for_make` | `VinDecoder.models_for_make(make)` | Model list (truncated at 40 names + full `model_count`) |
| `get_benchmarks` | — | The measured numbers: the only ones the model may quote |

## HOW

The flow in `index.html`, in order:

1. **Boot the engine.** Load the WASM package and snapshot files, open the
   decoder. This part has zero AI dependency.
2. **Check before you offer.** `createPromptAI(engine).detect()` reports
   `LanguageModel` / `Summarizer` / `LanguageDetector` presence and
   availability (`available` / `downloadable` / `downloading` /
   `unavailable`). Absent or `unavailable` → no AI UI at all; the decoder
   is untouched.
3. **Create the session on a user gesture only.** `LanguageModel.create()`
   requires transient activation, and it is also what starts the one-time
   Gemini Nano download when availability is `downloadable` — the
   `monitor` callback surfaces `downloadprogress`. The session is created
   with the tools and a system prompt that forbids answering from memory
   and forbids inventing numbers.
4. **Explain.** The last decode result + the benchmark facts are handed to
   the model as data; it writes the explanation and the "why this is
   remarkable" paragraph from those facts only.
5. **Suggestions as structured output.** The model proposes up to 3 next
   actions constrained by a JSON schema (`responseConstraint`, falling
   back to `responseFormat`, then to plain JSON parsing): each suggestion
   is `{label, action, argument}` with `action ∈ {decode_vin, lookup_wmi,
   list_models}`. Clicking a chip runs that action in the demo. When AI is
   unavailable, three static fallback chips run the same actions.
6. **Free-form questions.** With tool calling, `session.prompt(question)`
   lets the model invoke the tools itself. On builds where `tools` is
   rejected at session creation, the module degrades gracefully: it
   pre-runs the engine locally for the VIN/WMI/make/benchmark facts the
   question visibly asks about and grounds the prompt in those results.

### Run it

```bash
npx serve examples/prompt-api-tools   # any static server works
```

Open in Chrome 148+ (the Prompt API is stable on the open web from
Chrome 148; extensions from Chrome 138) on a desktop that meets the
on-device AI hardware bar (the model is ~4 GB and downloads on first use).
`file://` will not work — module scripts and WASM need HTTP(S).

This example loads the WASM package, snapshot, and `prompt-ai.js` from
the live demo origin so the single file runs unchanged. To self-host,
copy `prompt-ai.js` from the demo source (`rulite/wasm/demo/` in this
repo) next to the HTML and point the three URLs in `index.html` at your
own copies.

### Honest limits

- Tool calling in the Prompt API is recent; behavior differs between
  Chrome builds. The module handles both the `execute`-callback mode and
  open-loop builds that return tool-call requests to the page, plus the
  no-tools grounded fallback.
- The demo performs decode *lookups*; full `spVinDecode` pattern
  selection is exposed by the native CLI, not this WASM snapshot yet.
- Availability is per-machine: `downloadable` means "works, after a
  one-time model download"; `unavailable` usually means the hardware bar
  is not met. Design for both.
