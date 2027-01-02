# Self-hosting the NHTSA Edge API

This guide is for a copy of the Worker deployed in your own Cloudflare account. The offline VIN decoder needs bundled data and the rate-limit binding, but no API keys or external database.

## Prerequisites and offline data

- A Cloudflare account if you plan to deploy.
- Node.js 22 LTS or later, the pnpm version pinned in `package.json`, and [Bun](https://bun.sh/) to build the datasets. The repository installs Wrangler as a dev dependency; no global installation is needed.

Clone your copy, open the repository directory and run:

```sh
pnpm install --frozen-lockfile
pnpm build:data
```

The build prepares the vPIC and EPA datasets in `build/assets`. Wrangler serves them to the Worker through the `ASSETS` binding in `wrangler.jsonc`. Keep `run_worker_first: true` so requests go through the Worker instead of exposing the raw assets directly. See [the data guide](DATA.md) for updating the source datasets.

## Configure your copy before deploying

1. In `wrangler.jsonc`, remove the top-level `routes` entry if using only `*.workers.dev`, or replace it with a domain in a zone in your own account. Do not deploy the repository's original route. Keep `workers_dev: true` to retain the `*.workers.dev` URL, including when a custom domain is set. The `dev` environment has its own empty `routes` list.
2. Keep the `RATE_LIMITER` and `LEAK_RATE_LIMITER` bindings. Set each `namespace_id` to a numeric string unique within your account. The default config uses `1001` and `1003` at the top level and `1002` and `1004` in `env.dev`; replace any values already in use in your account. These are rate-limit namespace identifiers, not account IDs or secrets. If the `RATE_LIMITER` binding is missing, protected API routes fail closed with HTTP 503.

### Optional cache for proxied responses

The decoder does not need a cache. Cloudflare's Cache API has no effect on `*.workers.dev`; to cache proxied responses there, use Workers KV. A custom domain can use the Cache API.

To enable the optional KV cache in your account, create a KV namespace:

```sh
pnpm exec wrangler kv namespace create NHTSA_CACHE_KV
```

In the config for the environment you deploy, add a `kv_namespaces` entry with `binding` set to `NHTSA_CACHE_KV` and `id` set to the KV namespace ID Wrangler returned. In that environment's `vars`, set `ENABLE_KV_CACHE` to `"true"`. Skip both changes to leave the optional cache disabled.

### Optional secrets

Skip all of these for an offline VIN decoder. If you need an integration, configure the corresponding secret in your own Worker environment; never commit its value.

| Secret | Used by |
| --- | --- |
| `RAPIDAPI_PROXY_SECRET` | The `/rapid` routes, which reject requests without the configured proxy secret. |
| `HIBP_API_KEY`, `LEAK_API_TOKEN` | The email-breach handler, which is not mounted in the current Worker. The handler returns HTTP 503 if either secret is missing. |
| `DATA_GOV_API_KEY` | Optional authentication for supported upstream data requests. |

## Run locally and verify

```sh
pnpm dev
```

This rebuilds the offline assets and starts Wrangler locally. In a second terminal, check health and decode the sample VIN:

```sh
curl -fsS http://localhost:8787/health
curl -fsSi http://localhost:8787/api/v1/vin/1HGCM82633A004352
```

A successful decode has `X-Decode-Source: LOCAL_VPIC` and an `X-Vpic-Data-Version` header. If the request returns HTTP 503, check that `RATE_LIMITER` is present in the active environment and that `pnpm build:data` produced the `ASSETS` directory.

## Deploy to your own account

After verifying locally, configure [the deployment workflows](../README.md#deployment)
in your own repository with your account’s credentials in GitHub Actions secrets.
Use `vpic-data.yml` on `main` for dev. Repeat the two checks above with your dev
URL before running `deploy-production.yml` on `main`. Review the workflow's
domain and smoke-test URLs for your deployment first. Do not deploy from a local
Wrangler session.
