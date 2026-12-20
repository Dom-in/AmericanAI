import { describe, expect, it } from "vitest";
import { filterInbox, keepSelection } from "./inbox-logic";

const items = [
  { key: "approval:1", kind: "tool_approval" as const },
  { key: "task:2", kind: "work_review" as const },
  { key: "approval:3", kind: "tool_approval" as const },
];

describe("filterInbox", () => {
  it("keeps the rank order and splits approvals from handed-in work", () => {
    expect(filterInbox(items, "all").map((i) => i.key)).toEqual(["approval:1", "task:2", "approval:3"]);
    expect(filterInbox(items, "approvals").map((i) => i.key)).toEqual(["approval:1", "approval:3"]);
    expect(filterInbox(items, "work").map((i) => i.key)).toEqual(["task:2"]);
    expect(filterInbox(items, "decided")).toEqual([]);
  });
});

describe("keepSelection", () => {
  it("selects the first item when nothing was chosen, and nothing in an empty list", () => {
    expect(keepSelection(items, null, 0)?.key).toBe("approval:1");
    expect(keepSelection([], "approval:1", 0)).toBeNull();
  });
  it("keeps a chosen item that is still there", () => {
    expect(keepSelection(items, "approval:3", 0)?.key).toBe("approval:3");
  });
  it("moves to the item now at the same position once the chosen one is decided", () => {
    const after = items.filter((i) => i.key !== "task:2");
    expect(keepSelection(after, "task:2", 1)?.key).toBe("approval:3");
    const lastGone = items.filter((i) => i.key !== "approval:3");
    expect(keepSelection(lastGone, "approval:3", 2)?.key).toBe("task:2");
  });
});
