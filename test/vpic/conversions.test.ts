import { describe, expect, it } from "vitest";
import { applyConversions } from "../../src/vpic/conversions";
import { ItemList } from "../../src/vpic/items";
import type { ConversionDef } from "../../src/vpic/types";

const double: ConversionDef = { id: 1, fromElementId: 11, toElementId: 12, formula: "#x#*2" };

function addItem(list: ItemList, elementId: number, value: string) {
  return list.add({
    createdOn: null,
    patternId: 1,
    keys: null,
    vinSchemaId: null,
    wmiId: null,
    elementId,
    attributeId: value,
    value,
    source: "fixture",
    priority: 1,
    toBeQCed: null,
    resolved: null,
  });
}

describe("applyConversions", () => {
  it("adds the evaluated value with conversion priority and provenance", () => {
    const list = new ItemList(1);
    addItem(list, 11, "3");

    applyConversions(list, [double]);

    expect(list.items).toHaveLength(2);
    expect(list.forElement(12)).toMatchObject([
      { attributeId: "6", value: "6", priority: 100, source: "Conversion 1: 3*2" },
    ]);
  });

  it("keeps an existing target unchanged", () => {
    const list = new ItemList(1);
    const source = addItem(list, 11, "3");
    const target = { ...addItem(list, 12, "9") };

    applyConversions(list, [double]);

    expect(list.items).toEqual([source, target]);
  });

  it("stores zero when formula evaluation fails", () => {
    const list = new ItemList(1);
    addItem(list, 11, "3");

    applyConversions(list, [{ ...double, formula: "#x#*" }]);

    expect(list.forElement(12)).toMatchObject([{ attributeId: "0", value: "0" }]);
  });

  it("truncates the substituted provenance to 50 characters", () => {
    const list = new ItemList(1);
    addItem(list, 11, "3");

    applyConversions(list, [{ ...double, id: 4, formula: "#x#*2" + "+0".repeat(25) }]);

    expect(list.forElement(12)).toMatchObject([
      { value: "6", source: "Conversion 4: 3*2" + "+0".repeat(16) + "+" },
    ]);
  });

  it("does not convert newly added items until a later call", () => {
    const list = new ItemList(1);
    addItem(list, 11, "3");
    const rules = [double, { ...double, id: 2, fromElementId: 12, toElementId: 13 }];

    applyConversions(list, rules);

    expect(list.forElement(12)).toMatchObject([{ value: "6" }]);
    expect(list.forElement(13)).toEqual([]);

    applyConversions(list, rules);

    expect(list.forElement(13)).toMatchObject([{ value: "12" }]);
  });
});
