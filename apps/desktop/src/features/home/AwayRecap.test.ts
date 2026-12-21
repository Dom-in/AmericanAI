import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement as h } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { Briefing, UsageSummary } from "@/lib/api";
import { QUESTIONS_KEY } from "@/lib/api-questions";
import { queryKeys } from "@/lib/events";
import { AwayRecapCard } from "./AwayRecap";

const SINCE = "2026-12-21T01:00:00.000Z";
const AFTER = "2026-12-21T03:00:00.000Z";
const empty: Briefing = { companies: [], pending_approvals: [], reviewing_tasks: [], blocked_tasks: [], failed_tasks: [], waiting_runs: [], working: [], work_errors: [], recovery: null };
const done = { id: "d1", title: "Write the notes", status: "done", priority: "normal", status_reason: null, company_id: "c", company_name: "C", assignee_id: null, assignee_name: "Ann", updated_at: AFTER, criteria: 0, executing: false };

function html(finished: unknown[], usage: UsageSummary, role = "owner"): string {
  const client = new QueryClient();
  client.setQueryData(queryKeys.session, { mode: "unlocked", locked: false, user: { id: "u1", display_name: "Sam", role }, candidates: [], idle_timeout_secs: 0, available: true });
  client.setQueryData(queryKeys.briefing, empty);
  client.setQueryData(queryKeys.tasksDoneSince(SINCE), finished);
  client.setQueryData(QUESTIONS_KEY, []);
  client.setQueryData(queryKeys.usageSummary(SINCE, null), usage);
  return renderToStaticMarkup(h(QueryClientProvider, { client }, h(MemoryRouter, null, h(AwayRecapCard, { since: SINCE, onDismiss: () => {} }))));
}

describe("AwayRecapCard", () => {
  it("lists what happened, each line a link to where to act", () => {
    const out = html([done], { requests: 2, failures: 0, input_tokens: 1, output_tokens: 1, known_cost_usd: 0.25, requests_with_unknown_cost: 2 });
    expect(out).toContain("While you were away");
    expect(out).toContain('href="/tasks/d1"');
    expect(out).toContain("1 task finished");
    expect(out).toContain("Write the notes");
    expect(out).toContain("$0.25 spent on AI, plus 2 uses with unknown cost");
    expect(out).toContain('href="/analytics"');
  });

  it("leaves spending out for a role that may not read it", () => {
    const out = html([done], { requests: 2, failures: 0, input_tokens: 1, output_tokens: 1, known_cost_usd: 0.25, requests_with_unknown_cost: 2 }, "member");
    expect(out).toContain("1 task finished");
    expect(out).not.toContain("spent on AI");
    expect(out).not.toContain('href="/analytics"');
  });

  it("renders nothing when nothing happened", () => {
    expect(html([], { requests: 0, failures: 0, input_tokens: 0, output_tokens: 0, known_cost_usd: 0, requests_with_unknown_cost: 0 })).toBe("");
  });
});
