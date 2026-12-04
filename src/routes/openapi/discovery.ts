/** /sitemap.xml and /robots.txt: crawler discovery documents for https://data.ai-kit.net. */

export const SITE = "https://data.ai-kit.net";

/** Public HTML pages. API routes, /openapi.json and /llms.txt are intentionally not listed. */
export const SITEMAP_PATHS = ["/", "/vpic", "/batch", "/docs"] as const;

export const SITEMAP_XML = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${SITEMAP_PATHS.map((path) => `  <url><loc>${SITE}${path}</loc></url>`).join("\n")}
</urlset>
`;

export const ROBOTS_TXT = `User-agent: *
Allow: /

Sitemap: ${SITE}/sitemap.xml
`;
