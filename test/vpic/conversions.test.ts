import { ok } from "node:assert/strict";
import { describe, it, expect } from "vitest";
import { applyConversions } from "../../src/vpic/conversions";
import { ItemList } from "../../src/vpic/items";
import type { ConversionDef } from "../../src/vpic/types";

function seed(
  list: ItemList,
  elementId: number,
  attributeId: string | null,
  priority = 350,
  patternId: number | null = 7,
) {
  list.add({
    createdOn: null,
    patternId,
    keys: null,
    vinSchemaId: null,
    wmiId: null,
    elementId,
    attributeId,
    value: attributeId,
    source: "test",
    priority,
    toBeQCed: null,
    resolved: null,
  });
}

const conversion = (id: number, fromElementId: number, toElementId: number, formula: string): ConversionDef =>
  ({ id, fromElementId, toElementId, formula });

describe("applyConversions", () => {
  it("adds the target element when it is missing", () => {
    const list = new ItemList(1);
    seed(list, 101, "200");

    applyConversions(list, [conversion(7, 101, 102, "#x#*2")]);

    const targetItems = list.forElement(102);
    expect(targetItems).toHaveLength(1);
    const [created] = targetItems;
    ok(created, "expected one converted item");
    expect(created.attributeId).toBe("400");
    expect(created.value).toBe("400");
    expect(created.priority).toBe(100);
    expect(created.patternId).toBe(7);
    expect(created.source).toBe("Conversion 7: 200*2");
  });

  it("does not touch the target element when it is already present", () => {
    const list = new ItemList(1);
    seed(list, 101, "200");
    seed(list, 102, "keep", 350, 9);

    applyConversions(list, [conversion(7, 101, 102, "#x#*2")]);

    const targetItems = list.forElement(102);
    expect(targetItems).toHaveLength(1);
    const [target] = targetItems;
    ok(target, "expected the existing target item");
    expect(target.attributeId).toBe("keep");
  });

  it("stores \"0\" when the formula cannot be evaluated", () => {
    const list = new ItemList(1);
    seed(list, 101, "100");

    applyConversions(list, [conversion(8, 101, 103, "#x# / 0")]);

    const [created] = list.forElement(103);
    ok(created, "expected a fallback item");
    expect(created.attributeId).toBe("0");
    expect(created.value).toBe("0");
  });

  it("truncates the source label to 50 characters", () => {
    const list = new ItemList(1);
    seed(list, 101, "100");
    const formula = "#x#" + "*1".repeat(24);

    applyConversions(list, [conversion(300, 101, 104, formula)]);

    const [created] = list.forElement(104);
    ok(created, "expected a converted item with a source label");
    expect(created.source).toHaveLength(50);
    expect(created.source.startsWith("Conversion 300: 100*1")).toBe(true);
  });

  it("does not convert the items that a conversion added itself", () => {
    const list = new ItemList(1);
    seed(list, 101, "100");

    applyConversions(list, [
      conversion(1, 101, 102, "#x#*2"),
      conversion(2, 102, 103, "#x#+1"),
    ]);

    expect(list.hasElement(102)).toBe(true);
    expect(list.hasElement(103)).toBe(false);
  });
});
