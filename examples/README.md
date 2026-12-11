# Client examples

Runnable examples for the public API at <https://data.ai-kit.net>. No API key is required.

| File | Language | What it does |
| --- | --- | --- |
| `decode-vin.ts` | Node.js 22.18+ (built-in `fetch`) | Decodes one VIN via `GET /api/v1/vin/:vin`, prints `make`, `model`, `modelYear` and the `X-Vpic-Data-Version` header. Honours `Retry-After` on HTTP 429/503 and makes at most 3 attempts. |
| `decode_batch.py` | Python 3 (standard library only) | Decodes several VINs with one `POST /vehicles/DecodeVINValuesBatch/` (form fields `format=json` and `data=VIN;VIN`, max 50 per request) and prints each VIN with its make, model and year. |

Run them:

```bash
node examples/decode-vin.ts
python3 examples/decode_batch.py
```

On Node.js 22.6 through 22.17, run `node --experimental-strip-types examples/decode-vin.ts` instead. The Python batch example does not retry HTTP errors.

## Browser / on-device AI

| Directory | What it does |
| --- | --- |
| `prompt-api-tools/` | Chrome Prompt API (Gemini Nano, on-device) calling the WASM VIN decoder through tools: availability check → tool declarations → session → structured suggestions. Runs against the live demo's engine and data; no API key, no server. See its README for WHY/WHAT/HOW. |
