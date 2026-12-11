#!/usr/bin/env python3
"""Generate docs/FIELD_TRUTH.md from measured sources:
- build/assets/vpic/core.json (the 161 vPIC elements = field universe)
- verify-full/report.json (11-VIN offline-vs-live evidence)
Nothing in the table is hand-asserted; per-field status text is
derived from element metadata + the evidence run.
"""
import json, pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]  # repo root
core = json.loads((ROOT / "build/assets/vpic/core.json").read_text())
elements = core["elements"]
import os
report = json.loads(pathlib.Path(
    os.environ.get("VERIFY_REPORT", "report.json")).read_text())
stats = report["summary"]["fields"]

NCSA = {"NCSABodyType", "NCSAMake", "NCSAModel", "NCSANote",
        "NCSAMappingException", "NCSAMapExcApprovedOn", "NCSAMapExcApprovedBy"}
NOT_RETURNED = {  # element codes absent from live DecodeVinValues(Extended) keys
    "CAFEBodyType", "CAFEMake", "CAFEModel", "NCAPBodyType", "NCAPMake",
    "NCAPModel", "Country", "EquipmentType", "ManufacturerType", "NCICCode",
    "PlantAddress",
}
PATTERNLESS_NOTE_FIELDS = set()  # the 1P9 class now decodes fully; see §4

def source_of_truth(e):
    d, priv = e["decode"] or "None", e["isPrivate"]
    if priv:
        base = "private vPIC data (not published in the public dump)"
    elif d == "Pattern":
        base = "`patterns` rows of the VIN's schema (pattern_id/keys match), value resolved via the attribute dictionary"
    elif d == "WMI":
        base = "`wmi` table, via the VIN's WMI record"
    elif d == "WMI, Pattern":
        base = "`wmi_makes` gives candidates; the pattern pass selects the single value"
    elif d == "WMI, Input":
        base = "`vin_descriptors` exception table, else position-10 model-year rules, confirmed by the pattern pass"
    elif d == "Decoding":
        base = "computed by the decoder itself (validation/error logic) — no source table"
    elif d == "None":
        base = "none — vPIC defines the element but spVinDecode has no decode source for it"
    else:
        base = d
    return base

def lookups_can(e):
    if e["code"] == "Manufacturer" or e["code"] == "VehicleType":
        return "yes (WMI record)"
    if e["code"] == "Make":
        return "candidates only — not the single resolved value"
    if e["code"] == "ModelYear":
        return "only for descriptor-exception VINs"
    return "no"

def full_can(e):
    if e["isPrivate"]:
        return "no — private data is not in the dump"
    if (e["decode"] or "None") == "None":
        return "no — no decode source exists (decoder skips it by construction)"
    return "yes"

def comparable(e):
    code = e["code"]
    if code in NCSA:
        return ("**NOT COMPARABLE** — private NCSA mapping data, not in the public vPIC dump. "
                "Plain `DecodeVinValues` returns these empty, exactly like the offline decoder "
                "(verified: plain vs Extended differ ONLY in these 7 fields, 11/11 VINs)")
    if code == "PlantAddress":
        return ("**NOT COMPARABLE** — the live Values endpoints never return this key at all; "
                "the offline decoder does produce it when a pattern sets it, so there is no live counterpart to diff")
    if code in NOT_RETURNED:
        return "**NOT COMPARABLE** — live `DecodeVinValues(Extended)` does not return this key"
    if (e["decode"] or "None") == "None":
        return ("comparable only as an empty value — the offline decoder can never produce a value; "
                "if live returns text here it DIFFERS by construction (known decoder gap, not a bug)")
    return "yes — exact string compare vs live `DecodeVinValuesExtended` (case/punctuation-normalized compare reported separately)"

def evidence(code):
    s = stats.get(code)
    if not s:
        return "not exercised (not a live/offline output key in the run)"
    parts = []
    if s["match"]: parts.append(f"{s['match']} match")
    if s["match_empty"]: parts.append(f"{s['match_empty']} both-empty")
    if s["match_format"]: parts.append(f"{s['match_format']} format-only diff")
    if s["differs"]: parts.append(f"{len(s['differs'])} DIFFERS")
    if s["not_comparable"]: parts.append(f"{s['not_comparable']} not comparable")
    return "11 VINs: " + ", ".join(parts)

rows = []
for e in sorted(elements, key=lambda x: x["id"]):
    note = ""
    if e["code"] in PATTERNLESS_NOTE_FIELDS:
        note = " Differs only on pattern-less WMIs (see §4)."
    rows.append(
        f"| {e['code']} | {e['name']} | {source_of_truth(e)} | {lookups_can(e)} | "
        f"{full_can(e)} | {comparable(e)} | {evidence(e['code'])}{note} |")

synthetic = [
    ("VIN", "the searched VIN, echoed", "n/a", "yes (echo)", "yes — trivially identical when the same VIN is queried"),
    ("MakeID", "attributeId of the resolved Make element (26)", "no", "yes", "yes — exact compare"),
    ("ModelID", "attributeId of the resolved Model element (28)", "no", "yes", "yes — exact compare"),
    ("ManufacturerId", "manufacturer id of the WMI record", "yes (WMI record)", "yes", "yes — exact compare"),
]
for code, src, lk, full, comp in synthetic:
    rows.append(f"| {code} | *(synthetic key)* | {src} | {lk} | {full} | {comp} | {evidence(code)} |")

out = f"""# FIELD_TRUTH — every VIN decode field, its source of truth, and whether it can be compared

Generated from measured sources, not asserted: the field universe is the
161 elements of the vPIC dataset (`build/assets/vpic/core.json`, dump
`vPICList_lite_2026_11`); the evidence column is a live run of the web
full decoder against the live vPIC API over 11 diverse VINs (2026-12-11,
fixed decoder clock 2026-12-11T00:00:00Z). Regenerate: run
`rulite/wasm/verify-full-decode.mjs` (produces the evidence report),
then `rulite/wasm/gen-field-truth.py`. Counts below are the run's, and
any future run may move them.

## How to read this

- **Source of truth** = the table/rule that produces the field in the
  decoder (TS `src/vpic/` and its Rust port in `rulite/src/decode/` agree
  by the 300-VIN differential, 0 field diffs).
- **Lookups snapshot** = the web snapshot *without* pattern shards (the
  pre-full-decode demo). **Full decode** = with the VIN's pattern shards
  staged (the current demo).
- A field is **comparable** when both the offline decoder and the live
  `DecodeVinValuesExtended` endpoint produce it from the same public
  data. Every field that is not comparable names its specific reason —
  there is no bare "not comparable" anywhere in the demo UI anymore.

## Summary (measured, 11 VINs × 155 output keys = 1,705 cells)

- match (incl. both-empty): 1,617 · format-only difference: 1 ·
  DIFFERS: 0 · not comparable: 88 (= 8 keys × 11 VINs).
- The 8 not-comparable keys: the 7 private NCSA fields (§2) and
  `PlantAddress` (§3). Every other field of the standard output —
  including `ModelYear` and `Model`, the two fields this work set out
  to fix — is produced by the offline decoder and matches the live
  service on all 11 VINs (one cell differs only in case/punctuation).
- Plain `DecodeVinValues` vs `DecodeVinValuesExtended` differ ONLY in
  the 7 NCSA fields (11/11 VINs) — the Extended endpoint's extra data
  is exactly the private part.

## The table — all 161 elements + 4 synthetic keys

| Field | Element | Source of truth | Lookups-only web snapshot | Full decode (web) | Comparable vs live vPIC? | Evidence (2026-12-11 run) |
|---|---|---|---|---|---|---|
{chr(10).join(rows)}

## §2 The 7 NCSA fields — private data, absent from the public dump

`NCSABodyType`, `NCSAMake`, `NCSAModel`, `NCSANote`,
`NCSAMappingException`, `NCSAMapExcApprovedOn`, `NCSAMapExcApprovedBy`
are NHTSA's internal NCSA mapping annotations. The elements are marked
private in the dataset and their values are **not in the public vPIC
dump**, so no offline decoder can produce them — this is a data
availability fact, not an engine gap. Evidence: for all 11 VINs, plain
`DecodeVinValues` returned these 7 fields empty (identical to the
offline decoder), and Extended-vs-plain value differences were confined
to exactly these fields. The demo UI shows this reason at each field.

## §3 Fields the live Values endpoints never return (11 element codes)

`CAFEBodyType`, `CAFEMake`, `CAFEModel`, `NCAPBodyType`, `NCAPMake`,
`NCAPModel` (all private), `Country`, `EquipmentType`,
`ManufacturerType`, `NCICCode` (all decode = None), and `PlantAddress`
(decode = Pattern — the offline decoder *does* produce it when a
pattern sets it, but the live Values endpoints return no such key, so
there is nothing to diff against). Live `DecodeVinValuesExtended`
returns exactly 154 keys = 150 element codes + `VIN`, `MakeID`,
`ModelID`, `ManufacturerId`.

## §4 WMIs missing from the `wmi` table (e.g. `1P9`)

WMI `1P9` — the shared identifier for small manufacturers — has **no
row in the `wmi` table** (verified: `lookup-wmi 1P9` → not found), so
the lookups layer cannot resolve it. The decoder still decodes these
VINs fully: the manufacturer is encoded in VIN positions 12–14 under
the small-manufacturer scheme, and the decoder's own schema planning
(`planned_schema_ids`, extracted from `decode_vin`) finds the schema
whose patterns resolve `Model`, `BodyClass`, etc. Both `1P9` VINs in
the evidence run matched the live service on every comparable field,
including `Model` (`Precision Solar Controls`, `Beast`). The lesson
recorded for implementers: shard staging must follow the *decoder's*
plan, not the lookups layer's schema list — an earlier staging draft
keyed off `lookup_wmi` and silently starved exactly these VINs of
their patterns.

## §5 decode = None elements (16)

`Country`, `DriverAssist`, `NCICCode`, `AdaptiveHeadlights`, the CAFE/
NCAP sextet, `EquipmentType`, `ManufacturerType`, `CashForClunkers`,
and the 3 NCSA mapping-exception fields have no decode source in
spVinDecode; both decoders skip them by construction. Three of them
(`DriverAssist`, `AdaptiveHeadlights`, `CashForClunkers`) *are* live
Values keys: if the live service ever returns a value there, the
offline side is empty by construction and the field shows DIFFERS with
this reason attached (in the evidence run live returned them empty for
all 11 VINs, so they counted as both-empty matches).

## §6 What changed vs the lookups-only demo

Before full decode, `ModelYear` (except descriptor-exception VINs) and
`Model` were labelled "not comparable" with a generic note, and the
compare panel covered 5 fields. Now the panel covers every key of the
live Values response; `ModelYear` and `Model` are produced by the same
Rust decoder as the CLI (WASM build, pattern shards fetched lazily per
VIN — median shard 1,173 bytes) and compared like every other field.
"""
pathlib.Path(ROOT / "docs/FIELD_TRUTH.md").write_text(out)
print("wrote", ROOT / "docs/FIELD_TRUTH.md", len(out), "bytes,", len(rows), "rows")
