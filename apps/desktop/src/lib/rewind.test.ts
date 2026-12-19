import { describe, expect, it } from "vitest";
import { ACTION_TONE, actionLabel, canRewind, rewindTargets, sideEffectLabel, stepNumbers } from "./rewind";
import type { Role } from "./api";

const msgs = (...roles: Role[]) => roles.map((role) => ({ role }));

describe("stepNumbers", () => {
  it("numbers each model turn and leaves other messages unnumbered", () => {
    expect(stepNumbers(msgs("user", "assistant", "tool", "assistant", "tool", "user", "assistant"))).toEqual([null, 1, null, 2, null, null, 3]);
  });

  it("is empty for an empty transcript", () => {
    expect(stepNumbers([])).toEqual([]);
  });
});

describe("rewindTargets", () => {
  it("offers the start and every step but the last", () => {
    expect(rewindTargets(msgs("user", "assistant", "tool", "assistant", "tool", "assistant"))).toEqual([0, 1, 2]);
  });

  it("offers nothing before the first model turn", () => {
    expect(rewindTargets(msgs("user"))).toEqual([]);
  });
});

describe("canRewind", () => {
  it("allows still runs, including finished ones", () => {
    expect(canRewind({ status: "completed", executing: false })).toBe(true);
    expect(canRewind({ status: "paused", executing: false })).toBe(true);
    expect(canRewind({ status: "failed", executing: false })).toBe(true);
  });

  it("refuses runs that work or wait for a decision", () => {
    expect(canRewind({ status: "working", executing: false })).toBe(false);
    expect(canRewind({ status: "paused", executing: true })).toBe(false);
    expect(canRewind({ status: "waiting_for_approval", executing: false })).toBe(false);
  });
});

describe("labels", () => {
  it("has a label and a tone for every action and side effect", () => {
    for (const a of ["restore", "remove", "keep", "unknown"] as const) {
      expect(actionLabel(a)).not.toContain("rewind.");
      expect(ACTION_TONE[a]).toBeTruthy();
    }
    for (const k of ["command", "network", "git", "message", "other"] as const) expect(sideEffectLabel(k)).not.toContain("rewind.");
  });
});
