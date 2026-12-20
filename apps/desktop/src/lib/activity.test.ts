import { describe, expect, it } from "vitest";
import type { AppEvent } from "./api";
import { dayLabel, describeRefs, eventRefs, formatSpan, groupByTask, mergeNames, sinceFor, splitByDay, type ActivityNames } from "./activity";

const ev = (id: string, at: string, payload: unknown, kind = "task_updated"): AppEvent => ({ id, kind, at, summary: id, payload });
const names: ActivityNames = {
  companies: { c1: "Studio" },
  employees: { e1: { name: "Ada", title: "Writer", company_id: "c1" } },
  tasks: { t1: { title: "Write the brief", company_id: "c1" } },
};

describe("event references", () => {
  it("reads ids from the payload and falls back to the task's company", () => {
    expect(eventRefs(ev("1", "2026-01-01T00:00:00Z", { task_id: "t1", assignee_id: "e1" }), names)).toEqual({ companyId: "c1", employeeId: "e1", taskId: "t1" });
    expect(eventRefs(ev("1", "2026-01-01T00:00:00Z", null))).toEqual({ companyId: null, employeeId: null, taskId: null });
  });
  it("names what it can and says removed for the rest", () => {
    const refs = { companyId: "c1", employeeId: "e9", taskId: "t1" };
    expect(describeRefs(refs, names, { company: true, employee: true, task: true })).toEqual(["a removed employee", "Write the brief", "Studio"]);
    expect(describeRefs(refs, names, { company: false, employee: false, task: true })).toEqual(["Write the brief"]);
  });
  it("merges names across pages", () => {
    const merged = mergeNames([{ names }, { names: { companies: { c2: "Other" }, employees: {}, tasks: {} } }, {}]);
    expect(Object.keys(merged.companies)).toEqual(["c1", "c2"]);
  });
});

describe("splitting by day", () => {
  const now = new Date(2026, 0, 5, 12, 0);
  const at = (day: number, hour: number) => new Date(2026, 0, day, hour).toISOString();
  it("puts each item under its local day, newest first", () => {
    const items = groupByTask([ev("a", at(5, 9), null), ev("b", at(5, 8), null), ev("c", at(4, 23), null), ev("d", at(1, 1), null)], () => false);
    const days = splitByDay(items, now);
    expect(days.map((d) => [d.key, d.items.length])).toEqual([["a", 2], ["c", 1], ["d", 1]]);
    expect(new Set(days.map((d) => d.day)).size).toBe(3);
  });
  it("keeps a task group that crosses midnight under its newest event", () => {
    const items = groupByTask([ev("a", at(5, 0), { task_id: "t1" }), ev("b", at(4, 23), { task_id: "t1" }), ev("c", at(4, 22), null)], () => false);
    const days = splitByDay(items, now);
    expect(days.map((d) => d.items.map((i) => i.type))).toEqual([["task"], ["event"]]);
    expect(days[1]!.key).toBe("c");
  });
  it("has no days without items", () => {
    expect(splitByDay([], now)).toEqual([]);
  });
});

describe("grouping by task", () => {
  it("groups consecutive events of one task and leaves the rest alone", () => {
    const events = [
      ev("a", "2026-01-01T10:02:10Z", { task_id: "t1", employee_id: "e1" }),
      ev("b", "2026-01-01T10:01:00Z", { task_id: "t1", employee_id: "e2" }, "agent_failed"),
      ev("c", "2026-01-01T10:00:00Z", { task_id: "t1", employee_id: "e1" }),
      ev("d", "2026-01-01T09:00:00Z", { task_id: "t2" }),
      ev("e", "2026-01-01T08:00:00Z", null),
      ev("f", "2026-01-01T07:00:00Z", { task_id: "t1" }),
    ];
    const items = groupByTask(events, (e) => e.kind === "agent_failed");
    expect(items.map((i) => (i.type === "task" ? `task:${i.taskId}:${i.events.length}` : i.event.id))).toEqual(["task:t1:3", "d", "e", "f"]);
    const g = items[0]!;
    if (g.type !== "task") throw new Error("expected a group");
    expect(g.employeeIds).toEqual(["e1", "e2"]);
    expect(g.failed).toBe(1);
    expect(g.spanMs).toBe(130_000);
    expect(g.key).toBe("a");
  });
});

describe("time", () => {
  it("formats spans", () => {
    expect(formatSpan(45_000)).toBe("45 s");
    expect(formatSpan(130_000)).toBe("2 min 10 s");
    expect(formatSpan(3_600_000 * 3 + 300_000)).toBe("3 h 5 min");
    expect(formatSpan(120_000)).toBe("2 min");
  });
  it("computes range bounds", () => {
    const now = new Date(2026, 5, 15, 14, 30);
    expect(sinceFor("all", now)).toBeNull();
    expect(new Date(sinceFor("hour", now)!).getTime()).toBe(now.getTime() - 3_600_000);
    expect(new Date(sinceFor("today", now)!).getHours()).toBe(0);
  });
  it("labels days", () => {
    const now = new Date(2026, 5, 15, 14, 30);
    expect(dayLabel(new Date(2026, 5, 15, 1).toISOString(), now)).toBe("Today");
    expect(dayLabel(new Date(2026, 5, 14, 23).toISOString(), now)).toBe("Yesterday");
    expect(dayLabel(new Date(2026, 5, 10, 9).toISOString(), now)).toContain("June 10");
  });
});
