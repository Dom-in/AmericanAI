/** The closing line for every recorded reason (static markup, no DOM). */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { KEEP_GOING_BLOCKS, RUN_REASONS, type RunStatusLine } from "@/lib/api-run-status";
import { hasMessage } from "@/lib/i18n";
import { toneOf } from "./logic";
import { RunStatusView } from "./RunStatus";

const LINE: RunStatusLine = {
  run_id: "run-1",
  task_id: "task-1",
  employee_id: "emp-1",
  employee_name: "Ada",
  phase: "stopped",
  reason: "interrupted",
  since: "2026-12-20T10:00:00Z",
  steps: 12,
  approval_id: null,
  tool: null,
  retry_at: null,
  detail: null,
  keep_going: "continue",
  blocked_by: null,
};
const html = (line: Partial<RunStatusLine>, error: Error | null = null) =>
  renderToStaticMarkup(createElement(MemoryRouter, null, createElement(RunStatusView, { line: { ...LINE, ...line }, error, onKeepGoing: () => undefined })));

describe("RunStatusView", () => {
  it("has words for every reason and every block", () => {
    for (const r of RUN_REASONS) expect(hasMessage(`runStatus.line.${r}`), r).toBe(true);
    for (const b of KEEP_GOING_BLOCKS) expect(hasMessage(`runStatus.block.${b}`), b).toBe(true);
  });

  it("offers Keep going when the run can continue", () => {
    const out = html({});
    expect(out).toContain("the app closed or was interrupted");
    expect(out).toContain("Keep going");
    expect(out).not.toContain("Start again");
  });

  it("calls a new run what it is", () => {
    const out = html({ reason: "step_limit", steps: 60, keep_going: "start_again" });
    expect(out).toContain("Stopped after 60 steps");
    expect(out).toContain("Start again");
    expect(out).toContain("from the beginning");
    expect(out).not.toContain("Keep going");
  });

  it("says what to do first instead of showing a button that cannot work", () => {
    const budget = html({ reason: "budget_cap", keep_going: null, blocked_by: "budget" });
    expect(budget).toContain("Raise the spending limit first.");
    expect(budget).toContain('href="/budgets"');
    expect(budget).not.toContain("<button");
    const approval = html({ phase: "waiting", reason: "approval", keep_going: null, blocked_by: "approval" });
    expect(approval).toContain("Waiting for your decision.");
    expect(approval).toContain('href="/reviews"');
    const stop = html({ reason: "emergency_stop", keep_going: null, blocked_by: "emergency_stop" });
    expect(stop).toContain("Release the emergency stop first.");
    expect(stop).not.toContain("<a ");
  });

  it("shows no action when done, and the refusal when continuing failed", () => {
    const done = html({ phase: "done", reason: "finished", keep_going: null });
    expect(done).toContain("Done.");
    expect(done).not.toContain("<button");
    expect(html({}, new Error("the company is at its limit"))).toContain("The work could not continue: the company is at its limit");
  });

  it("raises an alarm only for what nobody chose", () => {
    expect(toneOf({ ...LINE, reason: "owner_pause" })).toBe("neutral");
    expect(toneOf({ ...LINE, reason: "step_limit" })).toBe("danger");
  });
});
