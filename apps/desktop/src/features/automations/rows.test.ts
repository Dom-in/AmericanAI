import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { AutomationHealth, AutomationRunView, AutomationView, CalendarSchedule } from "@/lib/api-automations";
import { AutomationRow } from "./AutomationsPage";
import { RunRow } from "./RunHistory";
import { ScheduleRow } from "./ScheduleCalendar";
import { StartWays } from "./StartDialog";

const render = (node: ReactNode) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, node));

const schedule: CalendarSchedule = {
  source: { kind: "automation", workflow_id: "w1" },
  name: "Weekly review",
  company_id: null,
  company_name: null,
  schedule: "Every Monday at 09:00",
  occurrences: [],
  truncated: false,
  estimate: null,
  no_estimate: "no_past_runs",
  cost_limit_usd: 2,
};

describe("automation rows", () => {
  it("shows a run with its result and why it failed", () => {
    const view = {
      workflow_name: "Weekly review",
      run: { id: "r1", status: "failed", trigger: { kind: "schedule", payload: null, event: null, actor: null }, error: "The account reached its request limit.", created_at: "2026-12-14T09:00:00Z" },
    } as unknown as AutomationRunView;
    const html = render(createElement(RunRow, { view, onOpen: () => {} }));
    expect(html).toContain("Failed");
    expect(html).toContain("On schedule");
    expect(html).toContain("The account reached its request limit.");
  });

  it("keeps the cost limit in view as one line, and never invents an estimate", () => {
    const html = render(createElement(ScheduleRow, { schedule, hue: 0 }));
    expect(html).toContain("Asks you above $2.00 a run");
    expect(html).toContain("No estimate yet");
    expect(html).not.toContain("<input");
    expect(render(createElement(ScheduleRow, { schedule: { ...schedule, cost_limit_usd: null }, hue: 0 }))).toContain("Ask me above a cost");
  });

  it("keeps the switch and Run now in view, and the rest behind one named button", () => {
    const view = {
      workflow: { id: "w1", name: "Weekly review", enabled: false, steps: [] },
      company_name: null,
      trigger: "Every Monday at 09:00",
      availability: { unavailable: [{ step: "Send", action: "email", reason: "Not available in this version: no email." }], trigger_note: null, needs_company: false },
      stats: { workflow_id: "w1", total: 0, by_status: {}, average_duration_ms: null, last_run_at: null, last_status: null },
      next_run_at: null,
    } as unknown as AutomationView;
    const html = render(createElement(AutomationRow, { view, onHistory: () => {} }));
    expect(html).toContain("Run now");
    expect(html).toContain("More for Weekly review");
    expect(html).toContain("Not available in this version: no email.");
    expect(html).not.toContain("Delete automation");
  });

  it("shows the last success, the last failure with its reason, and the repeated-failure badge", () => {
    const view = {
      workflow: { id: "w1", name: "Weekly review", enabled: true, steps: [] },
      company_name: null,
      trigger: "Every Monday at 09:00",
      availability: { unavailable: [], trigger_note: null, needs_company: false },
      stats: { workflow_id: "w1", total: 4, by_status: {}, average_duration_ms: null, last_run_at: null, last_status: null },
      next_run_at: null,
    } as unknown as AutomationView;
    const health: AutomationHealth = {
      workflow_id: "w1",
      status: "needs_attention",
      failure_streak: 3,
      last_success_at: "2026-12-01T09:00:00Z",
      last_failure_at: "2026-12-14T09:00:00Z",
      last_error: "The account reached its request limit.\ndetails",
    };
    const html = render(createElement(AutomationRow, { view, health, onHistory: () => {} }));
    expect(html).toContain("Last worked");
    expect(html).toContain("Last failed");
    expect(html).toContain("The account reached its request limit.");
    expect(html).not.toContain("details");
    expect(html).toContain("Failing repeatedly");
    expect(html).toContain("Failed 3 times in a row");

    const recovered = render(createElement(AutomationRow, { view, health: { ...health, failure_streak: 0, status: "healthy" }, onHistory: () => {} }));
    expect(recovered).not.toContain("Failing repeatedly");
    expect(recovered).not.toContain("tone-warn");
    expect(render(createElement(AutomationRow, { view, onHistory: () => {} }))).not.toContain("Last worked");
  });

  it("lists every way to start a new automation as its own button", () => {
    const way = { icon: () => null, open: () => {} } as unknown as { icon: never; open: () => void };
    const ways = [
      { ...way, key: "a", title: "From a starter", hint: "Pick one." },
      { ...way, key: "b", title: "When something happens", hint: "For example." },
    ];
    const html = render(createElement(StartWays, { ways, onPick: () => {} }));
    expect(html.match(/<button/g)).toHaveLength(2);
    expect(html).toContain("When something happens");
  });

  it("says when it runs after another automation, and warns when that one is off or gone", () => {
    const view = (state: string) =>
      ({
        workflow: { id: "w1", name: "Weekly review", enabled: true, steps: [] },
        company_name: null,
        trigger: "Every Monday at 09:00",
        run_after: { workflow_id: "w2", name: "Morning summary", state },
        availability: { unavailable: [], trigger_note: null, needs_company: false },
        stats: { workflow_id: "w1", total: 0, by_status: {}, average_duration_ms: null, last_run_at: null, last_status: null },
        next_run_at: null,
      }) as unknown as AutomationView;
    const html = (state: string) => render(createElement(AutomationRow, { view: view(state), onHistory: () => {} }));
    expect(html("on")).toContain("Morning summary");
    expect(html("on")).not.toContain("Every Monday at 09:00");
    expect(html("on")).not.toContain("tone-warn");
    expect(html("off")).toContain("tone-warn");
    expect(html("deleted")).toContain("tone-warn");
  });
});
