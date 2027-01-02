# AI Kit Data

[![Architecture report: arcade-agent](https://img.shields.io/badge/architecture%20report-arcade--agent-4c6ef5)](https://github.com/tuannx/arcade-agent-action)

US public data at the edge, served at **https://data.ai-kit.net** from **Cloudflare Workers**.
The site is a hub of datasets; the first one is NHTSA's vehicle database (vPIC), decoded
**offline** inside the Worker. The repository, Worker and package keep the name
`nhtsa-edge-api` (renaming a Worker would create a new one and break its URLs).

| Dataset | Status |
| :-- | :-- |
| NHTSA vehicle identification (vPIC) | Live, served from bundled data |
| NHTSA safety recalls | Partial: proxied to NHTSA and cached |
| EPA / DOE fuel economy and electric range | Live: every EPA record by year and make in `/api/v1/fuel-economy`; model-level data also in `/api/v1/vin/:vin/unified` |
| NHTSA complaints and crash test ratings | Planned |
| Leaked password check ([Have I Been Pwned](https://haveibeenpwned.com/Passwords)) | Partial: password range proxied to Pwned Passwords; email lookup planned |

The status list of the site lives in `src/routes/landing/hub.ts`; a dataset is only "Live" when
its data is served from this Worker.

## Quickstart

Switching a vPIC client over only changes the host. Each call below returns one object per VIN;
the samples are trimmed to four fields with `jq` (the real rows carry about 150 fields).

```sh
# Decode one VIN against this Worker
curl -s "https://data.ai-kit.net/vehicles/DecodeVinValues/1HGCM82633A004352?format=json" \
  | jq -c '{Count,Results:[.Results[0]|{VIN,Make,Model,ModelYear}]}'
# {"Count":1,"Results":[{"VIN":"1HGCM82633A004352","Make":"HONDA","Model":"Accord","ModelYear":"2003"}]}

# The same call against NHTSA's vPIC: only the host and the /api prefix differ
curl -s "https://vpic.nhtsa.dot.gov/api/vehicles/DecodeVinValues/1HGCM82633A004352?format=json"

# Decode several VINs in one POST: VINs separated by ";", an optional ",<model year>" per entry
curl -s -X POST "https://data.ai-kit.net/vehicles/DecodeVINValuesBatch/" \
  -d "format=json" -d "data=1HGCM82633A004352;5YJ3E1EB1NF000001" \
  | jq -c '{Count,Results:[.Results[]|{VIN,Make,Model,ModelYear}]}'
# {"Count":2,"Results":[{"VIN":"1HGCM82633A004352","Make":"HONDA","Model":"Accord","ModelYear":"2003"},{"VIN":"5YJ3E1EB1NF000001","Make":"TESLA","Model":"Model 3","ModelYear":"2022"}]}
```

A batch takes up to 50 entries per request (the [batch page](https://data.ai-kit.net/batch) splits larger lists for you).

## VIN decoder (vPIC)

- Decodes full and partial VINs **without calling NHTSA**: a TypeScript port of vPIC's
  own `spVinDecode` runs over the official monthly vPIC dump, bundled with the worker as
  static assets.
- **Drop-in compatible** with `vpic.nhtsa.dot.gov/api`: `DecodeVinValues`, `DecodeVin`
  and `DecodeVINValuesBatch` return the same JSON shape; all other vPIC endpoints and the
  recalls API are proxied and cached.
- **Verified against the live API**: every data update is gated by a field-by-field
  comparison of 1,000 VINs with the live vPIC API (see [Accuracy](#accuracy)).
- **Verified against NHTSA's own SQL**: the dump is restored unchanged in PostgreSQL and
  its decode functions are compared with the port on every data update; defects found in
  the dump are documented and, where the live API shows the right answer, fixed
  ([NHTSA errata](docs/NHTSA-ERRATA.md)).
- **Weekly data updates committed to git**: data and its expected results change in one
  commit, so an update can be reviewed and reverted like code.
- **Documented**: [OpenAPI 3.1](https://data.ai-kit.net/openapi.json), a rendered
  [API reference](https://data.ai-kit.net/docs), a [batch page](https://data.ai-kit.net/batch)
  (paste or upload up to 500 VINs, download CSV) and `/llms.txt` for agents. API requests are
  limited to 120 per minute per client and location (HTTP 429 with `Retry-After`).
  If the rate-limiter binding is missing or errors, the API fails closed with HTTP 503 and `Retry-After`.
- **Honest comparison** with vPIC and with bundled-library approaches such as Corgi:
  [docs/COMPARISON.md](docs/COMPARISON.md).

## The same dataset, offline: rulite snapshot & clients

The vPIC dataset also ships as a [rulite](https://github.com/AIKitLLC/rul-sqlite)
compressed snapshot (31,630,023 bytes for all 17 tables, vs 143 MB of JSON assets),
with channels that need no API at all — see
[docs/DISTRIBUTION.md](docs/DISTRIBUTION.md) for the full channel map and statuses:

- **In the browser, zero API calls**: the
  [live WASM demo](https://aikitllc.github.io/nhtsa-edge-api/) loads a 4.46 MB
  web snapshot once and answers VIN lookups locally.
- **Native**: CLI + snapshots in
  [release `v0.1.0-rulite`](https://github.com/AIKitLLC/nhtsa-edge-api/releases/tag/v0.1.0-rulite)
  (pre-release; the code is [#69](https://github.com/AIKitLLC/nhtsa-edge-api/pull/69)).
- **For agents**: an MCP channel over the same snapshot (catalog ready,
  registry listing prepared in [`mcp/server.json`](mcp/server.json)).

---

## Client examples

Runnable TypeScript and Python examples live in [`examples/`](examples/). No API key is required; see [examples/README.md](examples/README.md).

## Endpoints

### Offline decoding

| Method | Endpoint | Response |
| :-- | :-- | :-- |
| `GET` | `/api/v1/vin/:vin[?modelyear=YYYY]` | Clean JSON: typed headline fields + every decoded attribute |
| `GET` | `/vehicles/DecodeVinValues/:vin?format=json[&modelyear=YYYY][&clean=true]` | vPIC `DecodeVinValues` (flat) |
| `GET` | `/vehicles/DecodeVin/:vin?format=json[&clean=true]` | vPIC `DecodeVin` (one row per variable) |
| `POST` | `/vehicles/DecodeVINValuesBatch/` (form: `format=json`, `data=VIN[,year];…`, max 50) | vPIC batch |
| `GET` | `/api/v1/makes` | All makes (`vpic.Make`) |
| `GET` | `/api/v1/models?make=:make` | Models of a make (`vpic.Make_Model`) |

List all makes:

```sh
curl -fsS 'https://data.ai-kit.net/api/v1/makes'
```

```json
{
  "success": true,
  "data": [{"id": 474, "name": "Honda"}, {"id": 448, "name": "Toyota"}],
  "source": "LOCAL_VPIC"
}
```

List models for Honda:

```sh
curl -fsS 'https://data.ai-kit.net/api/v1/models?make=honda'
```

```json
{
  "success": true,
  "data": [{
    "makeId": 474,
    "make": "Honda",
    "count": 361,
    "models": [{"id": 1861, "name": "Accord"}, {"id": 1863, "name": "Civic"}]
  }],
  "source": "LOCAL_VPIC"
}
```

Both response samples omit metadata and show two list entries. The model count is for the full list in that data release.

`/api/vehicles/...` works as well as `/vehicles/...`, and paths are case-insensitive like
vPIC's. VINs may be partial (3–17 characters) and may contain `*` wildcards.
`clean=true` (or `compact=true`) drops empty and `Not Applicable` values.

Offline responses carry `X-Decode-Source: LOCAL_VPIC` and `X-Vpic-Data-Version`
(e.g. `vPICList_lite_2026_11`). The Worker sends `Cache-Control: public, max-age=86400,
stale-while-revalidate=604800` on offline decodes. Note: **data.ai-kit.net is currently served
through the ai-kit.net edge proxy, which overrides this with `Cache-Control: no-store` and
`CDN-Cache-Control: no-store`**, so responses from the public hostname are not cached today.

<details>
<summary>Sample <code>GET /api/v1/vin/1HGCM82633A004352</code></summary>

```json
{
  "success": true,
  "data": {
    "vin": "1HGCM82633A004352",
    "make": "HONDA",
    "makeId": 474,
    "model": "Accord",
    "modelId": 1861,
    "modelYear": 2003,
    "trim": "EX-V6",
    "series": null,
    "manufacturer": "AMERICAN HONDA MOTOR CO., INC.",
    "manufacturerId": 988,
    "vehicleType": "PASSENGER CAR",
    "bodyClass": "Coupe",
    "doors": 2,
    "driveType": null,
    "engineCylinders": 6,
    "displacementL": 2.998832712,
    "engineHp": 240,
    "fuelType": "Gasoline",
    "electrificationLevel": null,
    "plantCountry": "UNITED STATES (USA)",
    "plantState": "OHIO",
    "plantCity": "MARYSVILLE",
    "errorCodes": [0],
    "errorText": "0 - VIN decoded clean. Check Digit (9th position) is correct",
    "isCleanDecode": true,
    "suggestedVin": null,
    "attributes": { "DisplacementCC": "2998.832712", "EngineModel": "J30A4", "...": "..." }
  },
  "source": "LOCAL_VPIC",
  "dataVersion": "vPICList_lite_2026_09",
  "decodeMs": 2.11,
  "timestamp": "2026-09-27T14:15:15.323Z"
}
```
</details>

### Other

| Method | Endpoint | Notes |
| :-- | :-- | :-- |
| `GET` | `/` | Browsers: the datasets hub. API clients: health JSON (`status`, `dataVersion`; 503 if the data assets are unreadable) |
| `GET` | `/health` | Health JSON, always |
| `GET` | `/vpic` | The live VIN decoder page |
| `GET` | `/api/v1/fuel-economy?year=&make=[&model=]` | EPA / DOE FuelEconomy.gov records (MPG, MPGe, electric range, CO2, fuel cost) from a bundled copy of `vehicles.csv`; no call to FuelEconomy.gov. 404 when nothing matches |
| `GET` | `/api/v1/form144[?ticker=][&cik=][&from=][&to=][&limit=]` | SEC Form 144 insider sale notices (who intends to sell, shares, market value, approximate sale date) from a bundled EDGAR cache; the response states the cached window. Guide: [docs/FORM144.md](docs/FORM144.md) |
| `GET` | `/api/v1/vin/:vin/unified[?epa=false&eu=false]` | Offline decode + US EPA FuelEconomy.gov (EV range, MPGe, motor) + EU RDW (type approval, masses). Enrichments are model-level, not VIN-specific; a failed enrichment leaves its section `null` and the response uncached |
| `GET` | `/api/v1/vin/:vin/compare` | Offline decode vs live vPIC, field by field (cached 24 h) |
| `GET` | `/api/v1/recalls/:vin` | Recalls for a 17-character VIN (proxied to `api.nhtsa.gov`, cached 6 h) |
| `GET` | `/vehicles/*` | Allowlisted vPIC endpoints, including `*Extended` decodes (proxied, cached). Other paths are HTTP 400 |
| `GET` | `/recalls/*` | Allowlisted recalls endpoints (`recallsByVehicle`, `recallsByVin`), cached. Other paths are HTTP 400 |

### Leak check

| Method | Endpoint | Notes |
| :-- | :-- | :-- |
| `GET` | `/api/v1/leak/password/range/:prefix` | First 5 hex characters of a password's SHA-1. Returns HIBP's `SUFFIX:COUNT` lines as `text/plain`, padded with zero-count lines so the response size does not reveal the prefix (cached 24 h). No key; the password never leaves the client |

```bash
# Is "password" in a breach? SHA-1 = 5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8
curl -s https://data.ai-kit.net/api/v1/leak/password/range/5BAA6 | grep -i 1E4C9B93F3F0682250B6CF8331B7EE68FD8
# 1E4C9B93F3F0682250B6CF8331B7EE68FD8:52372427
```

An email breach lookup (`src/routes/v1/leak-email.ts`, paid HIBP API) is written and tested but not
mounted until an HIBP API key is in place.

Proxied endpoints forward only known query parameters, so extra parameters cannot bypass
the cache. The Cache API is a no-op on `*.workers.dev`; attach a custom domain (or enable
the optional KV cache) for caching of proxied responses. Offline decoding does not
depend on it.

### RapidAPI proxy

`POST /rapid/v1/batch` is separate from the public endpoints above. A request is accepted
only when the `X-RapidAPI-Proxy-Secret` header matches the Worker secret
`RAPIDAPI_PROXY_SECRET`. A missing or wrong header is HTTP 403. The secret is not in
`wrangler.jsonc` and has no default. `X-RapidAPI-User` and `X-RapidAPI-Subscription` are
written to the Worker log and are not used for access control.

The JSON body is `{ "vins": [{ "vin": "...", "modelYear": 2022 }] }`. The default limit
is 100 VINs (the public batch endpoint stays at 50). Set the plain var `RAPIDAPI_BATCH_MAX`
to another integer; values above 200 are clamped to 200. Each item is an offline decode.
When `api.nhtsa.gov` returns campaigns for a 17-character VIN, they are included.
When FuelEconomy.gov matches the decoded make, model, and year, those figures are included.
If a source does not answer, that section is empty and the decode is still returned.

The import file for the proxy routes is [`openapi/rapidapi.json`](openapi/rapidapi.json)
(OpenAPI 3.0.3). It is not served at `/openapi.json`. Full integration steps, acceptance
tests, and ready-to-file issues: [`docs/RAPIDAPI.md`](docs/RAPIDAPI.md).

Local development reads gitignored `.dev.vars` (do not commit it):

```
RAPIDAPI_PROXY_SECRET=replace-with-the-proxy-secret
RAPIDAPI_BATCH_MAX=100
```

Changing a Worker secret publishes a version. Coordinate secret changes with the
maintainer through the approved deployment process, first for dev and separately
for production. The deployment workflows do not provision this secret.

Use the same value RapidAPI is configured to send in `X-RapidAPI-Proxy-Secret`. This
repository does not contain that value.

---

## Accuracy

`scripts/vpic/parity.ts` decodes a deterministic set of 1,000 VINs (real VINs from the
dump, VINs built from real model patterns, and error cases) and compares **every field**
with the live `DecodeVINValuesBatch` API.

The strict rate is the `exactRate` printed in the
[vPIC data refresh job summary](https://github.com/AIKitLLC/nhtsa-edge-api/actions/workflows/vpic-data.yml)
(and in that run's data commit message). The weekly gate passes when the strict matches
plus the known-renames allowlist meet `VPIC_PARITY_MIN` (default 85%). The strict rate
moves when NHTSA edits data after the dump is published. Details: [docs/DATA.md](docs/DATA.md).

---

## Development

For your own Cloudflare account, see the [self-hosting guide](docs/SELF-HOSTING.md).

Requirements: Node.js ≥ 18, pnpm, and [Bun](https://bun.sh) for the data scripts.

```bash
pnpm install
pnpm build:data      # data/vpic -> build/assets (≈15 s)
pnpm dev             # http://localhost:8787
pnpm typecheck       # worker + scripts
pnpm test            # unit + route tests on the real data, golden test vs recorded live results
pnpm parity -- --size=200   # compare with the live API (needs internet)
```

Project layout:

```
src/
  vpic/                 port of vpic.spVinDecode (one file per source function/step)
    decode.ts           spvindecode: model-year passes, best pass, final values
    decode-core.ts      spvindecode_core: one pass
    decode-errors.ts    spvindecode_errorcode
    keys.ts             pattern keys (LIKE / regex / valid characters)
    vin-functions.ts    WMI, descriptor, check digit, model year
    vehicle-spec.ts     vehicle spec step
    conversions.ts      unit conversions, evaluated with tsql-decimal.ts
    store.ts            asset access (+ worker-store.ts for the ASSETS binding)
    format.ts           vPIC response shapes; v1-format.ts: clean v1 shape
  epa/                  bundled EPA / DOE fuel-economy data: reads one asset per model year and make
  routes/               v1 API (incl. fuel-economy), vPIC drop-in (vpic-decode.ts offline, vpic-proxy.ts), recalls, rapid.ts
    landing/            site pages: hub, VIN decoder, batch, API docs
    openapi/            openapi.json and llms.txt
  services/             upstream fetch, cache, multi-source resolver, response helpers
  enrichment/           US EPA FuelEconomy.gov and EU RDW lookups for /unified
scripts/vpic/           ingest-dump.ts, build-assets.ts, parity.ts (+ lib/)
scripts/epa/            ingest.ts (vehicles.csv into data/epa), build-assets.ts, csv.ts
data/vpic/              the vPIC tables used by the decoder (git-tracked)
data/epa/               FuelEconomy.gov vehicles.tsv and manifest.json (git-tracked, refreshed weekly)
docs/vpic-reference/    NHTSA's decode functions, verbatim, as the porting reference
```

---

## Deployment

Deploy only through GitHub Actions on `main`. The `deploy` and `deploy:dev` scripts
exit before building assets or starting Wrangler outside the corresponding workflow.
Keep deployment credentials in Actions. Use `pnpm dev` for local development and
`pnpm build` for a dry run.

The worker and its data deploy together (`assets` in `wrangler.jsonc`), so every
deployment is one immutable version that `wrangler rollback` can restore.

**Plan:** use **Workers Paid** for production. The free plan limits a request to 10 ms
of CPU; a cold decode that parses a large data file, or a 50-VIN batch, can exceed it.
Static assets (≈5.3k files) fit the free plan's 20,000-file limit either way.

### Dev worker (automatic)

`.github/workflows/vpic-data.yml` deploys `nhtsa-edge-api-dev` after each verified data
or decoder change and smoke-tests it. Add these repository secrets
(Settings → Secrets and variables → Actions):

| Secret | Value |
| :-- | :-- |
| `CLOUDFLARE_API_TOKEN` | API token with the **Edit Cloudflare Workers** template permissions |
| `CLOUDFLARE_ACCOUNT_ID` | your Cloudflare account id |

Without them the deploy job is skipped with a warning; everything else still runs.

### Production (data.ai-kit.net)

Production is served at **https://data.ai-kit.net**. It is deployed manually after the dev worker has been checked, so a data
update never reaches production without a person looking at it:

In GitHub Actions, run *Deploy production* (`deploy-production.yml`) on `main` and
type `deploy`. It runs the tests, deploys, and smoke-tests the live site. Add required
reviewers to the `production` environment (Settings → Environments) to make it a
two-person step.

The custom domain is the `routes` entry of `wrangler.jsonc`; it needs the `ai-kit.net` zone on
the same Cloudflare account, and wrangler then creates the DNS record and the certificate itself.
The first production deploy worked with the same API token that deploys the dev worker. If a
deploy ever fails with an authentication error, run *Actions → Cloudflare check*: it reports
the token, the zone and what is already bound to the hostname (read-only).

`workers_dev` is set to `true` on purpose: configuring `routes` makes wrangler turn workers.dev
off otherwise, which would take down the original URL.

### Configuration (`wrangler.jsonc` vars)

| Name | Default | Purpose |
| :-- | :-- | :-- |
| `ENVIRONMENT` | `production` / `dev` | Reported by the health endpoint |
| `UPSTREAM_TIMEOUT_MS` | `5000` | Timeout per attempt for proxied NHTSA calls |
| `ENABLE_KV_CACHE` | `false` | Optional KV cache for proxied responses (bind `NHTSA_CACHE_KV`) |
| `RAPIDAPI_BATCH_MAX` | unset (code default 100, ceiling 200) | Max VINs on `POST /rapid/v1/batch`. Not set in `wrangler.jsonc` |
| `RAPIDAPI_PROXY_SECRET` | unset | Worker secret, not a var. See [RapidAPI proxy](#rapidapi-proxy) |

### CI

- `ci.yml` (push to `main`, pull requests): build data assets, typecheck, tests, dry-run bundle.
- `vpic-data.yml` (weekly + on decoder changes): ingest → parity gate → tests → commit →
  dev deploy. Details and revert procedure: [docs/DATA.md](docs/DATA.md).

---

## More from AI Kit

- [rul-sqlite](https://github.com/AIKitLLC/rul-sqlite): the rulite format behind the offline vPIC snapshot above.
- [Game & Product Design Skills](https://aikitllc.github.io/game-product-design-skills/): an open skill pack that gives coding agents (Claude Code, Cursor, Codex) game tactics, player psychology, economy, polish, map and 3D design knowledge. Install with `npx skills add AIKitLLC/game-product-design-skills`.

## Legal

- vPIC data is a work of the U.S. Government, in the public domain (17 U.S.C. § 105).
- The data describes vehicle specifications only; it contains no personal or registration data.
- Data source: National Highway Traffic Safety Administration (NHTSA), U.S. DOT. This
  project is independent and not affiliated with or endorsed by NHTSA.
- Leaked password data comes from [Have I Been Pwned](https://haveibeenpwned.com)'s Pwned Passwords.
  This project is not affiliated with Have I Been Pwned.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md), the [Code of Conduct](CODE_OF_CONDUCT.md) and the
[security policy](SECURITY.md). Good first issues are labelled
[`good first issue`](https://github.com/AIKitLLC/nhtsa-edge-api/labels/good%20first%20issue).

## License

[MIT](LICENSE)
