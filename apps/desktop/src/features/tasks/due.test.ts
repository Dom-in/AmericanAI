import { describe, expect, it } from "vitest";
import { dueState, isChatAnswer, matchesAssignee, matchesScope, matchesText } from "./due";

const now = new Date("2026-12-20T12:00:00Z");

describe("dueState", () => {
  it("has no state without a deadline or once the task is finished", () => {
    expect(dueState(null, "in_progress", now)).toBeNull();
    expect(dueState("2026-12-01T00:00:00Z", "completed", now)).toBeNull();
    expect(dueState("2026-12-01T00:00:00Z", "cancelled", now)).toBeNull();
    expect(dueState("not a date", "ready", now)).toBeNull();
  });
  it("marks past deadlines overdue, the next 24 hours soon, the rest later", () => {
    expect(dueState("2026-12-20T11:59:00Z", "ready", now)).toBe("overdue");
    expect(dueState("2026-12-21T12:00:00Z", "ready", now)).toBe("soon");
    expect(dueState("2026-12-21T12:01:00Z", "ready", now)).toBe("later");
  });
});

describe("filters", () => {
  it("matches text in the title or description, ignoring case and spaces", () => {
    const t = { title: "Fix login", description: "The OAuth callback fails" };
    expect(matchesText(t, "  ")).toBe(true);
    expect(matchesText(t, "LOGIN")).toBe(true);
    expect(matchesText(t, "oauth")).toBe(true);
    expect(matchesText(t, "billing")).toBe(false);
  });
  it("treats an empty assignee filter as anyone and 'none' as unassigned", () => {
    expect(matchesAssignee("e1", "")).toBe(true);
    expect(matchesAssignee(null, "none")).toBe(true);
    expect(matchesAssignee("e1", "none")).toBe(false);
    expect(matchesAssignee("e1", "e1")).toBe(true);
    expect(matchesAssignee("e2", "e1")).toBe(false);
  });
  it("splits open from finished work, and shows both under all", () => {
    expect(matchesScope("in_progress", "open")).toBe(true);
    expect(matchesScope("paused", "open")).toBe(true);
    expect(matchesScope("failed", "open")).toBe(false);
    expect(matchesScope("completed", "finished")).toBe(true);
    expect(matchesScope("cancelled", "finished")).toBe(true);
    expect(matchesScope("ready", "finished")).toBe(false);
    expect(matchesScope("ready", "all") && matchesScope("failed", "all")).toBe(true);
  });
});

describe("isChatAnswer", () => {
  it("knows the tasks made to answer a chat message", () => {
    expect(isChatAnswer({ spec: { kind: "chat_reply" } })).toBe(true);
    expect(isChatAnswer({ spec: { kind: null } })).toBe(false);
    expect(isChatAnswer({ spec: { kind: "research" } })).toBe(false);
  });
});
