import { describe, expect, it } from "vitest";
import type { TestRun, TestStatus } from "@/lib/api-test-runs";
import { NO_TEST_FILTERS, aboutCode, filtersFromParams, inChunks, isFiltered, paramsFromFilters, resultTone, secondsOf, shownForTask, staleProof, testQuery, type TestFilters } from "./logic";

const run = (part: Partial<TestRun>): TestRun => ({
  id: "r1",
  source: "employee",
  task_id: null,
  task_title: null,
  project_id: null,
  project_name: null,
  repository_id: null,
  repository_name: null,
  employee_id: null,
  employee_name: null,
  agent_run_id: null,
  action_id: null,
  action_name: null,
  command: "npm test",
  subfolder: null,
  status: "passed",
  exit_code: 0,
  counts: null,
  commit: "abc",
  uncommitted: false,
  started_at: "2026-12-20T10:00:00Z",
  finished_at: "2026-12-20T10:01:30Z",
  proof_criterion: null,
  ...part,
});

describe("test run filters", () => {
  it("survive a trip through the address", () => {
    const f: TestFilters = { project: "p1", result: "failed", task: "t1" };
    expect(filtersFromParams(new URLSearchParams(paramsFromFilters(f).toString()))).toEqual(f);
    expect(filtersFromParams(new URLSearchParams("result=great"))).toEqual(NO_TEST_FILTERS);
    expect(isFiltered(NO_TEST_FILTERS)).toBe(false);
    expect(isFiltered(f)).toBe(true);
  });

  it("become a query with null for what is not set", () => {
    expect(testQuery("c1", { ...NO_TEST_FILTERS, task: "t1" }, "r9")).toEqual({ company: "c1", project: null, result: null, task: "t1", before: "r9" });
  });
});

describe("results", () => {
  it("only a pass looks good", () => {
    const all: TestStatus[] = ["running", "passed", "failed", "no_tests", "unclear", "timed_out", "stopped", "not_started", "interrupted"];
    expect(all.filter((s) => resultTone(s) === "ok")).toEqual(["passed"]);
  });

  it("are compared with the code only when they are about known code", () => {
    expect(aboutCode(run({}))).toBe(true);
    expect(aboutCode(run({ commit: null }))).toBe(false);
    expect(aboutCode(run({ status: "unclear" }))).toBe(false);
  });

  it("a proof is out of date when its own code changed", () => {
    const runs = [run({ id: "a" }), run({ id: "b", proof_criterion: 0 })];
    expect(staleProof(runs, new Map([["a", "changed"], ["b", "current"]]))).toBe(false);
    expect(staleProof(runs, new Map([["b", "changed"]]))).toBe(true);
  });

  it("a task shows its newest runs and those used as proof", () => {
    const runs = [run({ id: "a" }), run({ id: "b" }), run({ id: "c", proof_criterion: 1 })];
    expect(shownForTask(runs, 1).map((r) => r.id)).toEqual(["a", "c"]);
  });

  it("take the time between start and end", () => {
    expect(secondsOf(run({}))).toBe(90);
    expect(secondsOf(run({ finished_at: null }))).toBeNull();
  });
});

it("ids are asked for in chunks", () => {
  expect(inChunks([1, 2, 3], 2)).toEqual([[1, 2], [3]]);
  expect(inChunks([], 2)).toEqual([]);
});
