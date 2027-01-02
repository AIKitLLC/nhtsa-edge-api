# Status

Updated in the same pull request as every code or docs change. Last updated: 2027-01-02.

## rul-sqlite v0.6.0 (2027-01-02)

[#97](https://github.com/AIKitLLC/nhtsa-edge-api/issues/97) updates the CLI and WASM pins together. The new CLI reads the previous full snapshot without a rebuild and matches all 304 decode cases. With [#100](https://github.com/AIKitLLC/nhtsa-edge-api/pull/100) merged, the generated wasm32 package also matches all 300 web cases on both the previous and rebuilt exports.

Nine issues and two PRs ([#92](https://github.com/AIKitLLC/nhtsa-edge-api/pull/92) and [#99](https://github.com/AIKitLLC/nhtsa-edge-api/pull/99)) are open. No open milestones or issues marked `status:blocked`.

## Web snapshot decoding (2027-01-02)

[#98](https://github.com/AIKitLLC/nhtsa-edge-api/issues/98) covers Zstd tiles in the packed core and pattern shards. The generated wasm32 package now opens the existing export and matches the 300 TypeScript cases without a model-year override. The same check passes locally with [#99](https://github.com/AIKitLLC/nhtsa-edge-api/pull/99) applied.

Before this PR, 10 issues were open. [#92](https://github.com/AIKitLLC/nhtsa-edge-api/pull/92) and [#99](https://github.com/AIKitLLC/nhtsa-edge-api/pull/99) were open. No open milestones or issues marked `status:blocked`.

## Worker deployment guard (2027-01-01)

[#24](https://github.com/AIKitLLC/nhtsa-edge-api/issues/24) restricts the package deploy scripts to the corresponding GitHub Actions workflow on `main`. The dev and production workflows are unchanged.

Before this PR, 9 issues were open and [#92](https://github.com/AIKitLLC/nhtsa-edge-api/pull/92) was the only open PR. No open milestones or issues marked `status:blocked`.

## vPIC golden replay (2027-01-01)

[#94](https://github.com/AIKitLLC/nhtsa-edge-api/issues/94) fixes the UTC year rollover in the golden test. Replay now uses the parity run's `checkedAt` timestamp. The existing fixture uses the time from [the December 28 report](https://github.com/AIKitLLC/nhtsa-edge-api/actions/runs/52299469487). All 300 records and the live decoder are unchanged.

Before this PR, 10 issues were open and [#92](https://github.com/AIKitLLC/nhtsa-edge-api/pull/92) was the only open PR. No open milestones or issues marked `status:blocked`.

## rulite parity coverage (2026-12-30)

[#87](https://github.com/AIKitLLC/nhtsa-edge-api/issues/87) is open pending review.
The snapshot gate now tracks vPIC data, builders, decoder sources and the golden fixture.
It compares every WMI and make against the assets and adds explicit model years,
a UTC year rollover and range-index tests. No milestone changes or new blockers.

## SEC Form 144 insider sale notices (2026-12-28)

Rebased [#32](https://github.com/AIKitLLC/nhtsa-edge-api/pull/32) (for [#31](https://github.com/AIKitLLC/nhtsa-edge-api/issues/31)) onto `main`: 6,415 cached Form 144 notices covering `2026-10-20` to `2026-12-23` under `data/form144/` (`manifest.json` + daily JSON files), with `GET /api/v1/form144`, `docs/FORM144.md`, and `SEC_USER_AGENT` override (default `contact@ai-kit.net`, removing the personal email from code and docs).

The [Quickstart](../README.md#quickstart) in the README shows the single and batch VIN decode calls for [#38](https://github.com/AIKitLLC/nhtsa-edge-api/issues/38).

## Compare labels + packed core (2026-12-11)

[#81](https://github.com/AIKitLLC/nhtsa-edge-api/issues/81) stacks on the web full-decode PR (#80) and fixes two defects it left behind. (1) The legacy `diffVinFields` in the demo's `prompt-ai.js` hardcoded `Model`/`ModelYear` as not comparable (a lookups-era label) on every surface still calling it — the Prompt-API `compare_with_live` tool and the old compare test — and the generic live-missing branch of `diffFullFields` marked every key a subset source omitted as NOT COMPARABLE (81 fields mislabelled on the Tesla VIN against the ~66-key production record). `diffVinFields` is deleted (zero shipped callers); live-missing keys now report the separate `not_returned_by_source` status, and NOT COMPARABLE is exactly the 8 keys FIELD_TRUTH names (7 private NCSA fields + `PlantAddress`, each with its reason). (2) `export-web` now emits web snapshot v3: the 132 core files packed into `core.bin` (8,851,794 B) + `core_index.bin` (3,638 B), files.json v3, `core/MANIFEST` still standalone for the version peek; bucket emission stays behind `NHTSA_RULITE_EXPORT_WEB_KEEP_BUCKETS=1` and the demo loader selects packed purely from `files.json`. Measured on dump `vPICList_lite_2026_11` from the updated build: snapshot tree 135 files -> 6, boot fetches ~134 -> 5, total bytes 54,912,525 -> 54,925,164 (+12,639: index + standalone MANIFEST + v3 manifest fields); every core.bin slice sha256-matches its source bucket and patterns.bin/patterns_index.bin are byte-identical to the v2 export; packed vs bucketed decode 0 differing fields over 1,860 fields x 12 VINs with pattern shard fetches unchanged (21 total); Tesla `5YJ3E1EA7KF317000` compares Model MATCH ("Model 3") and ModelYear MATCH ("2019") vs live vPIC (147/147 comparable match, 0 differs, 5 VINs in the migrated compare suite); WASM parity test stages the core from core.bin and stays byte-identical to native. No gh-pages deploy in this PR — the demo deploy happens after merge. Review and merge are pending (never merge without Tony's approval).

## Web full decode + field truth (2026-12-11)

[#79](https://github.com/AIKitLLC/nhtsa-edge-api/issues/79) stacks on the decoder PR (#73) and takes the full decode to the web demo, eliminating the vague "not comparable" labels for `ModelYear`/`Model`. New: `docs/FIELD_TRUTH.md` (per-field truth table for all 161 vPIC elements + 4 synthetic keys, generated from a measured 11-VIN live comparison), a native `export-web` CLI (web snapshot v2: core 8,851,794 B + per-schema pattern shards — 25,374 shards, 44,534,995 B total, 1,522,449 B binary index — fetched lazily per VIN over HTTP Range, median shard 1,173 B), the `rulite/wasm/` crate (native decoder compiled to WASM over an in-memory snapshot: `Snapshot::from_tables` / `with_patterns`; `planned_schema_ids` extracted from `decode_vin` so shard staging follows the decoder's own candidate-year plan), and the upgraded demo (full-decode panel, all-field compare with per-field MATCH / DIFFERS / NOT COMPARABLE + specific reason, Prompt-API `decode_vin_full` tool). Measured evidence: 11 VINs × 155 keys vs live vPIC — 1,617 match, 1 format-only, 0 differs, 88 not comparable (7 private NCSA fields + `PlantAddress`, reasons in FIELD_TRUTH); WASM decode byte-identical to native on the parity test; native suite incl. the 300-VIN differential stays green. Demo deployed to GitHub Pages as in prior rounds. Review and merge are pending (never merge without Tony's approval). Note: `rulite/wasm/` and `rulite/wasm/demo/` share paths with PR #77 — this branch's versions supersede on merge; `export-web` supersedes `rulite/scripts/make-web-snapshot.py` for the v2 layout.

## rulite VIN decoder (2026-12-11)

[#72](https://github.com/AIKitLLC/nhtsa-edge-api/issues/72) stacks on the rulite snapshot PR (#68) and turns the snapshot into a complete offline VIN decoder. A build-time `ranges` index (434,901 entries, new table) replaces the linear scans on every decode-path lookup (WMI lookup 60.3 µs -> ~3–4 µs measured; patterns-per-schema is now an O(1) block read, cost bound by materializing the block). Six decode-completeness additions (tables `error_codes`, `conversions`, `spec_schemas`, `schemas`, `core_meta`, plus decoder columns/flags on existing tables) grow the snapshot to 23 tables, 3,998,006 rows, 32,964,129 live bytes. `spVinDecode` is ported to Rust in `rulite/src/decode/` (modules mirroring `src/vpic/` 1:1) and exposed as `nhtsa-rulite decode <VIN>` — fully offline, output identical in shape to the TS `DecodeResult`. Proof is gated: `rulite/tests/decode_parity.rs` compares Rust vs TS decoders field-by-field over the repo's 300-VIN golden fixture at a fixed clock — 0 differences on dump `vPICList_lite_2026_11`; the TS reference is generated by `rulite/scripts/decode-golden.ts`. Decode end-to-end p50 0.53 ms vs TS 2.06 ms (same machine, same fixture; method and full tables in `docs/TUTORIAL_VIN_DECODER.md`). Pattern factoring (spike V4) was measured (-10.0% on the patterns table) and not adopted — probe kept as `rulite/examples/factor_probe.rs`. In-Worker use still blocked by rul-sqlite #111 (open loads all columns, ~275 MB RSS); the catalog gains the `decode` operation and the new tables. Worker code and routes are unchanged. Review and merge are pending (never merge without Tony's approval).

## rulite snapshot (2026-12-11)

[#68](https://github.com/AIKitLLC/nhtsa-edge-api/issues/68) adds an experimental, additive native rulite (rul-sqlite) snapshot of the whole vPIC dataset under `rulite/`: a `build_snapshot` builder (JSON assets -> compressed-column snapshot, 31,630,023 live bytes vs 143,330,807 B of JSON assets, measured), a small CLI (`nhtsa-rulite`), and an agent catalog (`rulite/catalog.json` + `rulite/CATALOG.md`) describing every table's WHY/WHAT/HOW in the rulite-mcp catalog-entry shape. System doc: `docs/RULITE.md`. Parity is gated in `rulite/tests/parity.rs` (row counts and sampled lookup parity against the JSON assets) and run by a new path-scoped `rulite` workflow. Not a decode: pattern selection stays in `src/vpic/decode-core.ts`; MCP registration is manifest-only until rulite-mcp gains an external-snapshot loader; in-Worker use is blocked by rul-sqlite #111. Worker code and routes are unchanged. Review and merge are pending (never merge without Tony's approval).

## This pull request (2026-12-11)

Documents the distribution channels for the rulite VIN decoder ([#70](https://github.com/AIKitLLC/nhtsa-edge-api/issues/70)): adds `docs/DISTRIBUTION.md` (channel table with live URLs and honest statuses), the prepared MCP Registry listing `mcp/server.json` (schema-valid), and a README section pointing at the demo, the release, and the MCP channel. Docs only: no Worker code, workflow, or permission change; nothing is deployed by this pull request — the GitHub Pages demo (branch `gh-pages`) and release `v0.1.0-rulite` were published under #70 and are verified live as of 2026-12-11. npm publish and the MCP Registry submission remain blocked as recorded in `docs/DISTRIBUTION.md` (npm auth; the rulite-mcp external-snapshot loader in AIKitLLC/rul-sqlite). A second commit on this branch extends the channel table: jsDelivr/githack/statically CDNs over the `gh-pages` files and the Homebrew tap (AIKitLLC/homebrew-tap) verified live 2026-12-11; GHCR/Docker and the automated release pipeline are in #77; Hugging Face dataset/Space files are prepared and wait on an HF token.
## This pull request (2026-12-11)

Adds the monthly vPIC upgrade process for the rulite chain, for [#74](https://github.com/AIKitLLC/nhtsa-edge-api/issues/74): `docs/UPGRADE_MONTHLY.md` (runbook: NHTSA release-cadence evidence, pipeline, stop gates, rollback, reviewer checklist, time estimates) and `.github/workflows/monthly-vpic-check.yml` (polls the NHTSA Downloads page on the 12th and 19th of each month; opens one issue when a dump newer than `data/vpic/manifest.json` appears; never publishes). No decoder, data, or deploy change. The rulite issues [#68](https://github.com/AIKitLLC/nhtsa-edge-api/issues/68), [#70](https://github.com/AIKitLLC/nhtsa-edge-api/issues/70), and [#72](https://github.com/AIKitLLC/nhtsa-edge-api/issues/72) are tracked by their own pull requests (#69, #71, #73), which update this file on their branches.

## vPIC conversion coverage (2026-12-06)

[#51](https://github.com/AIKitLLC/nhtsa-edge-api/issues/51) is addressed by direct unit tests for conversion output, existing targets, invalid formulas, provenance truncation, and the single-call cursor boundary. This is test coverage only; decoder behavior, data assets, and milestones are unchanged. Review and merge are pending.

## This pull request (2026-12-05)

Adds a pointer in `AGENTS.md` to the public ArcadeAttest repository, pinned at commit `1ee3049faa6b3b6dfc5f5cf1cab5ad0d32006964`. Docs only: no workflow, trigger, or permission change.

Figures are from the GitHub API (application programming interface) for `AIKitLLC/nhtsa-edge-api` on that date. Default branch: `main`. `main` is `ec9b1e1` (merge of #26, the EPA fuel-economy dataset). The last vPIC data commit is `683b4f4` (`vPICList_lite_2026_10`, live parity 92.30%). The strict parity rate is the `exactRate` in the [vPIC data refresh job summary](https://github.com/AIKitLLC/nhtsa-edge-api/actions/workflows/vpic-data.yml).

[NHTSA](https://www.nhtsa.gov/) is the National Highway Traffic Safety Administration. [vPIC](https://vpic.nhtsa.dot.gov/) is NHTSA's Product Information Catalog and Vehicle Listing. A [VIN](https://www.nhtsa.gov/vin-decoder) is a vehicle identification number.

## Open issues

Nine issues are open. None use `status:blocked`. Milestone fields are empty because no milestone exists on the repository yet. Issues #7, #9, #20, #27, and #29 are closed (#9 by #26, #20 by #21, #27 by #28, #29 by #30).

| Issue | Labels | Proposed milestone |
| :-- | :-- | :-- |
| [#70](https://github.com/AIKitLLC/nhtsa-edge-api/issues/70) Distribute the rulite VIN decoder: WASM web demo, release, npm, MCP registry | `type:docs` | none |
| [#68](https://github.com/AIKitLLC/nhtsa-edge-api/issues/68) Add native rulite snapshot of the vPIC dataset (build + CLI + agent catalog) | none | none |
| [#24](https://github.com/AIKitLLC/nhtsa-edge-api/issues/24) Mandatory CI/CD deploy; no deploys from a local machine | `priority:p0` | none |
| [#68](https://github.com/AIKitLLC/nhtsa-edge-api/issues/68) Native rulite snapshot of the vPIC dataset (build + CLI + agent catalog) | `type:feature`, `area:data` | none |
| [#72](https://github.com/AIKitLLC/nhtsa-edge-api/issues/72) Port spVinDecode to the rulite snapshot: ranges index, offline Rust decoder, differential proof | `type:feature`, `area:data` | none |
| [#79](https://github.com/AIKitLLC/nhtsa-edge-api/issues/79) Full VIN decode on the web (lazy pattern shards) + per-field truth table (FIELD_TRUTH) | `type:feature`, `area:data` | none |
| [#81](https://github.com/AIKitLLC/nhtsa-edge-api/issues/81) Web demo: stale not-comparable labels (legacy diffVinFields) + 135-file snapshot — pack core into core.bin | `type:bug`, `area:data` | none |
| [#74](https://github.com/AIKitLLC/nhtsa-edge-api/issues/74) Monthly vPIC upgrade process for the rulite chain: runbook + new-dump check workflow | `type:docs`, `area:pipeline` | none |
| [#31](https://github.com/AIKitLLC/nhtsa-edge-api/issues/31) Add SEC Form 144 insider sale notices dataset | `type:feature`, `area:routes`, `area:pipeline`, `area:data`, `status:in-progress`, `priority:p2` | M3 Further public datasets |
| [#22](https://github.com/AIKitLLC/nhtsa-edge-api/issues/22) Follow-ups from Security review of #21 (non-blocking) | none | none |
| [#8](https://github.com/AIKitLLC/nhtsa-edge-api/issues/8) Bundle an offline copy of NHTSA safety recalls | `type:feature`, `area:pipeline`, `area:routes`, `status:ready`, `priority:p2` | M2 Dataset completeness |
| [#10](https://github.com/AIKitLLC/nhtsa-edge-api/issues/10) Add NHTSA complaints and [NCAP](https://www.nhtsa.gov/ratings) (New Car Assessment Program) crash-test ratings | `type:feature`, `area:enrichment`, `status:ready`, `priority:p2` | M2 Dataset completeness |
| [#11](https://github.com/AIKitLLC/nhtsa-edge-api/issues/11) Add [United Kingdom](https://www.gov.uk/) [DVSA](https://www.gov.uk/government/organisations/driver-and-vehicle-standards-agency) (Driver and Vehicle Standards Agency) [MOT](https://www.gov.uk/getting-an-mot) (Ministry of Transport test) history | `type:feature`, `area:enrichment`, `status:ready`, `priority:p2` | M3 Further public datasets |
| [#12](https://github.com/AIKitLLC/nhtsa-edge-api/issues/12) Add the Australian Green Vehicle Guide | `type:feature`, `area:enrichment`, `status:ready`, `priority:p2` | M3 Further public datasets |
| [#13](https://github.com/AIKitLLC/nhtsa-edge-api/issues/13) Add [Euro NCAP](https://www.euroncap.com/) ratings | `type:feature`, `area:enrichment`, `status:ready`, `priority:p2` | M3 Further public datasets |
| [#14](https://github.com/AIKitLLC/nhtsa-edge-api/issues/14) Refresh the parity figure in `HANDOFF.md` | `type:docs`, `area:docs`, `status:ready`, `priority:p2` | none |

Euro NCAP in #13 is a separate program from NHTSA NCAP in #10.

No open issue tracks `POST /rapid/v1/batch`. Three ready-to-file issues (secret configuration, console import, acceptance tests) are written verbatim in `docs/RAPIDAPI.md`; this agent has no GitHub issue write access, so they are not filed yet. This pull request does not close #8 or #9: recalls and fuel on that route are still live lookups, not bundled datasets.

## Open pull requests

| Pull request | Branch | Linked issue |
| :-- | :-- | :-- |
| [#69](https://github.com/AIKitLLC/nhtsa-edge-api/pull/69) Native rulite snapshot of the vPIC dataset — build, CLI, agent catalog | `feat/rulite-native-snapshot` | #68 |
| This pull request: distribution docs + MCP Registry listing | `feat/rulite-distribution` | #70 |
| [#23](https://github.com/AIKitLLC/nhtsa-edge-api/pull/23) Add a RapidAPI proxy batch route | `cursor/rapidapi-proxy-route-d053` | none (no matching open issue; draft) |
| [#32](https://github.com/AIKitLLC/nhtsa-edge-api/pull/32) Add SEC Form 144 insider sale notices dataset | `feat/form144-insider-sale-notices` | #31 |

Merged, not open: [#30](https://github.com/AIKitLLC/nhtsa-edge-api/pull/30) (STATUS and README layout after the EPA dataset; closes #29), [#26](https://github.com/AIKitLLC/nhtsa-edge-api/pull/26) (full EPA / DOE fuel-economy dataset at `/api/v1/fuel-economy`; closes #9; not on production yet: the last production deploy was `d3d1c28`, 2026-10-29), [#28](https://github.com/AIKitLLC/nhtsa-edge-api/pull/28) (leak check on the hub and in README; #27), [#25](https://github.com/AIKitLLC/nhtsa-edge-api/pull/25) (Pwned Passwords range at `/api/v1/leak/password/range/{prefix}`; email lookup written but not mounted; deployed to production 2026-10-29), [#17](https://github.com/AIKitLLC/nhtsa-edge-api/pull/17) (STATUS refresh), [#21](https://github.com/AIKitLLC/nhtsa-edge-api/pull/21) (data.gov key stays on its hosts, proxy cache bypass closed; closes #20), #19 (drop personal workers.dev hostname), #18 (known-renames allowlist for the parity gate), [#6](https://github.com/AIKitLLC/nhtsa-edge-api/pull/6) (agent standards, closes #7), #16, #5, #4, #3, #2, #1.

## Labels

Standards labels are on the repository, alongside the original GitHub defaults (`bug`, `documentation`, `duplicate`, `enhancement`, `good first issue`, `help wanted`, `invalid`, `question`, `wontfix`). Nothing was deleted.

`type:feature`, `type:bug`, `type:chore`, `type:docs`, `area:vpic`, `area:routes`, `area:services`, `area:enrichment`, `area:validation`, `area:pipeline`, `area:data`, `area:platform`, `area:docs`, `status:ready`, `status:in-progress`, `status:in-review`, `status:blocked`, `priority:p0`, `priority:p1`, `priority:p2`.

`area:*` matches the modules in `docs/ARCHITECTURE.md`, plus `area:docs` for `docs/`, `README.md`, and `HANDOFF.md`.

## Milestones

None exist. The milestones list for this repository was empty on 2026-10-15. The plan, not yet created:

| Milestone | What it covers | Issues to assign when it exists |
| :-- | :-- | :-- |
| M1 Foundation | Offline vPIC decoder, dataset hub, weekly git-tracked data, dev deploy. Shipped on `main`. | none open |
| M2 Dataset completeness | Hub datasets that are partial or planned: offline recalls, complaints and NCAP (full fuel economy shipped in #26) | #8, #10 |
| M3 Further public datasets | Sources named in `HANDOFF.md`: United Kingdom DVSA MOT history, Australian Green Vehicle Guide, Euro NCAP; plus SEC Form 144 (#31) | #11, #12, #13, #31 |

## CI

Pull requests run two workflows. A green check means the job ran and finished with conclusion `success`. A skipped job does not count.

| Workflow | What it runs | Permissions |
| :-- | :-- | :-- |
| [CI](.github/workflows/ci.yml) | Typecheck, Vitest on the real vPIC data, dry-run Worker bundle | `contents: read` |
| [Architecture](.github/workflows/architecture.yml) | arcade-agent 0.4.1, action commit `2fde72bcf6cd1f861b8f25b09c0a1d7bc83b820d`, report only (`continue-on-error: true`) | `contents: read`, `actions: read` |

Checks for `cursor/security-hardening-a411` start when that branch is pushed. They are not copied into this file until they finish. The last recorded runs below are from commit `7096f27` (rebased onto `aa309df`, 2026-10-15):

| Check | Result | Run |
| :-- | :-- | :-- |
| [CI](https://github.com/AIKitLLC/nhtsa-edge-api/actions/runs/38750177874) | `success`. Checkout, install, asset build, typecheck, tests, and dry-run bundle each finished `success`. None were skipped. | 38750177874 |
| [Architecture](https://github.com/AIKitLLC/nhtsa-edge-api/actions/runs/38750177950) | `success`. The analyze step finished `success` in 34 seconds. | 38750177950 |
| vPIC data refresh and dev deploy | `cancelled` during the SQL comparison step. The dev-deploy job never started, so nothing was deployed. | 38750169916 |

The refresh workflow starts on a push that changes `src/**`. The rebase did that relative to the previous branch tip. Cancelling it from this agent returned HTTP 403; the run still ended `cancelled` before deploy. A docs-only commit does not match those paths, so it does not start that workflow again.

Primary arcade-agent result on that run (algorithm `pkg`): 212 entities, 219 edges, 8 components, balanced score 0.6219, RCI (cohesive interactions) 0.6530. No baseline artifact exists on `main`, so there is no drift delta yet. The job log is the report.

Checks on the first push of `cursor/rapidapi-proxy-route-d053` (2026-10-22): CI `success` (typecheck, tests, dry-run bundle) and Architecture `success`. Checks for later pushes are not copied into this file until they finish.

Deploy production and the Cloudflare check workflow do not run on this pull request. This change does not deploy and does not set `RAPIDAPI_PROXY_SECRET`.

## Known blockers

- No issue is `status:blocked`.
- Rulite distribution follow-ups (#70): npm publish waits on npm auth for the `@aikitstudio` scope; the MCP Registry submission waits on that plus the rulite-mcp external-snapshot loader in AIKitLLC/rul-sqlite; crates.io waits on publishing the rul-sqlite crates there first; Hugging Face waits on an HF token; GHCR's first push runs in CI via #77. Live since 2026-12-11: the Pages demo, release `v0.1.0-rulite`, jsDelivr/githack/statically CDNs, and the Homebrew tap. Details and the prepared artifacts are in `docs/DISTRIBUTION.md`.
- Milestones are not created, so #8 through #13 are not on a milestone yet.
- Production deploy stays manual. Agents do not deploy, do not run `wrangler login`, and do not read or write Cloudflare secrets, including `DATA_GOV_API_KEY`, `RAPIDAPI_PROXY_SECRET`, `CLOUDFLARE_API_TOKEN`, and `CLOUDFLARE_ACCOUNT_ID`.
- `HANDOFF.md` says the unbound [D1](https://developers.cloudflare.com/d1/) database `nhtsa-db` can be deleted. D1 is Cloudflare's relational database. That is a Cloudflare account change. Agents do not do it.

## Next steps

1. Security review of draft #23 before it leaves draft. Do not merge or deploy before that. `RAPIDAPI_PROXY_SECRET` stays unset until a person sets it. #21 is merged; its follow-ups are in #22.
2. File the three ready-to-file issues in `docs/RAPIDAPI.md` (secret configuration, console import, acceptance tests).
3. Create milestones M1, M2, and M3, then assign #8–#10 to M2 and #11–#13 to M3.
4. Close #14 when Tony accepts the job-summary link in `HANDOFF.md` in place of a frozen parity percentage.
5. Leave deploy and secrets alone.
