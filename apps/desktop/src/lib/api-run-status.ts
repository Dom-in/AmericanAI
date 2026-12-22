/**
 * What is true about a run now, and "Keep going" (aai-app run_status.rs;
 * src-tauri commands/run_status.rs). Built from recorded state, never from an
 * employee's words. Same mirroring rules as `api.ts`.
 */
import { call, type ActiveWork, type EmployeeId, type IsoDateTime, type RunId, type TaskId } from "./api";
import type { BackendRefusal } from "./refusals";

/** aai-app `RunPhase`. */
export type RunPhase = "working" | "done" | "waiting" | "stopped";

/** aai-app `RunReason`. */
export const RUN_REASONS = [
  "working",
  "stopping",
  "finished",
  "in_review",
  "approval",
  "decided",
  "ask_again",
  "model_limit",
  "no_model",
  "model_sign_in",
  "model_error",
  "budget_cap",
  "budget_unchecked",
  "owner_pause",
  "emergency_stop",
  "stopped_by_owner",
  "interrupted",
  "step_limit",
  "loop_breaker",
  "blocker",
  "launch_refused",
  "no_run_limit",
  "repository_company",
  "choose_repository",
  "download_repository",
  "repository_closed",
  "repository_not_trusted",
  "agent_files",
  "files_not_allowed",
  "files_not_allowed_company",
  "agent_too_old",
  "changes_denied",
  "some_changes_denied",
  "nothing_changed",
  "git_missing",
  "no_token_limit_sent",
  "rewound",
  "work_error",
  "task_closed",
  "paused",
  "failed",
] as const;
export type RunReason = (typeof RUN_REASONS)[number];

/** aai-app `KeepGoingBlock`: what the owner must do first. */
export const KEEP_GOING_BLOCKS = [
  "no_task",
  "task_closed",
  "newer_run",
  "task_paused",
  "task_moved",
  "no_assignee",
  "reassigned",
  "emergency_stop",
  "company_stopped",
  "owner_pause",
  "approval",
  "budget",
  "busy",
] as const;
export type KeepGoingBlock = (typeof KEEP_GOING_BLOCKS)[number];

/** aai-app `RunStatusLine`. */
export interface RunStatusLine {
  run_id: RunId;
  task_id: TaskId | null;
  employee_id: EmployeeId;
  employee_name: string;
  phase: RunPhase;
  reason: RunReason;
  since: IsoDateTime;
  steps: number;
  /** The held call, or `question:<id>` when an employee waits for the owner's answer. */
  approval_id: string | null;
  tool: string | null;
  /** When work may be possible again; never a promise that it starts by itself. */
  retry_at: IsoDateTime | null;
  /** The application's or a provider's recorded text, never an employee's. */
  detail: string | null;
  /** `continue`: the same run goes on. `start_again`: the task gets a new run. */
  keep_going: "continue" | "start_again" | null;
  blocked_by: KeepGoingBlock | null;
}

/** Under "work": every run event refreshes it, so it never polls. */
export const runStatusKey = (of: { runId: RunId } | { employeeId: EmployeeId }) => ["work", "status", "runId" in of ? of.runId : `employee:${of.employeeId}`] as const;

export const runStatusApi = {
  run: (runId: RunId) => call<RunStatusLine>("run_status", { runId }),
  employee: (employeeId: EmployeeId) => call<RunStatusLine | null>("employee_run_status", { employeeId }),
  /** The first thing that still keeps a task from being worked on; null when nothing does. */
  taskHold: (taskId: TaskId) => call<BackendRefusal | null>("task_hold", { taskId }),
  keepGoing: (runId: RunId) => call<ActiveWork>("run_keep_going", { runId }),
};
