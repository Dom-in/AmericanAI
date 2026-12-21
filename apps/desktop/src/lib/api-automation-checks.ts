/**
 * What an automation looks at before it works, and its own AI model
 * (aai-app automations/checks/, automations/model.rs). Same mirroring rules as `api.ts`.
 */
import { call, type AccountId, type CompanyId, type IsoDateTime, type Uuid } from "./api";
import type { Workflow, WorkflowId } from "./api-automations";

/** `CheckSource`: serde `tag = "type"`. A web address may be a page or a feed, a path a file or a folder. */
export type CheckSource = { type: "web"; url: string } | { type: "path"; path: string } | { type: "repository"; repository_id: Uuid };

/** `CheckProblem`: each has its own sentence, `backend.autoCheck.<problem>`. */
export const CHECK_PROBLEMS = ["no_employee", "not_allowed", "ask_first", "refused", "unreachable", "missing", "too_large", "repository_gone", "repository_failed", "stopped", "timed_out", "other"] as const;
export type CheckProblem = (typeof CHECK_PROBLEMS)[number];

/** `CheckRunView`: how one check went. */
export interface CheckRunView {
  result: "first_look" | "nothing_new" | "changed" | "failed";
  checked_at: IsoDateTime | null;
  problem: CheckProblem | null;
  /** What exactly went wrong, in English. */
  detail: string | null;
}

export interface CheckView {
  source: CheckSource;
  /** `owner/name`; null when it is not a repository or no longer connected. */
  repository: string | null;
  /** Null: not checked yet since it was saved. */
  last: CheckRunView | null;
  /** After a failed check: not tried again before this time. */
  not_before: IsoDateTime | null;
}

export interface CheckChoices {
  repositories: { id: Uuid; name: string }[];
  /** In the company's work folder; only the first ones when there are many. */
  files: { path: string; folder: boolean }[];
  more_files: boolean;
}

export interface ModelPick {
  account_id: AccountId;
  model_id: string;
}

/** `ModelState`: whether the chosen model can do the work now. */
export type ModelState = "ready" | "account_gone" | "signed_out" | "account_off" | "model_gone" | "model_off" | "unfit" | "resting" | "other_app";

export interface ModelView extends ModelPick {
  account_name: string;
  model_name: string;
  state: ModelState;
  /** Since when its work has not used this model. */
  away_since: IsoDateTime | null;
  /** The model used instead; without one its work waits. */
  away_model: string | null;
}

export const automationChecksApi = {
  choices: (companyId: CompanyId) => call<CheckChoices>("automation_check_choices", { companyId }),
  /** Looks once before saving; an error changes nothing. `null`: work every time. */
  setCheck: (id: WorkflowId, source: CheckSource | null) => call<Workflow>("automation_check_set", { id, source }),
  /** `null`: the employee's usual model. */
  setModel: (id: WorkflowId, model: ModelPick | null) => call<null>("automation_model_set", { id, model }),
} as const;
