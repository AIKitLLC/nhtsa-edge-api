# nhtsa-rulite-wasm — the full VIN decoder in the browser

The native `nhtsa-rulite` crate (snapshot + `spVinDecode` port)
compiled to WebAssembly: lookups **and the complete offline VIN
decode** run 100% client-side. This crate loads the same snapshot
files from in-memory bytes (`Snapshot::from_tables`); every query
is the native crate's own code — no reimplementation to drift.

## Web snapshot v2 (`nhtsa-rulite export-web`)

Produced by the native CLI from a full snapshot:

```bash
nhtsa-rulite export-web <snapshot dir> <out dir>
```

Layout (measured on dump `vPICList_lite_2026_11`):

| Piece | Bytes | When fetched |
| :-- | --: | :-- |
| `core.bin` + `core_index.bin` — all tables except `patterns`, packed (v3; index 3,638 B) | 8,851,794 | up front (2 fetches) |
| `core/MANIFEST` — standalone copy for the no-store version peek | 8,890 | up front |
| `patterns_index.bin` — 60-byte record per schema | 1,522,449 | first full decode |
| `patterns.bin` — 25,374 per-schema shards, concatenated | 44,534,995 | per VIN, Range requests only |

Web snapshot v3 packs the core: v2 shipped the core as 132
separate files under `core/` (135 files / 135 boot fetches for the
whole `snapshot/` tree); v3 concatenates them into `core.bin` with
a compact `core_index.bin`, so the tree is 6 files and boot is 5
fetches, and the loader slices each file out of the in-memory
buffer before `add_file` (WASM API unchanged). `export-web` only
emits the v2 bucket files under
`NHTSA_RULITE_EXPORT_WEB_KEEP_BUCKETS=1` (A/B fallback; the loader
selects packed purely from `files.json`).

A decode fetches exactly the shards of the VIN's candidate
schemas — the decoder's own plan (`planned_schema_ids` in
`nhtsa_rulite::decode`, extracted from `decode_vin` so the plan
can never drift from the decoder). Median shard 1,173 B, p95
4,665 B, max 83,825 B. Sharding inflates the patterns payload
vs the monolithic table (44.5 MB vs 24.1 MB — per-shard
dictionaries + framing); the design optimizes *fetched* bytes
per decode (kilobytes), not stored bytes. GitHub Pages honors
HTTP Range (verified live: `206` + `Accept-Ranges`); if a host
ignores Range, the demo slices the full response locally.

## Build

```bash
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir pkg \
  target/wasm32-unknown-unknown/release/nhtsa_rulite_wasm.wasm
```

`wasm-bindgen` CLI must match the pinned crate version (0.2.130).
The package uses a pure Rust Zstd decoder for the compressed tiles
the native writer can select for core columns and pattern shards.
Existing web snapshots need no re-export.

## Verify

- Offline wasm32 parity with the packed v3 export. Generate the same reference
  as the native gate with `bun rulite/scripts/decode-golden.ts --out=build/ts-decode.json`
  from the repository root after `pnpm build:data`. From this directory run
  `node test-packed-snapshot.mjs pkg <export dir> ../../build/ts-decode.json`.
  This runs the generated package on the cases without an explicit model year.

- In-crate parity (WASM loader path vs native snapshot, 5 VINs,
  decode JSON byte-identical):
  `NHTSA_RULITE_WEB_V2=<export dir> NHTSA_RULITE_FULL_SNAPSHOT=<snapshot dir> cargo test --release`
- Full-field live comparison (11 VINs × 155 keys vs the live
  vPIC API): `verify-full-decode.mjs` (Node; env `WASM_PKG_DIR`,
  `WEB_SNAPSHOT_V2`, `VERIFY_OUT`). Latest run: 1,617 match,
  1 format-only, 0 differs, 88 not comparable (7 private NCSA
  fields + `PlantAddress`) — see `docs/FIELD_TRUTH.md`, which
  `gen-field-truth.py` regenerates from that run's report.

## Demo

`demo/` is the GitHub Pages demo source (same files as deployed
to https://aikitllc.github.io/nhtsa-edge-api/): lookups + full
decode UI, the all-field realtime compare panel, the optional
on-device persistence (`persist.js`), and the Chrome Prompt API
tool layer (`prompt-ai.js`, incl. the `decode_vin_full` tool).
Deploy = copy `demo/` + `pkg/` + the export output (as
`snapshot/`) to the `gh-pages` branch.
