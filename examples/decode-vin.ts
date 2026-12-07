/**
 * Decode one VIN against the offline decoder at https://data.ai-kit.net.
 *
 *   node examples/decode-vin.ts
 *
 * No dependencies: Node 22+ ships with global fetch.
 */

const BASE_URL = "https://data.ai-kit.net";
const VIN = "1HGCM82633A004352"; // public sample VIN, see README.md
const MAX_ATTEMPTS = 3;

async function getWithRetry(path: string, attempt = 1): Promise<Response> {
  const res = await fetch(`${BASE_URL}${path}`);
  if ((res.status === 429 || res.status === 503) && attempt < MAX_ATTEMPTS) {
    const retryAfter = Number(res.headers.get("Retry-After") ?? "5");
    const waitSeconds = Number.isFinite(retryAfter) ? retryAfter : 5;
    console.log(`HTTP ${res.status}; honouring Retry-After (${waitSeconds}s), attempt ${attempt}/${MAX_ATTEMPTS}`);
    await new Promise((resolve) => setTimeout(resolve, waitSeconds * 1000));
    return getWithRetry(path, attempt + 1);
  }
  return res;
}

const res = await getWithRetry(`/api/v1/vin/${encodeURIComponent(VIN)}`);

if (!res.ok) {
  console.error(`HTTP ${res.status}: ${await res.text()}`);
  process.exit(1);
}

const body = (await res.json()) as {
  data?: { make?: string; model?: string; modelYear?: number | string | null };
  dataVersion?: string;
};

console.log("make:      ", body.data?.make);
console.log("model:     ", body.data?.model);
console.log("modelYear: ", body.data?.modelYear);
console.log("dataVersion:", res.headers.get("X-Vpic-Data-Version") ?? body.dataVersion);
