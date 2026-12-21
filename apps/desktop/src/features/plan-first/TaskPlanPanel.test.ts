/** Rendering tests for the task screen's plan panel (static markup, no DOM). */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ApprovalRequest } from "@/lib/api";
import type { TaskPlanFirst } from "@/lib/api-plan-first";
import { TaskPlanBody } from "./TaskPlanPanel";
import { PlanFirstForm } from "./PlanFirstSetting";

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
const noop = () => {};

const INFO: TaskPlanFirst = { task_mode: null, effective: { mode: "always" }, required: true, approved: false, plans: [] };
const PENDING = {
  id: "a1",
  tool: "plan.submit",
  status: "pending",
  arguments: { summary: "Split the notes.", steps: ["Read notes.md", "Write a.md"], files: ["notes.md"], risks: "Losing text" },
} as unknown as ApprovalRequest;

describe("TaskPlanBody", () => {
  it("shows the held plan with Approve, Request changes and Edit", () => {
    const out = text(renderToStaticMarkup(createElement(TaskPlanBody, { info: INFO, pending: PENDING, onApprove: noop, onRequestChanges: noop, onSendComments: async () => {}, noteTask: null })));
    expect(out).toContain("This task needs an approved plan before work");
    expect(out).toContain("A plan is required for every task");
    expect(out).toContain("Plan waiting for your decision");
    expect(out).toContain("Split the notes.");
    expect(out).toContain("Read notes.md");
    expect(out).toContain("Losing text");
    expect(out).toContain("Approve");
    expect(out).toContain("Request changes");
    expect(out).toContain("Edit");
    expect(out).toContain("Add a comment");
  });

  it("offers only Deny when the employee is retired or suspended", () => {
    const out = text(renderToStaticMarkup(createElement(TaskPlanBody, { info: INFO, pending: PENDING, denyOnly: "Ada is retired.", onDeny: noop, onApprove: noop, onRequestChanges: noop, onSendComments: async () => {}, noteTask: null })));
    expect(out).toContain("Ada is retired. Deny");
    expect(out).not.toContain("Approve");
    expect(out).not.toContain("Request changes");
    expect(out).not.toContain("Edit");
  });

  it("shows the approved plan once there is no pending one", () => {
    const info: TaskPlanFirst = { ...INFO, approved: true, plans: [{ approval_id: "a1", task_id: "t", run_id: "r", edited: "1. Copy first", edited_by: "user:o", approved_text: "1. Copy first" }] };
    const out = text(renderToStaticMarkup(createElement(TaskPlanBody, { info, pending: null, onApprove: noop, onRequestChanges: noop, onSendComments: async () => {}, noteTask: null })));
    expect(out).toContain("The plan for this task is approved");
    expect(out).toContain("Approved plan");
    expect(out).toContain("1. Copy first");
    expect(out).not.toContain("Request changes");
    expect(out).not.toContain("Add a comment");
  });

  it("takes comments on the approved plan only while the task can still carry a note", () => {
    const info: TaskPlanFirst = { ...INFO, approved: true, plans: [{ approval_id: "a1", task_id: "t", run_id: "r", edited: null, edited_by: null, approved_text: "1. Copy first" }] };
    const body = createElement(TaskPlanBody, { info, pending: null, onApprove: noop, onRequestChanges: noop, onSendComments: async () => {}, noteTask: "t" });
    const out = text(renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, body)));
    expect(out).toContain("1. Copy first");
    expect(out).toContain("Add a comment");
  });
});

describe("PlanFirstForm", () => {
  it("offers inheriting except at company level, and the threshold for large tasks", () => {
    const company = renderToStaticMarkup(createElement(PlanFirstForm, { current: { mode: "large", min_effort: 5 }, canInherit: false, onSave: noop }));
    expect(company).not.toContain("As usual");
    expect(company).toContain("Effort threshold");
    expect(company).toContain('value="5"');
    const task = renderToStaticMarkup(createElement(PlanFirstForm, { current: null, canInherit: true, onSave: noop }));
    expect(task).toContain("As usual");
    expect(task).not.toContain("Effort threshold");
  });
});
