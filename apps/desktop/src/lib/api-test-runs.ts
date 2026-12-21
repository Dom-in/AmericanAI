/**
 * Test runs (aai-app test_runs): what employees' test commands and the owner's
 * approved test actions really ended with. Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type ProjectId, type RunId, type TaskId } from "./api";

/**
 * `TestStatus`. `passed` only with exit code 0 of the test tool itself; `unclear` when the command
 * ended without an error but that does not say the tests passed.
 */
export type TestStatus = "running" | "passed" | "failed" | "no_tests" | "unclear" | "timed_out" | "stopped" | "not_started" | "interrupted";

/** `ResultFilter`. */
export type TestResult = "passed" | "failed" | "other";

/** `TestRunQuery`. */
export interface TestRunQuery {
  company: CompanyId;
  project: ProjectId | null;
  task: TaskId | null;
  result: TestResult | null;
  /** `TestRunPage.next` of the page before. */
  before: string | null;
}

/** `TestCounts`: read from the output. */
export interface TestCounts {
  passed: number;
  failed: number;
  skipped: number;
}

/** `TestRunView`. */
export interface TestRun {
  id: string;
  source: "employee" | "action";
  task_id: TaskId | null;
  task_title: string | null;
  project_id: ProjectId | null;
  project_name: string | null;
  repository_id: string | null;
  repository_name: string | null;
  employee_id: EmployeeId | null;
  employee_name: string | null;
  agent_run_id: RunId | null;
  action_id: string | null;
  action_name: string | null;
  command: string;
  subfolder: string | null;
  status: TestStatus;
  exit_code: number | null;
  counts: TestCounts | null;
  commit: string | null;
  uncommitted: boolean;
  started_at: IsoDateTime;
  finished_at: IsoDateTime | null;
  proof_criterion: number | null;
}

/** `TestRunPage`: newest first. */
export interface TestRunPage {
  runs: TestRun[];
  next: string | null;
}

/** `TestRunDetail`. */
export interface TestRunDetail extends TestRun {
  output: string;
  output_cut: boolean;
  error: string | null;
  /** What it can be proof for; empty when it cannot be proof. */
  criteria: string[];
}

/** `TestedCode`: is the code a run tested still what is in its folder? */
export type TestedCode = "current" | "changed" | "folder_gone" | "unknown";

/** `TestRepository`. */
export interface TestRepository {
  id: string;
  name: string;
  project_id: ProjectId | null;
}

export const testRunsApi = {
  list: (query: TestRunQuery) => call<TestRunPage>("test_runs_list", { query }),
  get: (runId: string) => call<TestRunDetail>("test_run_get", { runId }),
  /** At most 100 runs at a time. Reads the files of each work folder. */
  code: (runIds: readonly string[]) => call<{ id: string; code: TestedCode }[]>("test_runs_code", { runIds }),
  repositories: (companyId: CompanyId) => call<TestRepository[]>("test_run_repositories", { companyId }),
  useAsProof: (runId: string, criterion: number) => call<TestRun>("test_run_use_as_proof", { runId, criterion }),
} as const;
