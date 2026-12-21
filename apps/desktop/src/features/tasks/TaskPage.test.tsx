import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it } from "vitest";
import type { TaskStatus, TaskView } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { TaskPage } from "./TaskPage";

const REASON = "the disk is full";

function show(status: TaskStatus, assignee: string | null = "e1") {
  const at = "2026-12-21T10:00:00Z";
  const failed = status === "failed";
  const view = {
    detail: {
      task: {
        id: "t1", company: "c1", project: null, parent: null, department: null, assignee, title: "Write a page", description: "",
        priority: "normal", status, status_reason: failed ? { kind: "failed", message: REASON } : null,
        spec: { kind: null, acceptance_criteria: [], required_skills: [], required_tools: [], required_capabilities: [], estimated_effort: null, budget_usd: null, model_policy: null, attachments: [] },
        result: failed ? { summary: "", deliverables: [], evidence: [], test_results: null, failure: { category: "other", message: REASON }, completion_report: null } : null,
        deadline: null, created_at: at, updated_at: at, completed_at: null, milestone: null, category: "other", phase: null,
        responsible_manager: null, progress_note: null, started_at: at, status_changed_at: at, rank: 0,
      },
      dependencies: [], dependents: [], subtasks: [], blocking: [], unverified_criteria: [], verified: false,
      progress: { done: 0, total: 0 }, column: "done", actual_seconds: 0,
    },
    company_name: "Acme",
    assignee: assignee ? { id: assignee, name: "Ada", title: "Writer" } : null,
    timeline: [], runs: [], tool_calls: [], approvals: [], executing: false, last_error: null,
  } as unknown as TaskView;
  const client = new QueryClient();
  client.setQueryData(queryKeys.taskDetail("t1"), view);
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/tasks/t1"]}>
        <Routes>
          <Route path="/tasks/:taskId" element={<TaskPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("the start button of a task", () => {
  it("offers a failed task again, and says once why it failed", () => {
    const html = show("failed");
    expect(html).toContain("Retry");
    expect(html.split(REASON)).toHaveLength(2);
  });

  it("is not there for a finished task, or a failed one nobody has", () => {
    expect(show("completed")).not.toContain("Retry");
    expect(show("failed", null)).not.toContain("Retry");
  });

  it("still says start for a new task", () => {
    const html = show("ready");
    expect(html).toContain("Start work");
    expect(html).not.toContain("Retry");
  });
});
