import { describe, expect, it } from "vitest";
import type { AccountResource, FallbackEntry } from "./api-resources";
import { addableEntries, aheadOfPace, describeOrder, entryKey, limitTone, moveItem, remainingShare, sameOrder, stepNote } from "./resources";

const account = (id: string, name: string, models: string[]): AccountResource =>
  ({
    account: { id, display_name: name },
    models: models.map((m) => ({ model_id: m, display_name: m, available: m !== "gone", disabled: false })),
  }) as unknown as AccountResource;

describe("limit bars", () => {
  it("colours by the remaining share", () => {
    expect(limitTone({ limit_usd: 10, used_usd: 2 })).toBe("ok");
    expect(limitTone({ limit_usd: 10, used_usd: 7.5 })).toBe("warn");
    expect(limitTone({ limit_usd: 10, used_usd: 9.5 })).toBe("danger");
    expect(limitTone({ limit_usd: 10, used_usd: 12 })).toBe("danger");
    expect(remainingShare({ limit_usd: 0, used_usd: 0 })).toBe(0);
  });
  it("compares spend with an even pace", () => {
    expect(aheadOfPace({ limit_usd: 10, used_usd: 6, window_elapsed: 0.5 })).toBe(true);
    expect(aheadOfPace({ limit_usd: 10, used_usd: 4, window_elapsed: 0.5 })).toBe(false);
  });
});

describe("fallback order editing", () => {
  const a = account("a", "Claude", ["opus", "gone"]);
  const b = account("b", "Local", ["llama"]);
  it("moves items and clamps", () => {
    expect(moveItem([1, 2, 3], 0, 2)).toEqual([2, 3, 1]);
    expect(moveItem([1, 2, 3], 2, -5)).toEqual([3, 1, 2]);
    expect(moveItem([1, 2, 3], 9, 0)).toEqual([1, 2, 3]);
  });
  it("offers only what is not listed and is still offered", () => {
    const order: FallbackEntry[] = [{ account_id: "a", model_id: null }];
    expect(addableEntries([a, b], order).map(entryKey)).toEqual(["a:opus", "b:*", "b:llama"]);
  });
  it("compares orders by entry", () => {
    expect(sameOrder([{ account_id: "a", model_id: null }], [{ account_id: "a", model_id: null }])).toBe(true);
    expect(sameOrder([{ account_id: "a", model_id: null }], [{ account_id: "a", model_id: "opus" }])).toBe(false);
  });
  it("describes the behaviour in words", () => {
    expect(describeOrder([], [a])).toContain("No order is set");
    const text = describeOrder([{ account_id: "a", model_id: "opus" }, { account_id: "b", model_id: null }], [a, b]);
    expect(text).toContain("start on Claude: opus");
    expect(text).toContain("the next one in the list");
    expect(describeOrder([{ account_id: "x", model_id: null }], [a])).toContain("A removed account: any model");
  });
  it("explains where a preview step came from", () => {
    expect(stepNote({ listed_position: 0 })).toBe("number 1 in the list");
    expect(stepNote({ listed_position: null })).toContain("chosen by the app");
  });
});
