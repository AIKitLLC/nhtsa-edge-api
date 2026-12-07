import { describe, it, expect } from "vitest";
import { app } from "../src/index";
import { testEnv } from "./helpers/assets";

const request = (path: string, init?: RequestInit) => app.request(path, init, testEnv());

const expectOfflineDecodeHeaders = (res: Response) => {
  expect(res.headers.get("X-Decode-Source")).toBe("LOCAL_VPIC");
  expect(res.headers.get("X-Vpic-Data-Version")).toMatch(/^vPICList_lite_/);
  expect(res.headers.get("Cache-Control")).toBe("public, max-age=86400, stale-while-revalidate=604800");
};

describe("Offline decode header contract", () => {
  it("GET /api/v1/vin/:vin sends X-Decode-Source, X-Vpic-Data-Version and Cache-Control", async () => {
    const res = await request("/api/v1/vin/1HGCM82633A004352");
    expect(res.status).toBe(200);
    expectOfflineDecodeHeaders(res);
  });

  it("GET /vehicles/DecodeVinValues/:vin sends X-Decode-Source, X-Vpic-Data-Version and Cache-Control", async () => {
    const res = await request("/vehicles/DecodeVinValues/1HGCM82633A004352?format=json");
    expect(res.status).toBe(200);
    expectOfflineDecodeHeaders(res);
  });
});
