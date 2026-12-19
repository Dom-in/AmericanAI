/**
 * A company's work as a whole (aai-app team.rs) and the tasks finished today
 * (aai-app views.rs `tasks_completed_since`). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime, type TaskBrief, type TaskId } from "./api";

/** `CompanyWorkState`. */
export interface CompanyWorkState {
  company_id: CompanyId;
  /** Stopped from the team map: no new work starts until Start. */
  paused: boolean;
  /** Tasks of the company being worked on right now. */
  running: number;
}

/** `NotStarted`: a task Start left alone, in words. */
export interface NotStarted {
  task_id: TaskId;
  title: string;
  reason: string;
}

/** `CompanyStartReport`. */
export interface CompanyStartReport {
  started: TaskId[];
  not_started: NotStarted[];
}

export const teamApi = {
  companyWorkState: (companyId: CompanyId) => call<CompanyWorkState>("company_work_state", { companyId }),
  /** Audited; refused while the emergency stop is engaged. */
  companyWorkStart: (companyId: CompanyId) => call<CompanyStartReport>("company_work_start", { companyId }),
  /** Audited; work in flight pauses after its current step. */
  companyWorkStop: (companyId: CompanyId) => call<CompanyWorkState>("company_work_stop", { companyId }),
  tasksCompletedSince: (since: IsoDateTime) => call<TaskBrief[]>("tasks_completed_since", { since }),
};
