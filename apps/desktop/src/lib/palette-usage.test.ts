import { describe, expect, it } from "vitest";
import { MAX_BOOST, MAX_REMEMBERED, parseUsage, recentIds, recordUse, usageBoost, mergeDraft } from "@/app/paletteUsage";
import { filterCommands } from "@/lib/palette";

const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.UTC(2026, 11, 20, 12);

describe("palette history", () => {
  it("counts runs and keeps the latest time", () => {
    let u = recordUse({}, "go-tasks", NOW - 1000);
    u = recordUse(u, "go-tasks", NOW);
    expect(u["go-tasks"]).toEqual({ n: 2, at: NOW });
  });

  it("forgets the oldest commands beyond the limit", () => {
    let u = {};
    for (let i = 0; i <= MAX_REMEMBERED; i++) u = recordUse(u, `c${i}`, NOW + i);
    expect(Object.keys(u)).toHaveLength(MAX_REMEMBERED);
    expect(u).not.toHaveProperty("c0");
    expect(u).toHaveProperty(`c${MAX_REMEMBERED}`);
  });

  it("ignores malformed storage", () => {
    expect(parseUsage(null)).toEqual({});
    expect(parseUsage([1, 2])).toEqual({});
    expect(parseUsage({ a: { n: 2, at: NOW }, b: { n: "x", at: NOW }, c: { n: 0, at: NOW }, d: 5 })).toEqual({ a: { n: 2, at: NOW } });
  });

  it("lists recent commands newest first, skipping ones that no longer exist", () => {
    const u = { a: { n: 1, at: NOW - 3 }, b: { n: 9, at: NOW - 1 }, gone: { n: 1, at: NOW }, c: { n: 1, at: NOW - 2 } };
    expect(recentIds(u, 2, (id) => id !== "gone")).toEqual(["b", "c"]);
  });

  it("weights frequent and recent use, within a fixed cap", () => {
    expect(usageBoost(undefined, NOW)).toBe(0);
    const today = usageBoost({ n: 3, at: NOW - 1000 }, NOW);
    const lastMonth = usageBoost({ n: 3, at: NOW - 20 * DAY }, NOW);
    expect(today).toBeGreaterThan(lastMonth);
    expect(usageBoost({ n: 4, at: NOW }, NOW)).toBeGreaterThan(usageBoost({ n: 1, at: NOW }, NOW));
    expect(usageBoost({ n: 10_000, at: NOW }, NOW)).toBe(MAX_BOOST);
  });
});

describe("ranking with history", () => {
  const cmds = [
    { id: "go-reports", title: "Reports", section: "Go to" },
    { id: "go-reviews", title: "Reviews", section: "Go to" },
    { id: "go-repositories", title: "Repositories", section: "Go to" },
  ];

  it("puts the command used more often first among equally good matches", () => {
    const boost = (c: { id: string }) => (c.id === "go-repositories" ? usageBoost({ n: 5, at: NOW }, NOW) : 0);
    expect(filterCommands(cmds, "re")[0]?.id).toBe("go-reports");
    expect(filterCommands(cmds, "re", boost)[0]?.id).toBe("go-repositories");
  });

  it("never lets history lift a scattered match above a title that starts with the query", () => {
    const list = [
      { id: "a", title: "Reviews", section: "Go to" },
      { id: "b", title: "Remote devices with very long name", section: "Go to" },
    ];
    const boost = (c: { id: string }) => (c.id === "b" ? MAX_BOOST : 0);
    expect(filterCommands(list, "rev", boost)[0]?.id).toBe("a");
  });

  it("keeps the old behaviour when no boost is given", () => {
    expect(filterCommands(cmds, "").map((c) => c.id)).toEqual(cmds.map((c) => c.id));
  });
});

describe("a question sent to the main assistant", () => {
  it("fills an empty box, keeps what was already written and is not added twice", () => {
    expect(mergeDraft("", "What next?")).toBe("What next?");
    expect(mergeDraft("Hello", "What next?")).toBe("Hello\nWhat next?");
    expect(mergeDraft("Hello\nWhat next?", "What next?")).toBe("Hello\nWhat next?");
  });
});
