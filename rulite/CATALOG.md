# vPIC rulite snapshot — catalog

The agent-readable map of the NHTSA vPIC rulite snapshot. The
machine-readable version is [`catalog.json`](catalog.json) (same
content, in the `rulite-mcp` catalog-entry shape); this file is
the human rendering. System-level WHY/WHAT/HOW lives in
[`docs/RULITE.md`](../docs/RULITE.md).

## How an agent should read this

1. Start from the question, not the data. Find the operation in
   `catalog.json → operations` (or `nhtsa-rulite catalog --search
   "<words>"`, which ranks entries the way `rulite.search` does).
2. Each table entry states **WHY** it exists (its role in a
   decode), **WHAT** it holds (source vPIC table, row count for
   dump `vPICList_lite_2026_11`, every column's meaning), and
   **HOW** to use it (the lookup, the join, the caveat).
3. Conventions that apply everywhere: ids are f64-encoded
   integers; text is dictionary + f64 codes; `changed_on_ms` is
   epoch-millis f64 (`-1` = null); SQL NULL text is `""` plus the
   `resolved_is_null` flag where the table has one.

## The decode flow the tables serve

```
VIN ──► wmi (entry point) ──► wmi_makes / wmi_schemas (candidates)
 │                              │
 ├─► vin_descriptors ──► model year ──► filters wmi_schemas + valid_chars
 ├─► valid_chars (error codes 2–5) + wmi_checkdigit (error code 1)
 ├─► patterns (per surviving schema) ──► elements (field names)
 ├─► conversions (derive missing units) + error_codes (texts/weights)
 ├─► spec_schemas ──► spec_keys/spec_values/spec_models/spec_years
 ├─► defaults (fill gaps) + engine_patterns (engine special case)
 └─► makes/models + model_makes (catalog side of the API)

Every arrow reads through the `ranges` index (O(1) block reads);
core_meta carries the dump version stamped on the output.
```

## Tables (dump vPICList_lite_2026_11)

| Table | Rows | WHY (role in decode) |
| :-- | --: | :-- |
| `makes` | 12,426 | Catalog entry point; every make-scoped query starts here |
| `models` | 32,444 | Models per make; serves `/api/v1/models` |
| `wmi` | 13,048 | **Decode entry point**: WMI → manufacturer + vehicle type |
| `wmi_makes` | 14,237 | Which makes a WMI can produce (not 1:1) |
| `wmi_schemas` | 41,885 | Candidate decode schemas per WMI + year ranges (first filter) |
| `patterns` | 1,349,305 | The decode patterns themselves; 76% of snapshot bytes |
| `model_makes` | 90,874 | Model → makes, as decode's `loadModelMakes` reads it |
| `spec_values` | 211,620 | Make-specific spec values (second decode stage) |
| `spec_keys` | 21,024 | The match keys of each spec group |
| `spec_models` | 7,505 | Which models a spec schema covers |
| `spec_years` | 12,332 | Which years a spec schema covers |
| `valid_chars` | 1,677,285 | Allowed chars per (WMI, year, position); error codes 2–5 |
| `wmi_checkdigit` | 18,805 | Full VINs exempt from the check-digit rule |
| `elements` | 161 | The output fields: id → name/code/group |
| `defaults` | 186 | Default values per vehicle type, for unset elements |
| `engine_patterns` | 2,510 | Engine-model patterns keyed by model key |
| `vin_descriptors` | 69 | Descriptor → model year fast path (exact hits only) |
| `error_codes` | 15 | Decode return-code texts + pass-scoring weights |
| `conversions` | 6 | Unit-conversion formulas between elements (T-SQL decimal) |
| `spec_schemas` | 6,615 | Per-make entry point of the vehicle-spec step |
| `schemas` | 25,374 | Each decode schema's toBeQCed flag |
| `core_meta` | 5 | Dump version + asset bucket counts (self-describing snapshot) |
| `ranges` | 434,901 | **The index**: one row per contiguous key block of an indexed table |

Full per-table WHY/WHAT/HOW — source table, column-by-column
meanings, worked lookups, joins and caveats — is in
`catalog.json`. Two caveats deserve top billing:

- **`patterns`**: content tuples repeat ~3× across schemas
  (449,033 distinct of 1,349,305). Factoring was measured
  (−10.0% on this table) and NOT adopted: it adds a join to the
  hot path and does not move the binding constraint (open-time
  RAM); probe in `examples/factor_probe.rs`. `changed_on_ms` is
  the decode tie-breaker; never drop it, and never
  dictionary-encode it (724k near-unique values).
- **`valid_chars`**: the per-WMI maps are near-unique and cannot
  be factored; the win is the char-set dictionary (13,677 distinct
  sets over 1,677,285 rows) + compressed columns (22.9 MB of JSON
  → 1.74 MB).

## Operations

Five operations (same names on the CLI, the catalog, and —
once registered — MCP execute):

- **`decode`** — the full offline VIN decode (Rust port of
  `spVinDecode`): use it when you want the vehicle.
- `lookup_wmi`, `models_for_make`, `patterns_for_schema` — the
  indexed building blocks.
- `decode_lookups` — the raw inputs of a decode, for debugging;
  use `decode` when you want the answer.

## Worked example (all three surfaces agree)

Search: `decode a vin offline` → operation `decode`.
Execute: `{"op": "decode", "arguments": {"vin": "1HGCM82633A004352"}}`.
CLI: `nhtsa-rulite decode 1HGCM82633A004352`.
Result: Honda Accord 2003, Error Code 0, manufacturerId 988 —
field-for-field identical to the TypeScript decoder (gated over
the repo's 300-VIN golden fixture, 0 differences).

## Honest limits

- The snapshot **decodes natively and offline**; the Worker TS
  path is unchanged and remains the production decoder.
- Open loads all columns into RAM (~2 s, ~275 MB RSS measured) —
  rul-sqlite #111 (streaming/mmap) blocks in-Worker use. The
  `ranges` index is part of that cost (434,901 entries) and is
  what makes every decode-path lookup an O(1) block read instead
  of a scan.
- MCP registration is manifest-only for now — see the
  `mcp_status` block in `catalog.json` and `docs/RULITE.md`.
