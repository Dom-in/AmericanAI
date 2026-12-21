/** Decisions of the Testing page, without React. The filters live in the address: /testing?task=<id>. */
import type { Tone } from "@/components/ui";
import type { TestResult, TestRun, TestRunQuery, TestStatus, TestedCode } from "@/lib/api-test-runs";

export const RESULTS: readonly TestResult[] = ["passed", "failed", "other"];

export interface TestFilters {
  project: string;
  result: TestResult | "";
  task: string;
}

export const NO_TEST_FILTERS: TestFilters = { project: "", result: "", task: "" };

export function filtersFromParams(params: URLSearchParams): TestFilters {
  const result = params.get("result") ?? "";
  return {
    project: params.get("project") ?? "",
    result: (RESULTS as readonly string[]).includes(result) ? (result as TestResult) : "",
    task: params.get("task") ?? "",
  };
}

export function paramsFromFilters(f: TestFilters): URLSearchParams {
  const params = new URLSearchParams();
  if (f.project) params.set("project", f.project);
  if (f.result) params.set("result", f.result);
  if (f.task) params.set("task", f.task);
  return params;
}

export const isFiltered = (f: TestFilters): boolean => paramsFromFilters(f).toString() !== "";

export function testQuery(company: string, f: TestFilters, before: string | null): TestRunQuery {
  return { company, project: f.project || null, result: f.result || null, task: f.task || null, before };
}

/** Only a recorded pass is shown as good. */
export function resultTone(status: TestStatus): Tone {
  switch (status) {
    case "passed":
      return "ok";
    case "failed":
    case "not_started":
      return "danger";
    case "running":
      return "accent";
    case "stopped":
      return "neutral";
    case "no_tests":
    case "unclear":
    case "timed_out":
    case "interrupted":
      return "warn";
  }
}

/** Results that say something about the code, so it matters whether the code changed since. */
export const aboutCode = (run: Pick<TestRun, "status" | "commit">): boolean => run.commit !== null && (run.status === "passed" || run.status === "failed");

/** A pass used as proof whose code changed since: the proof no longer describes the work. */
export const staleProof = (runs: readonly TestRun[], code: ReadonlyMap<string, TestedCode>): boolean => runs.some((r) => r.proof_criterion !== null && code.get(r.id) === "changed");

/** The newest runs, and any older one a person used as proof. */
export const shownForTask = (runs: readonly TestRun[], newest: number): TestRun[] => runs.filter((r, i) => i < newest || r.proof_criterion !== null);

/** Seconds between start and end; `null` while it runs. */
export const secondsOf = (run: Pick<TestRun, "started_at" | "finished_at">): number | null => (run.finished_at ? Math.max(0, (Date.parse(run.finished_at) - Date.parse(run.started_at)) / 1000) : null);

/** Lists of ids the backend accepts in one call. */
export function inChunks<T>(all: readonly T[], size: number): T[][] {
  const out: T[][] = [];
  for (let i = 0; i < all.length; i += size) out.push(all.slice(i, i + size));
  return out;
}
