import { describe, expect, it } from "vitest";

import { cleanEmptyFields } from "../src/services/transformer";

describe("cleanEmptyFields", () => {
  it("drops null, undefined, blank, and Not Applicable strings", () => {
    const result = cleanEmptyFields({
      nullable: null,
      missing: undefined,
      empty: "",
      blank: "   ",
      notApplicable: "Not Applicable",
      lower: "not applicable",
      padded: "  NOT APPLICABLE  ",
    });

    expect(result).toEqual({});
  });

  it("trims remaining strings and keeps non-string values", () => {
    const array = [1, 2];
    const object = { nested: true };
    const result = cleanEmptyFields({
      make: "  Honda ",
      zero: 0,
      no: false,
      array,
      object,
    });

    expect(result).toEqual({
      make: "Honda",
      zero: 0,
      no: false,
      array,
      object,
    });
  });

  it("does not mutate the input record", () => {
    const input = { make: "  Honda ", empty: "", count: 0 };
    const result = cleanEmptyFields(input);

    expect(input).toEqual({ make: "  Honda ", empty: "", count: 0 });
    expect(result).not.toBe(input);
    expect(result).toEqual({ make: "Honda", count: 0 });
  });
});
