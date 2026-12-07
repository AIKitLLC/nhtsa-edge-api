import type { MiddlewareHandler } from "hono";
import { CONFIG } from "../config";

const EXPOSED_HEADERS = [
  CONFIG.HEADERS.DATA_VERSION,
  CONFIG.HEADERS.DECODE_SOURCE,
  CONFIG.HEADERS.CACHE_STATUS,
  CONFIG.HEADERS.CACHE_TIER,
  CONFIG.HEADERS.RESPONSE_TIME,
  CONFIG.HEADERS.UPSTREAM_TIME,
  CONFIG.HEADERS.SERVER_TIMING,
  CONFIG.HEADERS.CACHED_STATUS,
  "Retry-After",
].join(", ");

/**
 * Universal CORS middleware allowing web and mobile apps to call the API freely
 */
export const corsMiddleware = (): MiddlewareHandler => {
  return async (c, next) => {
    if (c.req.method === "OPTIONS") {
      return new Response(null, {
        status: 204,
        headers: {
          "Access-Control-Allow-Origin": "*",
          "Access-Control-Allow-Methods": "GET, POST, OPTIONS, HEAD",
          "Access-Control-Allow-Headers": "Content-Type, Authorization, X-Requested-With",
          "Access-Control-Expose-Headers": EXPOSED_HEADERS,
          "Access-Control-Max-Age": "86400",
        },
      });
    }

    await next();

    c.header("Access-Control-Allow-Origin", "*");
    c.header("Access-Control-Allow-Methods", "GET, POST, OPTIONS, HEAD");
    c.header("Access-Control-Allow-Headers", "Content-Type, Authorization, X-Requested-With");
    c.header("Access-Control-Expose-Headers", EXPOSED_HEADERS);
    c.header("X-Powered-By", "AI Kit LLC (https://github.com/AIKitLLC/nhtsa-edge-api)");
    c.header("X-Repository", "https://github.com/AIKitLLC/nhtsa-edge-api");
    return;
  };
};
