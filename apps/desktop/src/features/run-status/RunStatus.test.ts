/** The closing line for every recorded reason (static markup, no DOM). */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { KEEP_GOING_BLOCKS, RUN_REASONS, runStatusKey, type RunStatusLine } from "@/lib/api-run-status";
import { hasMessage } from "@/lib/i18n";
import { toneOf } from "./logic";
import { RunStatus, RunStatusView } from "./RunStatus";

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
  it("waiting for a model while none is connected: says so plainly, with one button that connects one", () => {
    const line = { reason: "no_model" as const, phase: "waiting" as const, detail: "all options exhausted: mock-fast on x: account disabled" };
    const out = renderToStaticMarkup(createElement(MemoryRouter, null, createElement(RunStatusView, { line: { ...LINE, ...line }, noAi: true, onKeepGoing: () => undefined })));
    expect(out).toContain("Waiting: Ada has no AI yet.");
    expect(out).not.toContain("all options exhausted");
    expect(out).not.toContain("Keep going");
    expect(out.match(/<a |<button/g)).toHaveLength(1);
    expect(out).toContain('href="/connect-ai/emp-1"');
    expect(html(line), "with an AI connected the line is as before").toContain("all options exhausted");
  });

  it("has words for every reason and every block", () => {
    for (const r of RUN_REASONS) expect(hasMessage(`runStatus.line.${r}`), r).toBe(true);
    for (const b of KEEP_GOING_BLOCKS) expect(hasMessage(`runStatus.block.${b}`), b).toBe(true);
  });

  it("sends the owner to the task, where the place to work is chosen", () => {
    for (const reason of ["choose_repository", "download_repository", "repository_closed", "repository_not_trusted", "agent_files", "git_missing"] as const) expect(html({ reason, keep_going: null }), reason).toContain('href="/tasks/task-1"');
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
    const approval = html({ phase: "waiting", reason: "approval", keep_going: null, blocked_by: "approval", approval_id: "a1" });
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

it("sends a question to where it is answered, without talking of an approval", () => {
  const out = html({ phase: "waiting", reason: "approval", blocked_by: "approval", keep_going: null, approval_id: "question:q1" });
  expect(out).toContain("Ada has a question for you");
  expect(out).toContain('href="/questions"');
  expect(out).not.toMatch(/approve|reject|\/reviews/i);
  expect(html({ phase: "waiting", reason: "approval", blocked_by: "approval", keep_going: null, approval_id: "a1" })).toContain('href="/reviews"');
});

it("sends the first start of an AI app to the page that asks about it", () => {
  const out = html({ phase: "waiting", reason: "approval", blocked_by: "approval", keep_going: null, approval_id: null });
  expect(out).toContain('href="/external-agents"');
  expect(out).not.toContain("/reviews");
});

describe("an employee who may not change files", () => {
  const inClient = (line: Partial<RunStatusLine>) => {
    const view = createElement(RunStatusView, { line: { ...LINE, ...line }, onKeepGoing: () => undefined });
    return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, view)));
  };

  it("is allowed with one button, which also lets the work go on", () => {
    const out = inClient({ reason: "files_not_allowed" });
    expect(out).toContain("Allow Ada to change files");
    expect(out.match(/<a |<button/g)).toHaveLength(1);
  });

  it("says when the company's rules change too", () => {
    const out = inClient({ reason: "files_not_allowed_company" });
    expect(out).toContain("other employees who already have this permission");
    expect(out).toContain("Allow Ada to change files");
  });

  it("is told which files were refused, and work without a change is not called done", () => {
    const denied = html({ reason: "changes_denied", detail: "../notes.txt" });
    expect(denied).toContain("../notes.txt");
    expect(denied).toContain("nothing was changed");
    const nothing = html({ phase: "waiting", reason: "nothing_changed", keep_going: null });
    expect(nothing).toContain("changed no files");
    expect(nothing).not.toContain("Done");
  });
});

describe("RunStatus", () => {
  const mounted = (line: Partial<RunStatusLine>, showFinished: boolean) => {
    const client = new QueryClient();
    client.setQueryData(runStatusKey({ runId: "run-1" }), { ...LINE, ...line });
    const node = createElement(RunStatus, { runId: "run-1", showFinished });
    return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, node)));
  };

  it("stays quiet about finished work where the screen says so already, never about the rest", () => {
    const finished = { phase: "done", reason: "finished", keep_going: null } as const;
    expect(mounted(finished, true)).toContain("Done.");
    expect(mounted(finished, false)).toBe("");
    expect(mounted({ phase: "done", reason: "in_review", keep_going: null }, false)).not.toBe("");
    expect(mounted({}, false)).toContain("Keep going");
  });
});
