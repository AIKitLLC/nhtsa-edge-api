# Monthly vPIC upgrade — rulite chain runbook

How a new NHTSA vPIC dump becomes a new rulite snapshot, Release, and web
demo. This is the process for the **rulite chain** (snapshot, CLI, WASM demo,
npm, MCP catalog). The TSV/assets side is already automated weekly by
[`.github/workflows/vpic-data.yml`](../.github/workflows/vpic-data.yml); this
runbook starts where that workflow ends and adds the rulite steps, the proof
gates, and the publish/rollback story. Tracked by
[#74](https://github.com/AIKitLLC/nhtsa-edge-api/issues/74).

## 1. When does NHTSA publish? (verified 2026-12-11)

There is **no fixed calendar day and no machine-readable changelog**. The
design below is therefore poll-based, not calendar-based.

Evidence, from NHTSA's own pages:

- The standalone database is announced in the
  [vPIC Release Notes](https://vpic.nhtsa.dot.gov/api/Home/Index/ReleaseNotes)
  with the line "The downloadable standalone vPIC database has been updated."
  Dates: 2024-12-14, 2025-01-18, 2025-02-15, 2025-03-15, 2025-04-19,
  2025-05-17, 2025-06-14, 2025-07-19, 2025-08-16, 2025-09-13, 2025-10-18,
  2025-11-15 (v3.54–v3.66). **Every one is a Saturday, day-of-month 13–19.**
- The current dump is listed on the
  [Downloads page](https://vpic.nhtsa.dot.gov/Downloads):
  `vPICList_lite_2026_11`, "updated on 11/14/2026" (also a Saturday), in three
  formats: SQL Server `.bak.zip` (180 MB), PostgreSQL `.custom.zip`
  (67.0 MB), PostgreSQL `.plain.zip` (72.8 MB). This repo ingests the
  `.plain.zip`.
- File URL pattern (same base `scripts/vpic/lib/downloads.ts` already uses):
  `https://vpic.nhtsa.dot.gov/downloads/vPICList_lite_YYYY_MM.plain.zip`.
  The version in the file name is the data month; the Downloads page shows the
  actual posting date next to it.
- **Schema and content changes are announced only as prose** in the Release
  Notes: new variables (v3.58 added Combined Braking System, Wheelie
  Mitigation, Fuel-Tank Type/Material), deleted attributes (v3.60 deleted 80+
  Trailer Body Type attributes), new decode variables (v4.10 added Plant
  Address, 2026-10-17). Nothing machine-readable exists, so the schema-diff
  step below is a hard gate, not a formality.
- The marker for "what we run today" is `dumpVersion` in
  [`data/vpic/manifest.json`](../data/vpic/manifest.json)
  (currently `vPICList_lite_2026_11`).

## 2. Trigger and detection

| Trigger | Mechanism |
| :-- | :-- |
| Scheduled poll | [`.github/workflows/monthly-vpic-check.yml`](../.github/workflows/monthly-vpic-check.yml) runs on the **12th and 19th** of each month (07:23 UTC), bracketing the observed Sat 13–19 release window, plus `workflow_dispatch` for a manual check at any time. |
| Detection | The workflow fetches the Downloads page, extracts the newest `vPICList_lite_YYYY_MM` name and its "updated on" date, and compares with `data/vpic/manifest.json` → `dumpVersion`. |
| New dump found | The workflow opens **one** issue titled `vPIC upgrade: <dumpVersion> available` (it searches open issues first; re-runs never duplicate). The issue carries the dump name, posting date, file sizes, and a link to this runbook. **The workflow never downloads, builds, or publishes anything.** |
| Upgrade itself | Always a human/agent-driven PR through the pipeline below, reviewed and merged by Tony (repo rule: agents never merge). |

## 3. Pipeline

Run the steps in order. Each gate names where to stop on failure — a failed
gate means **no publish**, ever; fix forward or roll back per §5.

| # | Step | Command / where | Gate |
| :-- | :-- | :-- | :-- |
| 0 | Open the upgrade PR branch from the auto-filed issue | branch `data/vpic-<YYYY_MM>` | — |
| 1 | Download the new `.plain.zip`; check size against the Downloads page listing (72.8 MB for 2026_11; expect slow drift upward) | `bun scripts/vpic/ingest-dump.ts --dump=vPICList_lite_YYYY_MM` (downloads + ingests) | Size mismatch or download error → stop, retry once, then report in the issue |
| 2 | **Schema diff** vs the previous dump: table set and column set (`scripts/vpic/lib/tables.ts` specs vs the new dump; `data/vpic/manifest.json` table list) | diff of manifests + Release Notes prose for the month | **STOP if any table or column was added/removed/renamed.** The decoder port and the snapshot mapping may need code changes first; escalate in the issue before proceeding. Attribute *value* changes (added/removed lookup rows) are normal and do not stop the line |
| 3 | Row-count delta report: per-table rows, old vs new manifest; flag decode-critical tables (`pattern`, `wmi`, `vinschema`, `wmi_vinschema`, `vehiclespecpattern`, `wmiyearvalidchars`) moving more than ±5% | manifest diff | Reviewer confirms each flagged delta is plausible (new model year adds rows; a large drop is not plausible) |
| 4 | Rebuild JSON assets | `pnpm build:data` (`scripts/vpic/build-assets.ts`) | Asset build must complete; record the new bucket file count (5,345 for 2026_11; the count itself may legitimately change) |
| 5 | Existing data gates (same as `vpic-data.yml`) | `scripts/vpic/sql-verify/projection.ts`; `sql-verify/compare.ts` + `functions.ts` against the restored dump in PostgreSQL 17; `scripts/vpic/parity.ts --size=1000` vs the live vPIC API | **STOP on any failure.** Projection must be exact; SQL compare 0 unexpected diffs; live parity ≥ `VPIC_PARITY_MIN` (default 0.85) |
| 6 | Rebuild the rulite snapshot from the new assets | PR #69 tooling: `rulite/` crate, `nhtsa-rulite build` | Snapshot live size recorded (31,630,023 B for 2026_11); a jump >10% without a matching row-count delta → investigate before continuing |
| 7 | Snapshot proof gates | PR #69 parity suite + Phase 2 method | **STOP on any failure.** Row-count parity 17/17 tables vs the JSON assets; lookup parity (27 WMI samples + 25 makes); store→TSV→assets regeneration byte-identical (5,345/5,345 files for 2026_11) |
| 8 | **Differential decode gate** — slot reserved for [#72](https://github.com/AIKitLLC/nhtsa-edge-api/issues/72) (Rust `spVinDecode` port) | golden VIN set, Rust decode vs TS decode, field-by-field | Once #72 lands this gate is mandatory: **0 field diffs** required. Until it lands, the gate is skipped and the PR body must say so |
| 9 | Update catalog + docs: `rulite/catalog.json` / `CATALOG.md` (row counts, dump version), `docs/STATUS.md`, this file if the process changed | same PR | Agent reading the catalog must see the new dump version and counts |
| 10 | Review and merge | Tony merges (agents never merge, never deploy — `AGENTS.md`) | No merge without all gates green in the PR body |
| 11 | Publish the Release | GitHub Release, tag `v0.1.<patch+1>-rulite`, title includes the dump version; assets: full snapshot tar.gz, web snapshot tar.gz, CLI binary, WASM pkg, `catalog.json`, `SHA256SUMS` (same set as `v0.1.0-rulite`) | Verify every asset downloads and the sums file matches after upload |
| 12 | Update the web demo | Rebuild the reduced web snapshot (8 tables, 4,461,804 B for 2026_11) + WASM pkg; push to `gh-pages`; verify https://aikitllc.github.io/nhtsa-edge-api/ serves the new dump version and a sample lookup (1HG → Honda) works | HTTP 200 + correct version string on the page; otherwise roll back per §5 |
| 13 | npm (only when auth exists) | `npm publish --access public` for `@aikitstudio/nhtsa-vin-decoder`, version bumped, from the packaged source (issue #70) | If `npm whoami` fails, record "npm skipped — no auth" in the PR/issue; never block the rest of the upgrade on npm |
| 14 | MCP channel | No action until the rulite-mcp external-snapshot loader lands (issue #70). When it does: re-validate `mcp/server.json`, re-submit/update the registry listing with the new version | — |
| 15 | Close out | Comment the upgrade issue with: dump version, gate results, Release URL, demo URL, npm status; close it | — |

The production API (data.ai-kit.net) is **not** part of this publish chain:
its data updates flow through `vpic-data.yml` on `main` (weekly ingest,
gates, data commit, dev deploy) under the repo's existing rules.

## 4. Stop-gate summary

| Gate | Failure means | Stop point | Who decides |
| :-- | :-- | :-- | :-- |
| Schema diff (step 2) | Decoder/snapshot code may be incompatible | Before any rebuild | Tony, in the upgrade issue |
| Data gates (step 5) | New dump does not match NHTSA's own SQL/API | Before snapshot build | Process owner; do not waive |
| Snapshot proof (step 7) | Snapshot is not a lossless encoding of the assets | Before PR | Process owner; do not waive |
| Differential decode (step 8, once #72 lands) | Rust decoder diverges from TS decoder | Before PR | Process owner; do not waive |
| Row-count / size anomalies (steps 3, 6) | Possible silent data loss | Before continuing | Reviewer confirms plausibility in the PR |

## 5. Rollback

Everything published is derived and versioned, so rollback is re-pointing,
never rebuilding under pressure:

- **GitHub Release**: releases are immutable and kept. A bad release is
  marked as superseded in its notes and a corrected release is published;
  consumers pin by tag, so nothing moves under them.
- **Web demo**: `gh-pages` is a git branch — redeploy the previous commit
  (`git push` the prior `gh-pages` tree) and the demo is back on the old
  snapshot. Verify the version string on the page after rollback.
- **Snapshot / assets / data**: the data commit on `main` is reverted with
  `git revert` (data and golden fixture together, the convention
  `vpic-data.yml` already prints in its job summary); assets and snapshot
  rebuild deterministically from the reverted TSV.
- **npm**: a published version cannot be unpublished after 72 hours in
  practice — deprecate it (`npm deprecate`) and publish a corrected patch.
  This is why npm is last and optional in the pipeline.
- **API**: not touched by this chain (see §3 note); its rollback is the data
  commit revert above via the existing workflow.

## 6. Reviewer checklist

- [ ] Upgrade issue names the new dump version and posting date from the
      Downloads page
- [ ] Schema diff reviewed; any table/column change has a linked code issue
- [ ] Row-count deltas on decode-critical tables explained in the PR body
- [ ] Data gates (step 5) green, with the parity rate quoted in the PR body
- [ ] Snapshot gates (step 7) green: row-count parity, lookup parity,
      byte-identical regeneration count (x/x files)
- [ ] Differential decode gate (step 8): green, or PR body explicitly says
      "skipped — #72 not landed yet"
- [ ] Snapshot size delta vs the previous release explained
- [ ] Catalog shows the new dump version and row counts
- [ ] Release assets complete (6 files) and `SHA256SUMS` verified after upload
- [ ] Demo verified live on the new version (sample lookup checked)
- [ ] npm status recorded (published version, or "skipped — no auth")
- [ ] `docs/STATUS.md` updated in the same PR

## 7. Time estimates

Estimates from the runs measured on 2026-12-10/11 (spikes, PR #69 CI,
Phase 2 proof). First real upgrade calibrates them; update this table then.

| Step | Estimate |
| :-- | :-- |
| Detection → issue | automatic (workflow run < 2 min) |
| Download dump (72.8 MB) | 1–5 min |
| Ingest to TSV (2,421,618 rows for 2026_11) | 5–15 min |
| Schema + row-count diff | 5–10 min (agent) |
| Build assets (5,345 files) | 2–5 min |
| Data gates (SQL compare + live parity 1,000 VINs) | 10–20 min |
| Build snapshot (31.6 MB) | 1–3 min |
| Snapshot proof gates (parity suite + byte-identical regen) | 5–10 min |
| Catalog/docs updates | 5–10 min (agent) |
| Human review | 15–30 min |
| Release + demo publish + verify | 5–10 min |
| **Total** | **~45–90 min machine/agent + one review pass** |

## 8. Known gaps (not part of this change)

- **No reusable `build-snapshot` workflow yet.** PR #69 added
  `.github/workflows/rulite.yml`, but it is PR-scoped (runs the parity gates
  on changes under `rulite/**`). The monthly upgrade needs the same build as
  a `workflow_call` / `workflow_dispatch` workflow so step 6–7 can run
  unattended on a data branch. Proposed as a follow-up; until then, steps
  6–7 run locally/in CI on the upgrade PR.
- **npm publish needs a human with scope auth** (issue #70); the pipeline
  treats npm as optional so this never blocks an upgrade.
- **MCP registry re-publish** waits on the rulite-mcp external-snapshot
  loader (issue #70).
- **In-Worker rulite** is still blocked by rul-sqlite #111 (store opens at
  ~333 MB RSS vs the 128 MB Worker limit). This runbook's publish chain is
  native + web + API only; nothing here changes that.
