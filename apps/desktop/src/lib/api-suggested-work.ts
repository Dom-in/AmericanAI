/**
 * Suggested work (aai-app suggested_work.rs; aai-assistant staff/suggest.rs):
 * after finishing a task, an employee may suggest the next one. Off until the
 * owner switches it on for a company. A suggestion is a staff proposal of type
 * `add_task`, decided with `assistantStaffApi` like every other proposal.
 */
import { call, type CompanyId, type IsoDateTime } from "./api";
import type { StaffAction, StaffProposal } from "./api-assistant-staff";

/** `SuggestionOutcome`. `asking`: asked, and no answer was recorded (yet). */
export type SuggestionOutcome = "asking" | "suggested" | "nothing" | "dropped" | "blocked" | "failed";

/** `SuggestedWork`. */
export interface SuggestedWork {
  company_id: CompanyId;
  enabled: boolean;
  /** Questions allowed in a rolling day, and how many were used. Each is one model call. */
  daily_limit: number;
  used_today: number;
  max_daily_limit: number;
  /** Waiting for the owner, newest first. */
  waiting: StaffProposal[];
  last_check: { employee_name: string | null; outcome: SuggestionOutcome; detail: string | null; at: IsoDateTime } | null;
}

export type TaskSuggestion = StaffProposal & { action: Extract<StaffAction, { type: "add_task" }> };

export function isTaskSuggestion(p: StaffProposal): p is TaskSuggestion {
  return p.action.type === "add_task";
}

export const suggestedWorkApi = {
  get: (companyId: CompanyId) => call<SuggestedWork>("suggested_work", { companyId }),
  set: (companyId: CompanyId, enabled: boolean, dailyLimit: number) => call<SuggestedWork>("suggested_work_set", { companyId, enabled, dailyLimit }),
};
