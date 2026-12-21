import { describe, expect, it } from "vitest";
import type { CalendarSchedule } from "./api-automations";
import { byDay, dayKey, estimateView, parseLimit, shiftAnchor, viewRange } from "./schedule-calendar";

const schedule = (over: Partial<CalendarSchedule>): CalendarSchedule => ({
  source: { kind: "automation", workflow_id: "w1" },
  name: "Nightly",
  company_id: null,
  company_name: null,
  schedule: "Every day at 09:00 UTC",
  occurrences: [],
  truncated: false,
  estimate: null,
  no_estimate: "no_past_runs",
  cost_limit_usd: null,
  ...over,
});

describe("schedule calendar ranges", () => {
  it("a week starts on Monday and has seven days", () => {
    // Wednesday 16 December 2026.
    const r = viewRange("week", new Date(2026, 11, 16, 15, 30));
    expect(dayKey(r.from)).toBe("2026-12-14");
    expect(dayKey(r.to)).toBe("2026-12-21");
    expect(r.days.map(dayKey)).toEqual(["2026-12-14", "2026-12-15", "2026-12-16", "2026-12-17", "2026-12-18", "2026-12-19", "2026-12-20"]);
  });

  it("a week starting on Sunday goes back to the Monday before", () => {
    expect(dayKey(viewRange("week", new Date(2026, 11, 20)).from)).toBe("2026-12-14");
  });

  it("a month is its calendar days and a day is one day", () => {
    const feb = viewRange("month", new Date(2028, 1, 10));
    expect(feb.days).toHaveLength(29);
    expect(dayKey(feb.to)).toBe("2028-03-01");
    const day = viewRange("day", new Date(2026, 11, 31, 23, 59));
    expect(day.days.map(dayKey)).toEqual(["2026-12-31"]);
    expect(dayKey(day.to)).toBe("2027-01-01");
  });

  it("moves by one view", () => {
    expect(dayKey(shiftAnchor("day", new Date(2026, 11, 31), 1))).toBe("2027-01-01");
    expect(dayKey(shiftAnchor("week", new Date(2026, 11, 16), -1))).toBe("2026-12-09");
    expect(dayKey(shiftAnchor("month", new Date(2026, 0, 31), 1))).toBe("2026-02-01");
  });
});

describe("fire times by day", () => {
  it("groups by local day in time order across schedules", () => {
    const a = new Date(2026, 11, 16, 9, 0).toISOString();
    const b = new Date(2026, 11, 16, 7, 30).toISOString();
    const c = new Date(2026, 11, 17, 9, 0).toISOString();
    const days = byDay([schedule({ occurrences: [a, c] }), schedule({ name: "Morning", occurrences: [b, "not a time"] })]);
    expect([...days.keys()].sort()).toEqual(["2026-12-16", "2026-12-17"]);
    expect(days.get("2026-12-16")?.map((o) => o.schedule)).toEqual([1, 0]);
    expect(days.get("2026-12-17")).toHaveLength(1);
  });
});

describe("monthly estimate", () => {
  it("states its basis when there is history", () => {
    const e = estimateView(
      schedule({
        no_estimate: null,
        estimate: { runs: 6, runs_left_out: 1, per_run_low_usd: 0.1, per_run_high_usd: 0.4, runs_per_month: 30, monthly_low_usd: 3, monthly_high_usd: 12 },
      }),
    );
    expect(e.hasFigure).toBe(true);
    expect(e.text).toBe("$3.00–$12.00 a month");
    expect(e.basis).toContain("From 6 past runs");
    expect(e.basis).toContain("30 runs in the next 30 days");
    expect(e.basis).toContain("1 run with an unrecorded price is left out.");
  });

  it("says no estimate yet without history, never $0", () => {
    const e = estimateView(schedule({}));
    expect(e.hasFigure).toBe(false);
    expect(e.text).toBe("No estimate yet");
    expect(e.text).not.toContain("$");
    expect(e.basis).toBe("It has not finished a run yet.");
    expect(estimateView(schedule({ source: { kind: "wake_timer", employee_id: "e1", interval_minutes: 60 }, no_estimate: "not_recorded" })).basis).toContain("not recorded");
  });

  it("shows a single figure when every past run cost the same", () => {
    const e = estimateView(schedule({ no_estimate: null, estimate: { runs: 2, runs_left_out: 0, per_run_low_usd: 1, per_run_high_usd: 1, runs_per_month: 4, monthly_low_usd: 4, monthly_high_usd: 4 } }));
    expect(e.text).toBe("$4.00 a month");
  });
});

describe("cost limit input", () => {
  it("accepts positive amounts up to 100,000 and empty for no limit", () => {
    expect(parseLimit("")).toBeNull();
    expect(parseLimit("  ")).toBeNull();
    expect(parseLimit("5")).toBe(5);
    expect(parseLimit("$2.50")).toBe(2.5);
    expect(parseLimit("0,75")).toBe(0.75);
    expect(parseLimit("0")).toBe("invalid");
    expect(parseLimit("-1")).toBe("invalid");
    expect(parseLimit("abc")).toBe("invalid");
    expect(parseLimit("100001")).toBe("invalid");
  });
});
