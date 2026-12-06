import { describe, it, expect } from "vitest";
import { FullVinSchema, parseModelYear, parseVin } from "../src/validation/vin";

describe("parseVin", () => {
  it("trims and uppercases the input", () => {
    expect(parseVin("  1hgcm82633a004352 ")).toEqual({ ok: true, vin: "1HGCM82633A004352" });
  });

  it("accepts partial VINs with wildcards and the 3-character minimum", () => {
    expect(parseVin("5UXWX7C5*BA")).toEqual({ ok: true, vin: "5UXWX7C5*BA" });
    expect(parseVin("1HG")).toEqual({ ok: true, vin: "1HG" });
  });

  it("rejects VINs that are too short or too long", () => {
    expect(parseVin("1H")).toEqual({ ok: false, message: "VIN must be at least 3 characters" });
    expect(parseVin("1HGCM82633A0043521")).toEqual({ ok: false, message: "VIN must be at most 17 characters" });
  });

  it("rejects characters outside letters, digits and '*'", () => {
    expect(parseVin("1HG-CM8")).toEqual({
      ok: false,
      message: "VIN must contain only letters, digits or '*' wildcards",
    });
    expect(parseVin("1HG/CM8").ok).toBe(false);
  });

  it("accepts a valid 17-character VIN against FullVinSchema", () => {
    expect(parseVin("1HGCM82633A004352", FullVinSchema)).toEqual({ ok: true, vin: "1HGCM82633A004352" });
  });

  it("rejects a 16-character VIN against FullVinSchema", () => {
    expect(parseVin("1HGCM82633A00435", FullVinSchema)).toEqual({
      ok: false,
      message: "VIN must be exactly 17 characters (I, O and Q are not allowed)",
    });
  });

  it("rejects I, O and Q in a 17-character VIN against FullVinSchema", () => {
    for (const vin of ["1HGCM82633A00435I", "1HGCM82633A00435O", "1HGCM82633A00435Q"]) {
      expect(parseVin(vin, FullVinSchema).ok).toBe(false);
    }
  });
});

describe("parseModelYear", () => {
  it("treats a missing or blank year as absent", () => {
    expect(parseModelYear(undefined)).toEqual({ ok: true, value: null });
    expect(parseModelYear("")).toEqual({ ok: true, value: null });
    expect(parseModelYear("   ")).toEqual({ ok: true, value: null });
  });

  it("accepts a 4-digit year", () => {
    expect(parseModelYear("2022")).toEqual({ ok: true, value: 2022 });
  });

  it("rejects anything that is not a 4-digit year", () => {
    for (const raw of ["22", "20222", "abcd"]) {
      expect(parseModelYear(raw)).toEqual({ ok: false, message: "modelyear must be a 4-digit year" });
    }
  });
});
