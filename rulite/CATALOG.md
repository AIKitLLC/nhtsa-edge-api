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
 ├─► spec_keys/spec_values/spec_models/spec_years (make-specific values)
 ├─► defaults (fill gaps) + engine_patterns (engine special case)
 └─► makes/models + model_makes (catalog side of the API)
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

Full per-table WHY/WHAT/HOW — source table, column-by-column
meanings, worked lookups, joins and caveats — is in
`catalog.json`. Two caveats deserve top billing:

- **`patterns`**: content tuples repeat ~3× across schemas
  (449,033 distinct of 1,349,305) — a factoring target, not yet
  applied. `changed_on_ms` is the decode tie-breaker; never drop
  it, and never dictionary-encode it (724k near-unique values).
- **`valid_chars`**: the per-WMI maps are near-unique and cannot
  be factored; the win is the char-set dictionary (13,677 distinct
  sets over 1,677,285 rows) + compressed columns (22.9 MB of JSON
  → 1.74 MB).

## Worked example (all three surfaces agree)

Search: `wmi manufacturer lookup` → operation `lookup_wmi`.
Execute: `{"op": "lookup_wmi", "arguments": {"wmi": "1HG"}}`.
CLI: `nhtsa-rulite lookup-wmi 1HG`.
Result: `AMERICAN HONDA MOTOR CO., INC.`, make Honda (474),
150+ schema links — then filter schemas by the descriptor year,
then read `patterns` for the survivors.

## Honest limits

- The snapshot **answers lookups; it does not decode**. Pattern
  selection (tie-breaks, conversions, error codes) is still
  `src/vpic/decode-core.ts`; `decode-lookups` returns the inputs,
  labelled as such.
- Open loads all columns into RAM (3.2 s, ~222 MB RSS measured) —
  rul-sqlite #111 (streaming/mmap) blocks in-Worker use.
- No point index: lookups are linear scans over dictionary codes
  (WMI 3.9–12.5 µs; full patterns scan 390 µs).
- MCP registration is manifest-only for now — see the
  `mcp_status` block in `catalog.json` and `docs/RULITE.md`.
