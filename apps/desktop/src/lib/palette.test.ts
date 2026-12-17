import { describe, expect, it } from "vitest";
import { cycleIndex, filterCommands, groupBySection, matchScore } from "./palette";

const commands = [
  { title: "New conversation", section: "Actions", keywords: "chat start" },
  { title: "Add AI account", section: "Actions", keywords: "provider api key connect" },
  { title: "Engage emergency stop", section: "Actions", keywords: "halt kill panic", hint: "Halts all model activity now" },
  { title: "AI Accounts", section: "Go to", keywords: "providers api keys" },
  { title: "AI Models", section: "Go to" },
  { title: "Activity", section: "Go to", keywords: "audit log events" },
  { title: "Companies", section: "Go to", hint: "Planned, phase 2" },
];
const titles = (query: string) => filterCommands(commands, query).map((c) => c.title);

describe("matchScore", () => {
  it("ranks prefix above word start above substring above scattered", () => {
    const prefix = matchScore("acc", "accounts list")!;
    const word = matchScore("acc", "ai accounts")!;
    const inner = matchScore("cou", "ai accounts")!;
    const scattered = matchScore("aac", "ai accounts")!;
    expect(prefix).toBeGreaterThan(word);
    expect(word).toBeGreaterThan(inner);
    expect(inner).toBeGreaterThan(scattered);
  });
  it("requires every character in order", () => {
    expect(matchScore("xyz", "ai accounts")).toBeNull();
    expect(matchScore("stnuocca", "ai accounts")).toBeNull();
  });
  it("ignores case and accents", () => {
    expect(matchScore("ACC", "Accounts")).not.toBeNull();
    expect(matchScore("resume", "Résumé")).not.toBeNull();
  });
});

describe("filterCommands", () => {
  it("returns everything in order for an empty query", () => {
    expect(titles("  ")).toEqual(commands.map((c) => c.title));
  });
  it("puts title matches ahead of keyword matches", () => {
    expect(titles("acc")[0]).toBe("AI Accounts");
    expect(titles("acc")).toContain("Add AI account");
    // "api" only appears in keywords, so both account commands match but neither by title.
    expect(titles("api")).toEqual(["Add AI account", "AI Accounts"]);
  });
  it("finds commands through keywords and hints", () => {
    expect(titles("panic")).toEqual(["Engage emergency stop"]);
    expect(titles("planned")).toEqual(["Companies"]);
    expect(titles("audit")).toEqual(["Activity"]);
  });
  it("supports abbreviations", () => {
    expect(titles("newc")[0]).toBe("New conversation");
    expect(titles("ees")).toContain("Engage emergency stop");
  });
  it("returns nothing when nothing matches", () => {
    expect(titles("zzzz")).toEqual([]);
  });
});

describe("list helpers", () => {
  it("groups by section in first-seen order", () => {
    const groups = groupBySection(filterCommands(commands, ""));
    expect(groups.map((g) => g.section)).toEqual(["Actions", "Go to"]);
    expect(groups[0]?.commands).toHaveLength(3);
  });
  it("wraps arrow-key movement", () => {
    expect(cycleIndex(0, -1, 5)).toBe(4);
    expect(cycleIndex(4, 1, 5)).toBe(0);
    expect(cycleIndex(2, 1, 5)).toBe(3);
    expect(cycleIndex(3, 1, 0)).toBe(0);
  });
});
