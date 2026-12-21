import { describe, expect, it } from "vitest";
import type { Briefing, UsageSummary } from "./api";
import type { QuestionView } from "./api-questions";
import { AWAY_MIN_MS, awayRecap, nextRecapSince, type RecapInput } from "./awayRecap";

const SINCE = "2026-12-21T01:00:00.000Z";
const BEFORE = "2026-12-21T00:30:00.000Z";
const AFTER = "2026-12-21T03:00:00.000Z";

const task = (id: string, updated_at: string) => ({ id, title: `task ${id}`, status: "done", priority: "normal", status_reason: null, company_id: "c", company_name: "C", assignee_id: null, assignee_name: "Ann", updated_at, criteria: 0, executing: false });
const approval = (id: string, created_at: string) => ({ request: { id, tool: "fs.write", summary: "write", created_at }, employee_name: "Bo" });
const question = (id: string, asked_at: string, status = "open") => ({ id, asked_at, status, employee_name: "Cy" }) as unknown as QuestionView;
const usage = (known: number, unknown: number): UsageSummary => ({ requests: 5, failures: 0, input_tokens: 1, output_tokens: 1, known_cost_usd: known, requests_with_unknown_cost: unknown });
const empty: Briefing = { companies: [], pending_approvals: [], reviewing_tasks: [], blocked_tasks: [], failed_tasks: [], waiting_runs: [], working: [], work_errors: [], recovery: null };
const input = (over: Partial<RecapInput> = {}): RecapInput => ({ since: SINCE, briefing: empty, finished: [], questions: [], usage: usage(0, 0), ...over });

describe("while you were away", () => {
  it("shows nothing when nothing happened", () => {
    expect(awayRecap(input())).toEqual([]);
  });

  it("counts only what arrived since the last look, each linked to where to act", () => {
    const briefing = {
      ...empty,
      pending_approvals: [approval("a1", AFTER), approval("a0", BEFORE)],
      reviewing_tasks: [task("r1", AFTER), task("r0", BEFORE)],
      failed_tasks: [task("f1", AFTER), task("f0", BEFORE)],
      work_errors: [{ task_id: "f1", at: AFTER, code: "x", message: "m" }, { task_id: "e2", at: AFTER, code: "x", message: "m" }],
    } as unknown as Briefing;
    const lines = awayRecap(input({ briefing, finished: [task("d1", AFTER), task("d2", AFTER)] as never, questions: [question("q1", AFTER), question("q0", BEFORE), question("q2", AFTER, "answered")] }));
    expect(lines.map((l) => [l.kind, l.text, l.to])).toEqual([
      ["waiting", "2 new things wait for you", "/reviews"],
      ["questions", "1 new question for you", "/questions"],
      ["errors", "2 tasks stopped with a problem", "/tasks"],
      ["finished", "2 tasks finished", "/tasks"],
    ]);
    expect(lines[1]!.detail).toBe("Cy");
  });

  it("links a single item straight to it", () => {
    const briefing = { ...empty, failed_tasks: [task("f1", AFTER)] } as unknown as Briefing;
    const lines = awayRecap(input({ briefing, finished: [task("d1", AFTER)] as never }));
    expect(lines.map((l) => [l.to, l.detail])).toEqual([
      ["/tasks/f1", "task f1"],
      ["/tasks/d1", "task d1"],
    ]);
  });

  it("sums only known costs and counts unknown ones, never estimating", () => {
    expect(awayRecap(input({ usage: usage(1.5, 0) })).map((l) => l.text)).toEqual(["$1.50 spent on AI"]);
    expect(awayRecap(input({ usage: usage(1.5, 3) })).map((l) => l.text)).toEqual(["$1.50 spent on AI, plus 3 uses with unknown cost"]);
    expect(awayRecap(input({ usage: usage(0, 1) })).map((l) => l.text)).toEqual(["1 AI use with unknown cost"]);
    expect(awayRecap(input({ usage: usage(0, 0) }))).toEqual([]);
    expect(awayRecap(input({ usage: usage(2, 0) }))[0]!.to).toBe("/analytics");
  });

  it("leaves spending out for a person who may not read it, and says when it failed", () => {
    const finished = [task("d1", AFTER)] as never;
    expect(awayRecap(input({ finished, usage: "hidden" })).map((l) => l.kind)).toEqual(["finished"]);
    expect(awayRecap(input({ finished, usage: "failed" })).map((l) => l.text)).toEqual(["1 task finished", "Spending could not be loaded"]);
    expect(awayRecap(input({ usage: "failed" })), "a failure alone is not news").toEqual([]);
  });
});

describe("when the recap starts", () => {
  const now = new Date("2026-12-21T05:00:00.000Z");
  const longAgo = new Date(now.getTime() - AWAY_MIN_MS - 1000).toISOString();
  const moments = new Date(now.getTime() - 60_000).toISOString();

  it("needs a first look and a long enough absence", () => {
    expect(nextRecapSince(null, null, now)).toBeNull();
    expect(nextRecapSince(null, moments, now)).toBeNull();
    expect(nextRecapSince(null, longAgo, now)).toBe(longAgo);
  });

  it("keeps a recap still on screen across a quick return, and the earlier start across a new absence", () => {
    expect(nextRecapSince(SINCE, moments, now)).toBe(SINCE);
    expect(nextRecapSince(SINCE, longAgo, now)).toBe(SINCE);
    expect(nextRecapSince(longAgo, SINCE, now)).toBe(SINCE);
  });
});
