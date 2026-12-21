import { describe, expect, it, vi } from "vitest";
import { testThenList } from "./testFlow";

describe("testThenList", () => {
  it("lists the models again and refreshes the list after a passing test", async () => {
    const order: string[] = [];
    const report = await testThenList({
      test: async () => (order.push("test"), "ok"),
      list: async () => order.push("list"),
      refresh: async () => order.push("refresh"),
    });
    expect(report).toBe("ok");
    expect(order).toEqual(["test", "list", "refresh"]);
  });

  it("lists nothing when the test fails", async () => {
    const list = vi.fn(async () => {});
    const refresh = vi.fn(async () => {});
    await expect(testThenList({ test: () => Promise.reject(new Error("auth")), list, refresh })).rejects.toThrow("auth");
    expect(list).not.toHaveBeenCalled();
    expect(refresh).not.toHaveBeenCalled();
  });

  it("keeps a passing test passing when the list fails, and still refreshes", async () => {
    const refresh = vi.fn(async () => {});
    await expect(testThenList({ test: async () => 1, list: () => Promise.reject(new Error("no list")), refresh })).resolves.toBe(1);
    expect(refresh).toHaveBeenCalledOnce();
  });
});
