import { describe, it, expect } from "vitest";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { decodeVin } from "../../src/vpic/decode";
import { toDecodeVinValues } from "../../src/vpic/format";
import { VpicStore } from "../../src/vpic/store";
import { fsAssetReader } from "../../scripts/vpic/lib/fs-reader";
import { ASSETS_DIR } from "../helpers/assets";

/**
 * Regression lock against real NHTSA output: every VIN in the fixture was decoded by
 * the live vPIC API (recorded by scripts/vpic/parity.ts --golden) and matched the
 * offline decoder on every field. The fixture is regenerated in the same commit as
 * each data/vpic update, so data and expectations always move together.
 */

interface GoldenFile {
  readonly dumpVersion: string;
  readonly checkedAt: string;
  readonly vins: readonly { vin: string; modelYear?: number; kind: string; live: Record<string, string> }[];
}

/**
 * Keys the offline decoder resolves from pattern attributes that NHTSA's live
 * DecodeVinValues / DecodeVINValuesBatch endpoints never return at all
 * (see docs/FIELD_TRUTH.md §3 and scripts/vpic/parity.ts `keysOnlyLocal`).
 * Because parity.ts strips empty values when recording `vpic-golden.json`,
 * an omitted key in `entry.live` is only expected-empty when live actually emits that key (#86).
 */
export const LIVE_VALUES_OMITTED_KEYS: ReadonlySet<string> = new Set(["PlantAddress"]);

export function diffGoldenFields(
  vin: string,
  local: Readonly<Record<string, string>>,
  live: Readonly<Record<string, string>>
): string[] {
  const failures: string[] = [];
  for (const [key, value] of Object.entries(local)) {
    if (LIVE_VALUES_OMITTED_KEYS.has(key) && !Object.hasOwn(live, key)) continue;
    const expected = live[key] ?? "";
    if (value.trim() !== expected.trim()) {
      failures.push(`${vin} ${key}: local=${JSON.stringify(value)} live=${JSON.stringify(expected)}`);
    }
  }
  return failures;
}

const FIXTURE = resolve(__dirname, "../fixtures/vpic-golden.json");
const golden: GoldenFile | null = existsSync(FIXTURE) ? (JSON.parse(readFileSync(FIXTURE, "utf-8")) as GoldenFile) : null;

describe("diffGoldenFields (#86)", () => {
  it("ignores local-only PlantAddress when absent from recorded live DecodeVinValues output", () => {
    const local = { Make: "EXAMPLE", Model: "T1", PlantAddress: "NO. 8 INDUSTRIAL PARK", PlantCountry: "CHINA" };
    const live = { Make: "EXAMPLE", Model: "T1", PlantCountry: "CHINA" };
    expect(diffGoldenFields("TEST0000000000001", local, live)).toEqual([]);
  });

  it("still reports comparable fields missing from recorded live output when local is non-empty", () => {
    const local = { Make: "EXAMPLE", PlantCity: "WUXI" };
    const live = { Make: "EXAMPLE" };
    expect(diffGoldenFields("TEST0000000000001", local, live)).toEqual([
      'TEST0000000000001 PlantCity: local="WUXI" live=""',
    ]);
  });
});

describe.runIf(golden !== null)("Offline decoder vs recorded live vPIC results", () => {
  const store = new VpicStore(fsAssetReader(ASSETS_DIR));

  it("fixture belongs to the bundled data version", async () => {
    const core = await store.getCore();
    expect(golden?.dumpVersion).toBe(core.dumpVersion);
  });

  it("reproduces every recorded live field", async () => {
    // Model-year inference uses a rolling two-year lookahead. Replay the parity run's clock.
    const now = new Date(golden?.checkedAt ?? "");
    expect(now.getTime()).not.toBeNaN();
    const failures: string[] = [];
    for (const entry of golden?.vins ?? []) {
      const result = await decodeVin(store, entry.vin, { modelYear: entry.modelYear ?? null, now });
      const local = toDecodeVinValues(result, entry.live["VIN"] ?? entry.vin);
      failures.push(...diffGoldenFields(entry.vin, local, entry.live));
    }
    expect(failures.slice(0, 20)).toEqual([]);
  });
});
