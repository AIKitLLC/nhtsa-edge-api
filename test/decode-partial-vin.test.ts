import { describe, it, expect } from "vitest";
import { app } from "../src/index";
import { testEnv } from "./helpers/assets";

const request = (path: string, init?: RequestInit) => app.request(path, init, testEnv());

describe("Partial and wildcard VINs on the decode routes", () => {
  it("decodes a 3-character VIN on /api/v1/vin/:vin", async () => {
    const res = await request("/api/v1/vin/1HG");
    expect(res.status).toBe(200);
  });

  it("decodes a 3-character VIN on /vehicles/DecodeVinValues/:vin", async () => {
    const res = await request("/vehicles/DecodeVinValues/1HG?format=json");
    expect(res.status).toBe(200);
  });

  it("decodes a 17-character VIN with '*' wildcards on /api/v1/vin/:vin", async () => {
    const res = await request("/api/v1/vin/1HGCM826**A004352");
    expect(res.status).toBe(200);
  });

  it("decodes a wildcard VIN on /vehicles/DecodeVinValues/:vin", async () => {
    const res = await request("/vehicles/DecodeVinValues/5UXWX7C5*BA?format=json");
    expect(res.status).toBe(200);
    const json = (await res.json()) as { Results: Record<string, string>[] };
    expect(json.Results[0]?.["Make"]).toBe("BMW");
  });

  it("rejects a 2-character VIN with the validation error", async () => {
    const res = await request("/api/v1/vin/1H");
    expect(res.status).toBe(400);
    const json = (await res.json()) as { success: boolean; error: { code: string; message: string } };
    expect(json.success).toBe(false);
    expect(json.error.code).toBe("INVALID_VIN_FORMAT");
    expect(json.error.message).toBe("VIN must be at least 3 characters");
  });
});
