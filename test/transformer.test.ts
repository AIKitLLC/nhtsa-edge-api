import { describe, it, expect } from "vitest";
import { cleanEmptyFields } from "../src/services/transformer";

describe("cleanEmptyFields", () => {
  it("removes null and undefined values", () => {
    expect(cleanEmptyFields({ make: "Honda", model: null, trim: undefined })).toEqual({ make: "Honda" });
  });

  it("removes empty, blank and \"Not Applicable\" strings in any case", () => {
    expect(
      cleanEmptyFields({
        a: "",
        b: "   ",
        c: "Not Applicable",
        d: "not applicable",
        e: "  NOT APPLICABLE ",
        f: "Civic",
      }),
    ).toEqual({ f: "Civic" });
  });

  it("trims the strings it keeps", () => {
    expect(cleanEmptyFields({ make: "  Honda ", model: "Civic " })).toEqual({ make: "Honda", model: "Civic" });
  });

  it("keeps non-string values, including 0, false, arrays and nested objects", () => {
    const list = [1, 2, 3];
    const nested = { a: 1 };
    expect(cleanEmptyFields({ zero: 0, disabled: false, list, nested })).toEqual({
      zero: 0,
      disabled: false,
      list,
      nested,
    });
  });

  it("does not mutate the input object", () => {
    const input: Record<string, unknown> = { make: "  Honda ", empty: "", missing: null };
    cleanEmptyFields(input);
    expect(input).toEqual({ make: "  Honda ", empty: "", missing: null });
  });
});
