import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { CompanyOverviewPanel } from "@/features/companies/CompanyOverviewPanel";
import { TodayPanel } from "@/features/home/TodayPanel";
import type { AgentStatus, Briefing, Company, CompanyOverview, RunSummary } from "./api";
import { queryKeys } from "./events";
import { needsYou, startOfToday } from "./today";
import { splitWork } from "./work";

const run = (id: string, status: AgentStatus, executing = true): RunSummary =>
  ({ id, employee_id: `e-${id}`, employee_name: `Name ${id}`, employee_title: "t", company_id: "c1", task_id: `t-${id}`, task_title: `Task ${id}`, status, status_reason: null, current_model: null, steps: 0, model_switches: 0, input_tokens: 0, output_tokens: 0, last_completed_action: null, next_action: null, created_at: "2026-12-20T10:00:00Z", updated_at: "2026-12-20T10:00:00Z", finished_at: null, executing, stop_requested: false }) as RunSummary;

const briefing = (working: RunSummary[], waiting_runs: RunSummary[]): Briefing => ({ companies: [{ id: "c1", name: "My company", headcount: 1, open_tasks: 1 }], pending_approvals: [], reviewing_tasks: [], blocked_tasks: [], failed_tasks: [], waiting_runs, working, work_errors: [], recovery: null });

describe("one meaning of working and waiting", () => {
  it("counts only moving work as working; a run held up is waiting, once", () => {
    const busy = run("a", "working");
    const noModel = run("b", "waiting_for_resources", false);
    const askedInWorking = run("c", "waiting_for_approval");
    const ended = run("d", "completed");
    const split = splitWork({ working: [busy, askedInWorking, ended], waiting_runs: [noModel, askedInWorking] });
    expect(split.working.map((r) => r.id)).toEqual(["a"]);
    expect(split.waiting.map((r) => r.id)).toEqual(["c", "b"]);
  });

  it("never calls a waiting run done or working on Start", () => {
    const b = briefing([], [run("b", "waiting_for_resources", false)]);
    expect(splitWork(b).working).toEqual([]);
    expect(needsYou(b).map((n) => n.key)).toEqual(["w-b"]);
  });
});

function html(node: ReturnType<typeof createElement>, data: [readonly unknown[], unknown][]) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, enabled: false } } });
  for (const [key, value] of data) client.setQueryData(key, value);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, node)));
}

describe("Start and the company page agree", () => {
  const waiting = run("b", "waiting_for_resources", false);
  const company = { id: "c1", name: "My company", mission: "", description: null, policy: { approval_policy: "ask_high_risk" }, monthly_budget_usd: null } as unknown as Company;
  const overview = {
    company,
    stats: { headcount: 1, departments: 0, retired: 0 },
    task_stats: { counts: { remaining: 1, completed: 1, blocked: 0, overdue: 0 } },
    working: [],
    waiting_runs: [waiting],
    pending_approvals: 0,
    blocked_tasks: [],
    reviewing_tasks: [],
  } as unknown as CompanyOverview;

  it("Start lists the waiting run under what waits for you, nobody as working", () => {
    const out = html(createElement(TodayPanel), [
      [queryKeys.briefing, briefing([], [waiting])],
      [queryKeys.tasksDoneSince(startOfToday()), []],
    ]);
    expect(out).toContain("Name b: waiting for a model");
    expect(out).toContain("Nobody is working");
  });

  it("the company page puts the same run under waiting, not working now", () => {
    const out = html(createElement(CompanyOverviewPanel, { company, onEdit: () => undefined, onDelete: () => undefined }), [[queryKeys.companyOverview("c1"), overview]]);
    const workingAt = out.lastIndexOf("Working now");
    const nobody = out.indexOf("Nobody is working");
    expect(nobody).toBeGreaterThan(workingAt);
    expect(out.indexOf("Name b")).toBeLessThan(workingAt);
    expect(out).toContain("1 held up");
  });
});
