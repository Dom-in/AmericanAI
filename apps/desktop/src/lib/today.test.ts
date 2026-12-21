import { describe, expect, it } from "vitest";
import type { Briefing } from "./api";
import { needsYou, startOfToday } from "./today";

const task = (id: string, status: string) => ({ id, title: `task ${id}`, status, priority: "normal", status_reason: null, company_id: "c", company_name: "C", assignee_id: null, assignee_name: "Ann", updated_at: "", criteria: 0, executing: false });
const run = (id: string, status: string) => ({ id, employee_id: "e", employee_name: "Bo", employee_title: "t", company_id: "c", task_id: null, task_title: "x", status, status_reason: null, current_model: null, steps: 0, model_switches: 0, input_tokens: 0, output_tokens: 0 });
const empty: Briefing = { companies: [], pending_approvals: [], reviewing_tasks: [], blocked_tasks: [], failed_tasks: [], waiting_runs: [], working: [], work_errors: [], recovery: null };

describe("today panel", () => {
  it("says plainly that work waits for an AI, never the app's technical reason", () => {
    const stuck = { ...run("w", "waiting_for_resources"), status_reason: "all options exhausted: mock-fast on \"Trial\": account disabled" };
    const [item] = needsYou({ ...empty, waiting_runs: [stuck] } as unknown as Briefing);
    expect(item!.detail).toBe("Waits until an AI can take this work. Connect one, or check your AI accounts.");
    const paused = { ...run("p", "paused"), status_reason: "paused by the owner" };
    expect(needsYou({ ...empty, waiting_runs: [paused] } as unknown as Briefing)[0]!.detail, "other reasons stay").toBe("paused by the owner");
  });

  it("is empty when nothing waits", () => {
    expect(needsYou(empty)).toEqual([]);
  });

  it("links every item to where it is acted on, decisions first", () => {
    const b = {
      ...empty,
      pending_approvals: [{ request: { id: "ap", tool: "fs.write", summary: "write a file" }, employee_name: "Bo" }],
      reviewing_tasks: [task("r", "reviewing")],
      work_errors: [{ task_id: "t1", at: "", code: "x", message: "no model" }],
      blocked_tasks: [task("b", "blocked")],
      failed_tasks: [task("f", "failed")],
      waiting_runs: [run("w1", "waiting_for_approval"), run("w2", "paused")],
      recovery: { interrupted: [{ run_id: "i", task_id: null, employee_id: "e", employee_name: "Cy", objective: "", resumed: false, not_resumed_reason: "gone" }], readiness_changes: 0 },
    } as unknown as Briefing;
    const items = needsYou(b);
    expect(items.map((i) => i.kind)).toEqual(["approval", "review", "error", "blocked", "failed", "waiting", "interrupted"]);
    expect(items.map((i) => i.to)).toEqual(["/reviews", "/reviews", "/tasks/t1", "/tasks/b", "/tasks/f", "/agents/w2", "/agents/i"]);
    expect(items[2]!.dismissTask).toBe("t1");
    expect(items[0]!.title).toBe("Bo wants to change files");
  });

  it("lists an employee's question with the decisions, linked to where it is answered", () => {
    const asked = { ...run("w1", "waiting_for_approval"), question_id: "q1" };
    const items = needsYou({ ...empty, waiting_runs: [asked], reviewing_tasks: [task("r", "reviewing")] } as unknown as Briefing);
    expect(items.map((i) => [i.key, i.to])).toEqual([
      ["q-q1", "/questions"],
      ["r-r", "/reviews"],
    ]);
    expect(items[0]).toMatchObject({ title: "Bo has a question for you", detail: "x" });
  });

  it("starts today at local midnight", () => {
    const since = new Date(startOfToday(new Date(2026, 11, 18, 15, 30)));
    expect([since.getFullYear(), since.getMonth(), since.getDate(), since.getHours(), since.getMinutes()]).toEqual([2026, 11, 18, 0, 0]);
  });
});
