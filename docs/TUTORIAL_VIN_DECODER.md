# Tutorial: decode a VIN offline with the rulite snapshot

Five minutes from clone to a decoded VIN — no network, no
database server, no NHTSA API key. The decoder is a Rust port of
`spVinDecode` (the same algorithm the Worker runs in
`src/vpic/decode-core.ts`) reading a compressed rulite snapshot
of the whole vPIC dataset.

## 1. Build the snapshot (once per data refresh)

```sh
# the JSON assets the repo already builds from the NHTSA dump
pnpm build:data        # -> build/assets/vpic/{core.json,wmi,schema,spec,catalog}

# the snapshot: 23 tables, 3,998,006 rows, 32,964,129 live bytes
cargo run --release --manifest-path rulite/Cargo.toml -- \
  build --assets build/assets/vpic --out rulite/snapshot
```

The NHTSA monthly dump stays the source of truth; the snapshot
is a rebuildable, gitignored artifact.

## 2. Decode one VIN

```sh
cargo run --release --manifest-path rulite/Cargo.toml -- \
  decode 1HGCM82633A004352 --snapshot rulite/snapshot
```

```json
{
  "vin": "1HGCM82633A004352",
  "modelYear": "2003",
  "manufacturerId": "988",
  "dumpVersion": "vPICList_lite_2026_11",
  "elements": [
    { "elementId": 26,  "name": "Make",       "value": "HONDA" },
    { "elementId": 28,  "name": "Model",      "value": "Accord" },
    { "elementId": 29,  "name": "Model Year", "value": "2003" },
    { "elementId": 143, "name": "Error Code", "value": "0" }
    // … ~90 elements: body, engine, plant, specs, error texts
  ]
}
```

The output shape is the TypeScript decoder's `DecodeResult`,
field for field. Options: `--year 2003` (the caller-supplied
model year of `spvindecode`), `--now 2026-12-11T00:00:00.000Z`
(freeze the clock — WMI public-availability and pattern
`changedOn` cutoffs are time-dependent).

Related commands: `lookup-wmi 1HG`, `models Honda`,
`decode-lookups <VIN>` (the raw inputs of a decode, for
debugging), `catalog [--search …]` (the agent-readable map of
every table and operation — see `rulite/CATALOG.md`).

## 3. Proof

Parity is gated, not asserted. `rulite/tests/decode_parity.rs`
decodes the repo's 300-VIN golden fixture
(`test/fixtures/vpic-golden.json`, recorded from the live vPIC
API) with **both** decoders at a fixed clock and compares every
field of every element:

- Rust reference: the crate itself.
- TS reference: `rulite/scripts/decode-golden.ts` runs the
  repo's own `src/vpic/decode.ts` over the same fixture.

Result on dump `vPICList_lite_2026_11`: **300 VINs, 0 differing
fields.** Regenerate the reference and re-run:

```sh
bun rulite/scripts/decode-golden.ts --out=build/ts-decode.json
VPIC_ASSETS_DIR=build/assets/vpic cargo test --release \
  --manifest-path rulite/Cargo.toml --test decode_parity
```

The snapshot itself is gated the same way
(`rulite/tests/parity.rs`): every table's row count against an
independent count of the JSON assets, sampled lookup parity, and
a check that the ranges index tiles the patterns table exactly.

## 4. Benchmarks

Measured 2026-12-11 on the build VM (shared/throttled — treat
absolutes as ±load; the ratios are the stable signal). Method:
`rulite/examples/bench_decode.rs` and `bench_lookups.rs`, 300
golden VINs × 3 rounds, warm caches, fixed clock; the TS numbers
come from the same harness driving `src/vpic/decode.ts`
(`decode-golden.ts --bench`).

**Lookups** (BEFORE = the #68 snapshot, linear scans; AFTER =
this PR's ranges index):

| Lookup | BEFORE | AFTER |
| :-- | --: | --: |
| `lookup_wmi('1HG')` | 60.3 µs | ~3–4 µs |
| `models_for_make('Honda')` | 62.4 µs | 39.2 µs |
| `patterns_for_schema` (hot schema, 5,979 rows) | 2,066 µs | 1,418 µs |
| snapshot open | 1,179 ms / 222 MB RSS | 2,034 ms / 275 MB RSS |

The patterns number is now bound by *materializing* 5,979 rows,
not by finding them (the scan it replaced walked 1,349,305
rows). Open got slower and heavier — that is the price of the
index (434,901 range entries) and the six decode tables; it is
paid once per process.

**Decode end-to-end** (per VIN):

| | BEFORE: TS + JSON | AFTER: Rust + rulite | TARGET |
| :-- | --: | --: | --: |
| mean | 10.77 ms | 2.87 ms | — |
| p50 | 2.06 ms | 0.53 ms | < 1 ms ✅ |
| p99 | 87.7 ms | 60.8 ms | — |
| snapshot/assets size | 143,330,807 B JSON | 32,964,129 B | ≤ 35 MB ✅ |
| RSS after open + 300 decodes | — | 368 MB | < 128 MB ❌ (#111) |

p99 is dominated by a few multi-schema VINs and host spikes in
both implementations. An earlier lower-load TS run measured
mean 2.64 ms / p50 1.18 ms — the p50 ratio (≈2–4×) and mean
ratio (≈4×) hold across runs.

**Pattern factoring (measured, not adopted):** factoring the
patterns table into distinct tuples + refs (spike design V4)
shrinks it from 24,111,621 B to 21,713,068 B (−10.0%; −7.3% of
the snapshot) but adds a join to the hot path and does not move
the binding constraint (open-time RAM). The probe is kept as
`rulite/examples/factor_probe.rs`; revisit if snapshot size
becomes the constraint.

## 5. Honest limits

- **Native offline is the shippable path today.** In-Worker use
  is still blocked: `Store::open` loads every column into RAM
  (~275 MB), over a Worker's 128 MB limit. That is rul-sqlite
  #111 (streaming / mmap-backed columns), unchanged by this PR.
- **The clock matters.** Decodes depend on "now" (WMI
  public-availability, pattern change cutoffs). The golden gate
  pins it; production callers should pass `--now` when they need
  reproducibility.
- **MCP is manifest-only** until rulite-mcp gains an
  external-snapshot loader (see `docs/RULITE.md`); the `decode`
  operation is already in the catalog in the exact entry shape.
