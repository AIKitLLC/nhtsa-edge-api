# vPIC as a native rulite snapshot

Status: experimental, additive. The Worker decode path is
unchanged; nothing in production reads the snapshot yet.

## WHY

The Worker decodes VINs from ~143 MB of bucketed JSON assets,
read through a 4 MB LRU cache because the dataset does not fit a
Worker's 128 MB RAM (`src/vpic/store.ts`). That is a fine serving
format for the Worker, but it is a poor format for everything
else: native tools must parse JSON buckets file by file, and an
agent has no map of what the data *means* — the knowledge lives
in `decode-core.ts` comments.

[rul-sqlite](https://github.com/AIKitLLC/rul-sqlite) (rulite)
stores the same derived data in compressed columns: directly
queryable, dictionary-encoded, and — with the catalog shipped in
this PR — self-describing to agents in the same search/execute
catalog form as the rest of AI Kit.

## WHAT

`rulite/` in this repo builds a **derived snapshot** of the whole
vPIC dataset from the JSON assets this repo already builds
(`pnpm build:data`):

- 17 flat tables, 3,505,716 rows (dump `vPICList_lite_2026_11`)
- **31,630,023 live bytes** vs 143,330,807 bytes of JSON assets
  (22.1%) and 124,011,068 bytes of source TSV
- compressed columns (`.ccol`) only — the raw store measured
  170,468,703 B, larger than the JSON, and is never used

The NHTSA monthly dump stays the source of truth. The snapshot
is a rebuildable artifact (gitignored), never committed.

Per-table WHY/WHAT/HOW — role in decode, source table, every
column's meaning, joins, worked lookups, caveats — lives in
[`rulite/CATALOG.md`](../rulite/CATALOG.md) (human) and
[`rulite/catalog.json`](../rulite/catalog.json) (machine, in the
rulite-mcp catalog-entry shape).

## HOW

```sh
# 1. Build the JSON assets (existing repo step)
pnpm build:data            # -> build/assets/vpic/{core.json,wmi,schema,spec,catalog}

# 2. Build the snapshot (one command)
cargo run --release --manifest-path rulite/Cargo.toml -- \
  build --assets build/assets/vpic --out rulite/snapshot

# 3. Query it (every command prints one JSON object)
cargo run --release --manifest-path rulite/Cargo.toml -- \
  lookup-wmi 1HG --snapshot rulite/snapshot
cargo run --release --manifest-path rulite/Cargo.toml -- \
  models Honda --snapshot rulite/snapshot
cargo run --release --manifest-path rulite/Cargo.toml -- \
  decode-lookups 1HGCM82633A004352 --snapshot rulite/snapshot

# 4. Read the catalog (no snapshot needed)
cargo run --release --manifest-path rulite/Cargo.toml -- catalog
cargo run --release --manifest-path rulite/Cargo.toml -- \
  catalog --search "valid chars model year"
```

Measured on the spike machine (2026-12-11, native, loaded VM —
treat absolutes as ±load): snapshot open 3.2 s; WMI lookup
3.9–12.5 µs; Honda → 361 models, 12.2 µs per full models scan;
patterns-for-schema scan 390 µs over 1,349,305 rows. Build:
~11.5 s on tmpfs, ~78 s on a loaded disk (spike); 145 s wall in
this PR's verification run under parallel load — the *output*
bytes are the stable figure (31,630,023, identical in spike and
PR).

Parity is gated, not asserted: `rulite/tests/parity.rs` rebuilds
the snapshot and checks every table's row count against an
independent count of the JSON assets, samples ≥20 WMIs and ≥20
makes for lookup parity against the assets, and smoke-tests the
CLI. It runs in the `rulite` GitHub workflow and skips cleanly
when assets are absent.

## MCP

The catalog is written in the exact entry shape of rulite-mcp's
`crates/mcp/src/catalog.rs` (`name`, `channel`, `description`,
`input_schema`), channel `nhtsa`, with three search/execute
examples in `catalog.json → examples`:

```json
{"tool": "rulite.search",  "arguments": {"query": "wmi manufacturer lookup"}}
{"tool": "rulite.execute", "arguments": {"op": "lookup_wmi", "arguments": {"wmi": "1HG"}}}
```

**Not yet registered server-side, honestly:** rulite-mcp today
serves an in-process generated demo snapshot (one `events`
table, f64 only, text shapes refused) and has no loader for an
external rulite-store snapshot. Registering this dataset needs
that loader on the rul-sqlite side (a separate change in that
repo, deliberately not bundled here). Until it lands, the same
catalog and the same ranking are available offline through
`nhtsa-rulite catalog [--search …]`, and the four operations map
1:1 to the CLI subcommands.

## Limits and blockers

- **Not a decode.** Pattern selection (tie-breaks, conversions,
  error codes) is not ported; `decode-lookups` returns the
  lookups a decode needs and says so in its output. The Worker
  TS path remains the only decoder.
- **RAM / open cost.** `Store::open` loads every column
  (3.2 s, ~222 MB RSS for the full snapshot). rul-sqlite #111
  (streaming / mmap-backed columns) is the blocker for
  in-Worker use; a native host must budget the same today.
- **No point index.** Lookups are linear scans over dictionary
  codes — fast at this scale, but scans. A hash index on
  `patterns.schema_id` / `wmi` is the obvious next step.
- **No epoch GC in the store.** Snapshot dirs can accumulate
  orphan files; `live_bytes` (MANIFEST-referenced) is the honest
  size, and the builder always writes a fresh directory.
- **Sentinel nulls.** SQL NULL is `""` / `-1` plus the
  `resolved_is_null` flag where present — documented per table
  in the catalog.
