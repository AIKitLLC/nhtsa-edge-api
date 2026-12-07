import { describe, it, expect } from "vitest";
import { BoundedCache } from "../../src/vpic/bounded-cache";

describe("BoundedCache", () => {
  it("reports size, weight, has and get on a missing key", () => {
    const cache = new BoundedCache<string, string>(2);
    expect(cache.size).toBe(0);
    expect(cache.weight).toBe(0);
    expect(cache.has("missing")).toBe(false);
    expect(cache.get("missing")).toBeUndefined();
  });

  it("drops the least recently used entry when maxEntries is exceeded", () => {
    const cache = new BoundedCache<string, number>(2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.set("c", 3);
    expect(cache.get("a")).toBeUndefined();
    expect(cache.get("b")).toBe(2);
    expect(cache.get("c")).toBe(3);
  });

  it("refreshes an entry on get so the next eviction drops the other one", () => {
    const cache = new BoundedCache<string, number>(2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.get("a");
    cache.set("c", 3);
    expect(cache.get("b")).toBeUndefined();
    expect(cache.get("a")).toBe(1);
    expect(cache.get("c")).toBe(3);
  });

  it("replaces an existing key without double counting its weight", () => {
    const cache = new BoundedCache<string, string>(2);
    cache.set("a", "one", 10);
    cache.set("a", "two", 4);
    expect(cache.get("a")).toBe("two");
    expect(cache.weight).toBe(4);
    expect(cache.size).toBe(1);
  });

  it("evicts until totalWeight fits within maxWeight", () => {
    const cache = new BoundedCache<string, number>(10, 5);
    cache.set("a", 1, 3);
    cache.set("b", 2, 3);
    expect(cache.weight).toBe(3);
    expect(cache.has("a")).toBe(false);
    expect(cache.has("b")).toBe(true);
  });

  it("never evicts the last remaining entry, even if it alone exceeds maxWeight", () => {
    const cache = new BoundedCache<string, number>(10, 1);
    cache.set("a", 1, 100);
    expect(cache.get("a")).toBe(1);
    expect(cache.size).toBe(1);
  });

  it("treats delete on a missing key as a no-op and lowers weight otherwise", () => {
    const cache = new BoundedCache<string, number>(10);
    cache.set("a", 1, 5);
    cache.delete("missing");
    expect(cache.weight).toBe(5);
    cache.delete("a");
    expect(cache.weight).toBe(0);
    expect(cache.has("a")).toBe(false);
  });
});
