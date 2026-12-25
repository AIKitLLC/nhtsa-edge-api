import { Hono } from "hono";
import type { Env } from "../types/env";
import { CONFIG } from "../config";
import { buildCacheKey, canonicalQuery } from "../services/cache";
import { serveCachedUpstream } from "../services/cached-upstream";
import { jsonError } from "../services/responses";
import { allowRecallsPath, encodeUpstreamPath, proxyInputOk } from "../validation/upstream-path";
import { getVpicStore } from "../vpic/worker-store";
import { loadProxyCatalog } from "./proxy-catalog";

export const recallsProxyRouter = new Hono<{ Bindings: Env }>();

/**
 * Query parameters accepted by the NHTSA recalls API.
 * Anything else is dropped from both the cache key and the upstream call.
 */
const RECALLS_QUERY_PARAMS = ["make", "model", "modelYear", "campaignNumber", "vin"] as const;

async function normalizeRecallsModel(assets: Fetcher, query: URLSearchParams): Promise<boolean> {
  const rawModel = query.get("model");
  if (!rawModel) return true;
  const trimmed = rawModel.trim();
  const make = query.get("make");
  if (make) {
    const groups = await getVpicStore(assets).getModelsForMake(make);
    const bundledModels = groups.flatMap((g) => g.models);
    if (bundledModels.length > 0) {
      const upper = trimmed.toUpperCase();
      const match = bundledModels.find((m) => m.name.trim().toUpperCase() === upper);
      if (!match) return false;
      query.set("model", match.name.trim());
      return true;
    }
  }
  query.set("model", trimmed.toUpperCase());
  return true;
}

/**
 * Proxy for the allowlisted NHTSA Recalls API paths (https://api.nhtsa.gov/recalls/*).
 * The upstream path is case-sensitive, so the canonical spelling is the published one.
 */
recallsProxyRouter.get("/recalls/*", async (c) => {
  const url = new URL(c.req.url);
  const allowed = allowRecallsPath(url.pathname);
  if (!allowed.ok) return jsonError(c, 400, "INVALID_UPSTREAM_PATH", allowed.message);

  const query = canonicalQuery(url.searchParams, RECALLS_QUERY_PARAMS);
  const catalog = await loadProxyCatalog(c.env.ASSETS);
  if (!proxyInputOk(allowed.canonicalPath, query, catalog)) {
    return jsonError(c, 400, "INVALID_QUERY", "A query or path value is not an allowed format or a bundled catalog entry.");
  }
  if (!(await normalizeRecallsModel(c.env.ASSETS, query))) {
    return jsonError(c, 400, "INVALID_QUERY", "A query or path value is not an allowed format or a bundled catalog entry.");
  }
  const search = query.toString();

  return serveCachedUpstream(c, {
    cacheKey: buildCacheKey(c.req.url, ["recalls", allowed.canonicalPath], query),
    upstreamUrl: `${CONFIG.UPSTREAM.RECALLS_BASE_URL}${encodeUpstreamPath(allowed.canonicalPath)}${search ? `?${search}` : ""}`,
    ttlSeconds: CONFIG.CACHE.RECALLS_TTL_SECONDS,
  });
});
