/** Rendering tests: static markup in node, like the other component tests. */
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { groupByTask, type ActivityNames } from "@/lib/activity";
import type { AppEvent } from "@/lib/api";
import { EventRow, TaskGroup, type RowContext } from "./ActivityRows";

const names: ActivityNames = {
  companies: { c1: "Studio" },
  employees: { e1: { name: "Ada", title: "Writer", company_id: "c1" } },
  tasks: { t1: { title: "Write the brief", company_id: "c1" } },
};
const ev = (id: string, payload: unknown, kind = "task_updated"): AppEvent => ({ id, kind, at: "2026-01-01T10:00:00Z", summary: `Event ${id}`, payload });
const context = (o: Partial<RowContext> = {}): RowContext => ({ names, filters: { company: null, employee: null, task: null }, expanded: new Set(), onToggle: () => {}, onTask: () => {}, ...o });
const render = (el: ReactElement) => renderToStaticMarkup(createElement(MemoryRouter, null, el));

describe("activity rows", () => {
  it("says what happened, who did it and where it can be opened", () => {
    const html = render(createElement(EventRow, { event: ev("1", { task_id: "t1", employee_id: "e1", run_id: "r1" }), context: context() }));
    expect(html).toContain("Event 1");
    expect(html).toContain('href="/employees/e1"');
    expect(html).toContain('href="/agents/r1"');
    expect(html).toContain("Write the brief");
    expect(html).toContain("Studio");
  });

  it("leaves out what the filters already say", () => {
    const html = render(createElement(EventRow, { event: ev("1", { task_id: "t1", employee_id: "e1" }), context: context({ filters: { company: "c1", employee: "e1", task: "t1" } }) }));
    expect(html).not.toContain("Studio");
    expect(html).not.toContain("Write the brief");
    expect(html).not.toContain("/employees/e1");
  });

  it("keeps the technical payload folded until asked, and offers no arrow without one", () => {
    const event = ev("1", { code: "abc" });
    const folded = render(createElement(EventRow, { event, context: context() }));
    expect(folded).toContain('aria-expanded="false"');
    expect(folded).not.toContain("abc");
    expect(render(createElement(EventRow, { event, context: context({ expanded: new Set(["1"]) }) }))).toContain("abc");
    expect(render(createElement(EventRow, { event: ev("2", null), context: context() }))).not.toContain("aria-expanded");
  });

  it("never puts a control inside another control", () => {
    const [item] = groupByTask([ev("1", { task_id: "t1", employee_id: "e1" }), ev("2", { task_id: "t1", employee_id: "e1" }, "agent_failed")], (e) => e.kind === "agent_failed");
    if (item?.type !== "task") throw new Error("expected a task group");
    const html = render(createElement(TaskGroup, { item, context: context({ expanded: new Set(["g-1"]) }) }));
    expect(html).toContain("1 failed");
    expect(html).not.toContain('role="button"');
    for (const button of html.match(/<button[\s\S]*?<\/button>/g) ?? []) expect(button.slice(1)).not.toMatch(/<(button|a)\b/);
  });
});
