import { Hono } from "hono";
import type { Env } from "../../types/env";
import { ROBOTS_TXT, SITEMAP_XML } from "./discovery";
import { LLMS_TXT } from "./llms";
import { OPENAPI } from "./spec";

/** /openapi.json, /llms.txt, /sitemap.xml and /robots.txt: static documents, cacheable by browsers and the CDN. */
export const openapiRouter = new Hono<{ Bindings: Env }>();

const CACHE = "public, max-age=3600";

openapiRouter.get("/openapi.json", (c) => {
  c.header("Cache-Control", CACHE);
  return c.json(OPENAPI);
});

openapiRouter.get("/llms.txt", (c) => {
  c.header("Cache-Control", CACHE);
  return c.text(LLMS_TXT);
});

openapiRouter.get("/sitemap.xml", (c) => {
  c.header("Cache-Control", CACHE);
  c.header("Content-Type", "application/xml; charset=utf-8");
  return c.body(SITEMAP_XML);
});

openapiRouter.get("/robots.txt", (c) => {
  c.header("Cache-Control", CACHE);
  return c.text(ROBOTS_TXT);
});
