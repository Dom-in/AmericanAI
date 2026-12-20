import { describe, expect, it } from "vitest";
import type { SkillTestRunView } from "@/lib/api-skill-tests";
import { expectsFrom, missing, runOutcome } from "./testLogic";

const view = (over: Partial<SkillTestRunView>): SkillTestRunView => ({
  run: { id: "r", test_id: "t", version: "1.0.0", task_id: "k", employee_id: "e", expects: [], verdict: null, created_at: "2026-12-20T10:00:00Z" },
  task_status: "in_progress",
  answer: null,
  checks: [],
  ...over,
});

describe("saved skill tests", () => {
  it("reads one expected text per line", () => {
    expect(expectsFrom(" risk \n\n  tests\n")).toEqual(["risk", "tests"]);
    expect(expectsFrom("  ")).toEqual([]);
  });

  it("says where a try stands without guessing", () => {
    expect(runOutcome(view({}))).toBe("working");
    expect(runOutcome(view({ task_status: "failed" }))).toBe("noAnswer");
    expect(runOutcome(view({ task_status: null }))).toBe("gone");
    expect(runOutcome(view({ task_status: "completed", answer: "Done" }))).toBe("answered");
  });

  it("lists the expected texts that are not there", () => {
    expect(missing(view({ checks: [{ text: "risk", found: true }, { text: "tests", found: false }] }))).toEqual(["tests"]);
  });
});
