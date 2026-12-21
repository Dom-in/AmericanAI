import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it } from "vitest";
import type { TaskStatus, TaskView } from "@/lib/api";
import { runStatusKey, type RunReason } from "@/lib/api-run-status";
import { queryKeys } from "@/lib/events";
import { TaskPage } from "./TaskPage";

const REASON = "the disk is full";

function show(status: TaskStatus, assignee: string | null = "e1", stoppedBy: RunReason | null = null, reason: string | null = null) {
  const at = "2026-12-21T10:00:00Z";
  const failed = status === "failed";
  const view = {
    detail: {
      task: {
        id: "t1", company: "c1", project: null, parent: null, department: null, assignee, title: "Write a page", description: "",
        priority: "normal", status, status_reason: failed || stoppedBy ? { kind: "failed", message: REASON } : reason ? { kind: "reviewing", message: reason } : null,
        spec: { kind: null, acceptance_criteria: [], required_skills: [], required_tools: [], required_capabilities: [], estimated_effort: null, budget_usd: null, model_policy: null, attachments: [] },
        result: status === "reviewing" ? { summary: "A page is written.", deliverables: [], evidence: [], test_results: null, failure: null, completion_report: null } : failed ? { summary: "", deliverables: [], evidence: [], test_results: null, failure: { category: "other", message: REASON }, completion_report: null } : null,
        deadline: null, created_at: at, updated_at: at, completed_at: null, milestone: null, category: "other", phase: null,
        responsible_manager: null, progress_note: null, started_at: at, status_changed_at: at, rank: 0,
      },
      dependencies: [], dependents: [], subtasks: [], blocking: [], unverified_criteria: [], verified: false,
      progress: { done: 0, total: 0 }, column: "done", actual_seconds: 0,
    },
    company_name: "Acme",
    assignee: assignee ? { id: assignee, name: "Ada", title: "Writer" } : null,
    timeline: [], runs: stoppedBy ? [{ id: "r1", employee_id: "e1", employee_name: "Ada", company_id: "c1", task_id: "t1", status: "blocked", steps: 0, created_at: at, updated_at: at, executing: false, stop_requested: false }] : [], tool_calls: [], approvals: [], executing: false, last_error: null,
  } as unknown as TaskView;
  const client = new QueryClient();
  client.setQueryData(queryKeys.taskDetail("t1"), view);
  const line = { run_id: "r1", employee_id: "e1", employee_name: "Ada", task_id: "t1", task_title: "Write a page", phase: "stopped", reason: stoppedBy, keep_going: "start_again", blocked_by: null };
  if (stoppedBy) client.setQueryData(runStatusKey({ runId: "r1" }), line);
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

  it("gives way to what only the owner can put right", () => {
    const html = show("blocked", "e1", "files_not_allowed");
    expect(html).toContain("Ada may not change files yet");
    expect(html).toContain("Allow Ada to change files");
    expect(html).not.toContain("Continue work");
    expect(html).not.toContain(REASON);
    const other = show("blocked", "e1", "blocker");
    expect(other).toContain("Continue work");
    expect(other).toContain(REASON);
  });

  it("still says start for a new task", () => {
    const html = show("ready");
    expect(html).toContain("Start work");
    expect(html).not.toContain("Retry");
  });

  it("says once that the work waits for the owner's check", () => {
    const html = show("reviewing", "e1", null, "claude-code finished; its changes await review");
    expect(html).toContain("Done. The result is waiting for your check.");
    expect(html).not.toContain("The work is finished and waits for your check.");
    // A reason that says more than the status mark still shows.
    const device = show("reviewing", "e1", null, 'Done on paired device "Laptop"; awaiting review. The result has not been verified.');
    expect(device).toContain("Laptop");
  });
});
