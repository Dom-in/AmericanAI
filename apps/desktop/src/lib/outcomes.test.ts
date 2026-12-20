import { describe, expect, it } from "vitest";
import type { OutcomeView } from "./api-outcomes";
import { draftOf, limitsOf, nextStep, parseCriteria, parseDeadline, parseDollars, situationOf, toLocalInput } from "./outcomes";

const job = (over: Partial<OutcomeView> = {}): OutcomeView => ({
  id: "j1", company_id: "c1", employee_id: "e1", employee_name: "Ada", result: "Publish the guide", details: "", plan_first: false,
  status: "active", task_id: "t1", task_status: "in_progress", next_check_in_at: null, limit_hit: null, criteria_state: [],
  working: false, overdue: false, created_at: "2026-01-01T00:00:00Z", started_at: null, ended_at: null, check_ins: [],
  deadline: "2026-02-01T00:00:00Z", cap_micros: 5_000_000, must_ask: [], check_in_hours: 24,
  met: 0, total: 2, spent_micros: 0, unpriced_requests: 0, open_tasks: 1, waiting_approvals: 0,
  ...over,
});

describe("what a job needs", () => {
  it("puts the owner's decision before everything else", () => {
    const j = job({ waiting_approvals: 1, limit_hit: "used up", overdue: true, working: true });
    expect(situationOf(j)).toBe("needs_you");
    expect(nextStep(j)).toBe("review");
  });
  it("offers one step per situation", () => {
    expect(nextStep(job({ status: "draft", task_id: null }))).toBe("start");
    expect(nextStep(job({ limit_hit: "used up" }))).toBe("limits");
    expect(nextStep(job({ status: "paused" }))).toBe("continue");
    expect(nextStep(job())).toBe("continue");
    expect(nextStep(job({ working: true }))).toBe("none");
    expect(nextStep(job({ working: true, overdue: true }))).toBe("limits");
    expect(nextStep(job({ status: "done" }))).toBe("none");
  });
  it("says nothing about the deadline of an ended job", () => {
    expect(situationOf(job({ status: "stopped", waiting_approvals: 2, limit_hit: "x" }))).toBe("stopped");
  });
});

describe("reading the form", () => {
  it("reads dollars exactly and refuses anything else", () => {
    expect(parseDollars("5")).toBe(5_000_000);
    expect(parseDollars(" $0,29 ")).toBe(290_000);
    for (const bad of ["", "0", "-1", "1.234", "5 USD", "1e3"]) expect(parseDollars(bad)).toBeNull();
  });
  it("takes one proof per line without list marks", () => {
    expect(parseCriteria("- The page is online\n\n 2) All links work \n* 3 screenshots")).toEqual(["The page is online", "All links work", "3 screenshots"]);
  });
  it("needs a deadline in the future", () => {
    const now = new Date(2026, 0, 10, 12, 0);
    expect(parseDeadline("2026-01-10T11:59", now)).toBeNull();
    expect(parseDeadline("", now)).toBeNull();
    expect(parseDeadline("2026-01-11T09:00", now)).toBe(new Date(2026, 0, 11, 9, 0).toISOString());
  });
  it("keeps a passed deadline that was not touched, to the second", () => {
    const passed = "2026-01-05T10:20:30.000Z";
    const j = job({ deadline: passed, must_ask: ["publish", "write"] });
    const now = new Date("2026-01-10T00:00:00Z");
    const draft = { ...draftOf(j), dollars: "7.50" };
    expect(draft.deadline).toBe(toLocalInput(new Date(passed)));
    expect(limitsOf(draft, passed, now)).toEqual({ deadline: passed, cap_micros: 7_500_000, must_ask: ["write", "publish"], check_in_hours: 24 });
    expect(limitsOf(draft, null, now)).toBeNull();
  });
});
