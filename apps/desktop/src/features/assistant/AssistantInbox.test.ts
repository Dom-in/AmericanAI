/**
 * Rendering tests: vitest runs in node without a DOM library, so these render
 * the inbox parts to static markup and inspect the text.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { Today } from "@/lib/api-assistant";
import type { Clarification, StaffProposal } from "@/lib/api-assistant-staff";
import { ClarificationList, ReviewCompany, StaffProposalList, TodayPanel } from "./AssistantInbox";

function renderHtml(el: ReactElement): string {
  const client = new QueryClient();
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, el)));
}

function render(el: ReactElement): string {
  return renderHtml(el).replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/\s+/g, " ").trim();
}

const COMPANY = "0190f000-0000-7000-8000-000000000001";

const TODAY: Today = {
  needs_you: [{ kind: "task", id: "t1", company_id: COMPANY, company_name: "Acme", title: "Approve the release", detail: "waiting for your OK", status: "reviewing" }],
  in_progress: [],
  done_today: [{ kind: "task", id: "t2", company_id: COMPANY, company_name: "Acme", title: "Fix the login", detail: "", status: "completed" }],
};

const CLARIFY: Clarification = {
  id: "c1",
  conversation_id: "conv",
  request_message_id: null,
  message_id: null,
  topic: "which_company",
  question: "Which company should write the report?",
  candidates: [
    { id: COMPANY, name: "Acme" },
    { id: "0190f000-0000-7000-8000-000000000002", name: "Globex" },
  ],
  suggested_company_id: COMPANY,
  reason: "Acme wrote the last one",
  pending_action: { kind: "task", company: COMPANY, company_name: "Acme", title: "Report", detail: "", acceptance_criteria: [] },
  status: "awaiting",
  answer_message_id: null,
  delegation_id: null,
  created_at: "2026-12-18T09:00:00Z",
  resolved_at: null,
};

function proposal(over: Partial<StaffProposal>): StaffProposal {
  return {
    id: "p1",
    company_id: COMPANY,
    kind: "raise_budget",
    summary: "Raise the monthly budget of Acme",
    action: { type: "raise_budget", company_id: COMPANY, current_monthly_usd: 50, new_monthly_usd: 80 },
    reason: "Spending reached the cap twice",
    reason_source: "model",
    drafted_by: "assistant",
    status: "pending",
    created_at: "2026-12-18T09:00:00Z",
    expires_at: "2026-12-25T09:00:00Z",
    decided_at: null,
    decided_by_user: null,
    decision_note: null,
    applied_at: null,
    apply_result: null,
    apply_note: null,
    ...over,
  };
}

describe("AssistantInbox", () => {
  it("shows Today's groups and leaves out empty ones", () => {
    const text = render(createElement(TodayPanel, { today: TODAY }));
    expect(text).toContain("Needs you · 1");
    expect(text).toContain("Approve the release");
    expect(text).toContain("Done today · 1");
    expect(text).not.toContain("In progress");
  });

  it("says so when today is empty", () => {
    const text = render(createElement(TodayPanel, { today: { needs_you: [], in_progress: [], done_today: [] } }));
    expect(text).toContain("Nothing needs you");
  });

  it("offers a button per candidate company and labels the model's reason", () => {
    const text = render(createElement(ClarificationList, { items: [CLARIFY] }));
    expect(text).toContain("Which company should write the report?");
    expect(text).toContain("Send to Acme");
    expect(text).toContain("Send to Globex");
    expect(text).toContain("The assistant's reasoning: Acme wrote the last one");
  });

  it("hides company buttons when there is no kept request", () => {
    const text = render(createElement(ClarificationList, { items: [{ ...CLARIFY, pending_action: null }] }));
    expect(text).not.toContain("Send to Acme");
    expect(text).toContain("Dismiss");
  });

  it("shows a pending proposal with old and new values and both decisions", () => {
    const text = render(createElement(StaffProposalList, { items: [proposal({})], companies: [{ id: COMPANY, name: "Acme" }] }));
    expect(text).toContain("Monthly budget $50.00 to $80.00");
    expect(text).toContain("Accept and apply");
    expect(text).toContain("Reject");
    expect(text).toContain("The assistant's reasoning:");
  });

  it("shows a recorded failure instead of success", () => {
    const text = render(
      createElement(StaffProposalList, {
        items: [proposal({ status: "accepted", apply_result: "failed", apply_note: "the monthly budget changed since this was proposed", reason_source: "owner" })],
        companies: [],
      }),
    );
    expect(text).toContain("Could not be applied");
    expect(text).toContain("the monthly budget changed");
    expect(text).not.toContain("Accept and apply");
  });

  it("offers the automation switch only for automation proposals", () => {
    const automation = proposal({
      kind: "add_automation",
      action: { type: "add_automation", company_id: COMPANY, employee_id: null, name: "Weekly report", schedule: "every monday at 9:00", task_title: "Write the report", task_description: "" },
    });
    expect(renderHtml(createElement(StaffProposalList, { items: [automation], companies: [] }))).toContain("Switch the automation on now");
    expect(renderHtml(createElement(StaffProposalList, { items: [proposal({})], companies: [] }))).not.toContain("Switch the automation on now");
  });

  it("says for which company each suggested task is", () => {
    const other = "0190f000-0000-7000-8000-000000000002";
    const suggestion = (id: string, company: string) =>
      proposal({
        id,
        company_id: company,
        kind: "add_task",
        drafted_by: "employee",
        action: { type: "add_task", company_id: company, employee_id: "e1", employee_name: "Ada", after_task_id: "t1", after_task_title: "Write the post", title: `Idea ${id}`, description: "" },
      });
    const text = render(
      createElement(StaffProposalList, {
        items: [suggestion("one", COMPANY), suggestion("two", other)],
        companies: [
          { id: COMPANY, name: "Acme" },
          { id: other, name: "Globex" },
        ],
      }),
    );
    expect(text).toMatch(/Acme Ada, after finishing "Write the post" Idea one/);
    expect(text).toMatch(/Globex Ada, after finishing "Write the post" Idea two/);
  });

  it("offers a staffing review only when there are companies", () => {
    expect(render(createElement(ReviewCompany, { companies: [] }))).toBe("");
    expect(render(createElement(ReviewCompany, { companies: [{ id: COMPANY, name: "Acme" }] }))).toContain("Check the team");
  });
});
