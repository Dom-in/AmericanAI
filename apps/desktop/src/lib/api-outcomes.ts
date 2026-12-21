/**
 * "Own this result" jobs (aai-app outcomes/: store.rs, view.rs, mod.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime, type TaskStatus, type Uuid } from "./api";

export type OutcomeStatus = "draft" | "active" | "paused" | "done" | "stopped";
/** `GrantAction` without `read`: what a job can be told to ask about first. */
export type AskFirst = "write" | "delete" | "execute" | "network" | "install" | "publish";
export type CriterionState = "met" | "no_proof" | "failing";

export interface CriterionView {
  text: string;
  state: CriterionState;
  proof: { kind: string; description: string; passed: boolean; reference: string | null }[];
}

/** `OutcomeFigures`: measured, never a percentage. */
export interface OutcomeFigures {
  met: number;
  total: number;
  spent_micros: number;
  /** Answered requests whose price is unknown; they are not in `spent_micros`. */
  unpriced_requests: number;
  open_tasks: number;
  waiting_approvals: number;
}

export interface OutcomeCheckIn extends OutcomeFigures {
  at: IsoDateTime;
  kind: "routine" | "deadline" | "done";
}

export interface OutcomeLimits {
  deadline: IsoDateTime;
  cap_micros: number;
  must_ask: AskFirst[];
  check_in_hours: number | null;
}

/** `OutcomeView`. */
export interface OutcomeView extends OutcomeLimits, OutcomeFigures {
  id: Uuid;
  company_id: CompanyId;
  employee_id: Uuid;
  employee_name: string;
  result: string;
  details: string;
  plan_first: boolean;
  status: OutcomeStatus;
  task_id: Uuid | null;
  task_status: TaskStatus | null;
  next_check_in_at: IsoDateTime | null;
  /** Why the spending limit refused the last step, until the limits change. */
  limit_hit: string | null;
  criteria_state: CriterionView[];
  working: boolean;
  overdue: boolean;
  created_at: IsoDateTime;
  started_at: IsoDateTime | null;
  ended_at: IsoDateTime | null;
  check_ins: OutcomeCheckIn[];
}

export interface NewOutcome {
  company_id: CompanyId;
  employee_id: Uuid;
  result: string;
  details: string;
  criteria: string[];
  plan_first: boolean;
  limits: OutcomeLimits;
}

/** `OutcomeStart`: the job, and why work did not begin when it did not. */
export interface OutcomeStart {
  job: OutcomeView;
  not_started: string | null;
}

export const outcomesApi = {
  list: (companyId: CompanyId) => call<OutcomeView[]>("outcome_jobs", { companyId }),
  create: (job: NewOutcome) => call<OutcomeView>("outcome_job_create", { job }),
  start: (id: Uuid) => call<OutcomeStart>("outcome_job_start", { id }),
  pause: (id: Uuid) => call<OutcomeView>("outcome_job_pause", { id }),
  resume: (id: Uuid) => call<OutcomeStart>("outcome_job_resume", { id }),
  stop: (id: Uuid) => call<OutcomeView>("outcome_job_stop", { id }),
  limits: (id: Uuid, limits: OutcomeLimits) => call<OutcomeStart>("outcome_job_limits", { id, limits }),
} as const;
