import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { ScheduleCalendar } from "@/lib/api-automations";
import { nextScheduled, runningCount } from "./logic";
import { WorkBarView } from "./WorkBar";

const now = new Date("2026-12-21T10:00:00Z");
const schedule = (occurrences: string[]) => ({ source: { kind: "automation", workflow_id: "w" }, name: "n", company_id: null, company_name: null, schedule: "", occurrences, truncated: false, estimate: null, no_estimate: null, cost_limit_usd: null }) as ScheduleCalendar["schedules"][number];
const calendar = (...s: string[][]): ScheduleCalendar => ({ from: now.toISOString(), to: now.toISOString(), schedules: s.map(schedule) });

describe("nextScheduled", () => {
  it("picks the earliest fire time still ahead across schedules and wakes", () => {
    expect(nextScheduled(calendar(["2026-12-21T14:00:00Z", "2026-12-22T14:00:00Z"], ["2026-12-21T11:30:00Z"]), now)).toBe("2026-12-21T11:30:00Z");
  });
  it("ignores times already past and bad dates, and says nothing when nothing is planned", () => {
    expect(nextScheduled(calendar(["2026-12-21T09:00:00Z", "not a date", "2026-12-21T10:00:00Z"]), now)).toBeNull();
    expect(nextScheduled(calendar(), now)).toBeNull();
    expect(nextScheduled(undefined, now)).toBeNull();
  });
});

describe("runningCount", () => {
  it("adds employees at work and replies being written", () => {
    expect(runningCount(2, 1, false)).toBe(3);
    expect(runningCount(undefined, 0, false)).toBe(0);
  });
  it("is zero while stopped or before the stop state is known", () => {
    expect(runningCount(3, 1, true)).toBe(0);
    expect(runningCount(3, 1, undefined)).toBe(0);
  });
});

const render = (running: number, next: string | null) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(WorkBarView, { running, next })));

describe("WorkBar", () => {
  it("shows how many are working and the next scheduled run, with no Stop of its own", () => {
    const html = render(2, "2026-12-21T14:00:00Z");
    expect(html).toContain("2 working");
    expect(html).toContain("next scheduled run at");
    expect(html).toContain('dateTime="2026-12-21T14:00:00Z"');
    expect(html).not.toContain("Stop");
    expect(html).not.toContain("<button");
  });
  it("leaves out the next run when nothing is scheduled", () => {
    const html = render(1, null);
    expect(html).toContain("1 working");
    expect(html).not.toContain("next scheduled run");
  });
  it("is hidden when nothing runs", () => {
    expect(render(0, "2026-12-21T14:00:00Z")).toBe("");
  });
});
