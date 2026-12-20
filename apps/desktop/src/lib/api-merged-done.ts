/**
 * "Done" waits for the merge (aai-app merged_done; aai-tasks merge_gate.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime, type ProjectId, type TaskId } from "./api";

export type TaskPrState = "open" | "merged" | "closed";

/** `TaskPullRequest`: a pull request that carries a task's work. */
export interface TaskPullRequest {
  trace_id: string;
  /** `owner/name`. */
  repository: string;
  number: number;
  url: string | null;
  state: TaskPrState;
  merged_at: IsoDateTime | null;
  last_checked_at: IsoDateTime | null;
  /** Why the last check failed, if it did. */
  last_error: string | null;
}

/** `TaskMergeStatus`. */
export interface TaskMergeStatus {
  task_id: TaskId;
  /** Whether this task waits for the merge (the project's rule). */
  required: boolean;
  pull_requests: TaskPullRequest[];
  /** Accepted: completes by itself when the pull request is merged. */
  waiting_since: IsoDateTime | null;
  /** Pull requests that keep the task from being done. */
  blocking: number;
}

/** `MergeWaitView`: accepted work that only waits for a merge. */
export interface MergeWait {
  task_id: TaskId;
  title: string;
  company_id: CompanyId;
  since: IsoDateTime;
  pull_requests: TaskPullRequest[];
}

/** `ProjectMergeRule`. */
export interface ProjectMergeRule {
  project_id: ProjectId;
  required: boolean;
}

export const mergedDoneApi = {
  status: (taskId: TaskId) => call<TaskMergeStatus>("task_merge_status", { taskId }),
  /** Asks GitHub now; completes the task if it was accepted and is merged. */
  check: (taskId: TaskId) => call<TaskMergeStatus>("task_merge_check", { taskId }),
  waits: (companyId: CompanyId | null) => call<MergeWait[]>("merge_waits", { companyId }),
  rule: (projectId: ProjectId) => call<ProjectMergeRule>("project_merge_rule", { projectId }),
  setRule: (projectId: ProjectId, required: boolean) => call<ProjectMergeRule>("project_merge_rule_set", { projectId, required }),
} as const;

/** Under the tasks prefix: every task change refreshes them. */
export const mergedDoneKeys = {
  status: (taskId: TaskId) => ["tasks", "merge-status", taskId] as const,
  waits: (companyId: CompanyId | null) => ["tasks", "merge-waits", companyId] as const,
  rule: (projectId: ProjectId) => ["tasks", "merge-rule", projectId] as const,
};
