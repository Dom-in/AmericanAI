/** Rendered to static markup: vitest runs in node without a DOM library. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { isTaskSuggestion, type SuggestedWork, type TaskSuggestion } from "@/lib/api-suggested-work";
import { SuggestionCard } from "./SuggestionCard";
import { SuggestedWorkView } from "./SuggestedWorkPanel";

const html = (el: ReactElement) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, el));
const text = (el: ReactElement) =>
  html(el)
    .replace(/<[^>]+>/g, " ")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/\s+/g, " ")
    .trim();

const COMPANY = "0190f000-0000-7000-8000-000000000001";

const SUGGESTION: TaskSuggestion = {
  id: "p1",
  company_id: COMPANY,
  kind: "add_task",
  summary: "Add the task",
  action: { type: "add_task", company_id: COMPANY, employee_id: "e1", employee_name: "Ada", after_task_id: "t1", after_task_title: "Write the post", title: "Translate the post", description: "Into <b>Polish</b>." },
  reason: "Most readers are Polish.",
  reason_source: "model",
  drafted_by: "employee",
  status: "pending",
  created_at: "2026-12-20T09:00:00Z",
  expires_at: "2026-12-27T09:00:00Z",
  decided_at: null,
  decided_by_user: null,
  decision_note: null,
  applied_at: null,
  apply_result: null,
  apply_note: null,
};

const work = (over: Partial<SuggestedWork>): SuggestedWork => ({
  company_id: COMPANY,
  enabled: true,
  daily_limit: 3,
  used_today: 1,
  max_daily_limit: 10,
  waiting: [],
  last_check: null,
  ...over,
});
const view = (w: SuggestedWork) => createElement(SuggestedWorkView, { work: w, onSave: vi.fn() });

describe("SuggestionCard", () => {
  it("shows who, after what, why, and both decisions", () => {
    const out = text(createElement(SuggestionCard, { proposal: SUGGESTION }));
    expect(out).toContain('Ada, after finishing "Write the post"');
    expect(out).toContain("Translate the post");
    expect(out).toContain("Why: Most readers are Polish.");
    expect(out).toContain("Add to tasks");
    expect(out).toContain("Dismiss");
  });

  it("shows the model's text as text, never as markup", () => {
    expect(html(createElement(SuggestionCard, { proposal: SUGGESTION }))).toContain("Into &lt;b&gt;Polish&lt;/b&gt;.");
  });

  it("is only for suggested tasks", () => {
    expect(isTaskSuggestion(SUGGESTION)).toBe(true);
    expect(isTaskSuggestion({ ...SUGGESTION, kind: "raise_budget", action: { type: "raise_budget", company_id: COMPANY, current_monthly_usd: 1, new_monthly_usd: 2 } })).toBe(false);
  });
});

describe("SuggestedWorkView", () => {
  it("off: says what it costs before it is switched on, and offers no limit yet", () => {
    const out = text(view(work({ enabled: false, used_today: 0 })));
    expect(out).toContain("Nothing starts by itself");
    expect(out).toContain("it costs money");
    expect(out).not.toContain("used");
  });

  it("off: suggestions made earlier can still be decided", () => {
    expect(text(view(work({ enabled: false, waiting: [SUGGESTION] })))).toContain("Add to tasks");
  });

  it("on: shows the limit and real use", () => {
    const out = text(view(work({})));
    expect(out).toContain("1 of 3 used");
    expect(out).toContain("No suggestions waiting");
  });

  it("tells a spending limit apart from no ideas", () => {
    const last = (outcome: "blocked" | "nothing", detail: string | null) => work({ last_check: { employee_name: "Ada", outcome, detail, at: "2026-12-20T09:00:00Z" } });
    expect(text(view(last("blocked", "the monthly budget is used up")))).toMatch(/spending limit stopped it\. the monthly budget is used up/);
    expect(text(view(last("nothing", null)))).toContain("had nothing to suggest");
  });
});
