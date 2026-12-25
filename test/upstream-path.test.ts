import { describe, it, expect } from "vitest";
import { allowRecallsPath, allowVehiclesPath, catalogFrom, encodeUpstreamPath, proxyInputOk } from "../src/validation/upstream-path";

describe("upstream path allowlist", () => {
  it("accepts published vPIC endpoints and lowercases them", () => {
    expect(allowVehiclesPath("/vehicles/GetAllMakes")).toEqual({ ok: true, canonicalPath: "/vehicles/getallmakes" });
    expect(allowVehiclesPath("/vehicles/GetModelsForMakeYear/make/Honda/modelyear/2015/")).toEqual({
      ok: true,
      canonicalPath: "/vehicles/getmodelsformakeyear/make/honda/modelyear/2015",
    });
    expect(allowVehiclesPath("/vehicles/DecodeVinValuesExtended/1HGCM82633A004352")).toEqual({
      ok: true,
      canonicalPath: "/vehicles/decodevinvaluesextended/1hgcm82633a004352",
    });
  });

  it("rejects unknown endpoints, extra segments, dot segments, and overlong segments", () => {
    expect(allowVehiclesPath("/vehicles/NotAnEndpoint").ok).toBe(false);
    expect(allowVehiclesPath("/vehicles/GetAllMakes/extra").ok).toBe(false);
    expect(allowVehiclesPath("/vehicles/GetAllMakes/..").ok).toBe(false);
    expect(allowVehiclesPath(`/vehicles/${"a".repeat(81)}`).ok).toBe(false);
    expect(allowVehiclesPath("/vehicles/GetModelsForMakeYear/make/honda/nope/1").ok).toBe(false);
  });

  it("keeps the recalls API's canonical spelling and rejects anything else", () => {
    expect(allowRecallsPath("/recalls/RECALLSBYVEHICLE")).toEqual({
      ok: true,
      canonicalPath: "/recalls/recallsByVehicle",
    });
    expect(allowRecallsPath("/recalls/recallsByVin/1hgcm82633a004352")).toEqual({
      ok: true,
      canonicalPath: "/recalls/recallsByVin/1HGCM82633A004352",
    });
    expect(allowRecallsPath("/recalls/notARealEndpoint").ok).toBe(false);
    expect(allowRecallsPath("/recalls/recallsByVehicle/extra").ok).toBe(false);
  });

  it("decodes a percent-encoded segment before the charset check", () => {
    expect(allowVehiclesPath("/vehicles/GetVehicleVariableValuesList/Battery%20Type")).toEqual({
      ok: true,
      canonicalPath: "/vehicles/getvehiclevariablevalueslist/battery type",
    });
    expect(allowVehiclesPath("/vehicles/GetModelsForMake/%2e%2e").ok).toBe(false);
    expect(allowVehiclesPath("/vehicles/GetModelsForMake/Honda%2FAcura").ok).toBe(false);
    expect(allowVehiclesPath("/vehicles/GetAllMakes/%").ok).toBe(false);
  });

  it("encodes spaces in a variable name", () => {
    const allowed = allowVehiclesPath("/vehicles/GetVehicleVariableValuesList/battery type");
    expect(allowed.ok).toBe(true);
    if (allowed.ok) expect(encodeUpstreamPath(allowed.canonicalPath)).toBe("/vehicles/getvehiclevariablevalueslist/battery%20type");
  });

  it("validates DecodeVin*Extended, DecodeWMI, makeId, vehicleType, and vPIC query values", () => {
    const catalog = catalogFrom([{ name: "Honda" }], [{ id: 1, name: "Battery Type" }], ["Passenger Car", "Truck"]);

    expect(proxyInputOk("/vehicles/decodevinextended/1hgcm82633a004352", new URLSearchParams(), catalog)).toBe(true);
    expect(proxyInputOk("/vehicles/decodevinextended/bad-vin", new URLSearchParams(), catalog)).toBe(false);
    expect(proxyInputOk("/vehicles/decodevinvaluesextended/ab", new URLSearchParams(), catalog)).toBe(false);

    expect(proxyInputOk("/vehicles/decodewmi/1hg", new URLSearchParams(), catalog)).toBe(true);
    expect(proxyInputOk("/vehicles/decodewmi/1hg123", new URLSearchParams(), catalog)).toBe(true);
    expect(proxyInputOk("/vehicles/decodewmi/12", new URLSearchParams(), catalog)).toBe(false);

    expect(proxyInputOk("/vehicles/getmodelsformakeid/474", new URLSearchParams(), catalog)).toBe(true);
    expect(proxyInputOk("/vehicles/getmodelsformakeid/1234567", new URLSearchParams(), catalog)).toBe(false);
    expect(proxyInputOk("/vehicles/getmodelsformakeidyear/makeid/abc/modelyear/2020", new URLSearchParams(), catalog)).toBe(false);

    expect(proxyInputOk("/vehicles/getmakesforvehicletype/passenger car", new URLSearchParams(), catalog)).toBe(true);
    expect(proxyInputOk("/vehicles/getmakesforvehicletype/spaceship", new URLSearchParams(), catalog)).toBe(false);
    expect(proxyInputOk("/vehicles/getmodelsformakeyear/make/honda/vehicletype/rocket", new URLSearchParams(), catalog)).toBe(false);

    const q = new URLSearchParams("units=METRIC&vehicleType=Passenger+Car&manufacturer=HONDA+MOTOR");
    expect(proxyInputOk("/vehicles/getallmakes", q, catalog, { lowercaseOther: true })).toBe(true);
    expect(q.get("units")).toBe("metric");
    expect(q.get("vehicleType")).toBe("passenger car");
    expect(q.get("manufacturer")).toBe("honda motor");
    expect(proxyInputOk("/vehicles/getallmakes", new URLSearchParams("units=imperial"), catalog)).toBe(false);
  });
});