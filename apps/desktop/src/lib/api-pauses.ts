/**
 * Scoped pauses (aai-org pause/mod.rs, src-tauri commands/pauses.rs). A pause holds
 * new work for one employee, one department (and every department below it) or a
 * whole company; nothing is discarded, and resuming continues where work stopped.
 * Only a signed-in person may pause or resume; the backend refuses anyone else.
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type DepartmentId, type EmployeeId, type IsoDateTime, type TaskId } from "./api";

/** `PauseScope`: serde `tag = "kind", content = "id"`, snake_case. */
export type PauseScope = { kind: "company"; id: CompanyId } | { kind: "department"; id: DepartmentId } | { kind: "employee"; id: EmployeeId };
export type PauseScopeKind = PauseScope["kind"];

/** `ActingHuman`: the verified person and the session they acted in. */
export interface ActingHuman {
  user_id: string;
  session_id: string;
}

/** `PauseRecord`: one pause, active (`resumed_at` null) or resumed. */
export interface PauseRecord {
  id: string;
  company_id: CompanyId;
  scope: PauseScope;
  reason: string;
  paused_by: ActingHuman;
  paused_at: IsoDateTime;
  resumed_by: ActingHuman | null;
  resumed_at: IsoDateTime | null;
  /** Empty unless the person resuming left a note. */
  resume_note: string;
}

/** `PauseReason`: the active pause holding an employee (the broadest when several apply). */
export interface PauseReason {
  pause_id: string;
  scope: PauseScope;
  reason: string;
  since: IsoDateTime;
  by: ActingHuman;
}

/** aai-org `MAX_PAUSE_TEXT`: longest reason or resume note, in characters. */
export const MAX_PAUSE_TEXT = 500;
/** aai-org `MAX_PAUSE_HISTORY`: the backend caps a history request at this many records. */
export const MAX_PAUSE_HISTORY = 500;

/** `HeldWork`: a task whose work was not started because a pause holds its assignee. */
export interface HeldWork {
  task_id: TaskId;
  task_title: string;
  company_id: CompanyId;
  employee_id: EmployeeId;
  /** Backend English: "department paused by the owner: <reason>". */
  reason: string;
  /** The pause check itself failed, so the work was held to be safe. */
  check_failed: boolean;
  since: IsoDateTime;
}

export const pausesApi = {
  /** Work held by a pause right now (left as it was; started again on resume). */
  held: (companyId: CompanyId | null) => call<HeldWork[]>("work_held", { companyId }),
  /** Audited. Refused (`Conflict`) when the scope is already paused; the reason must not be blank. */
  pause: (scope: PauseScope, reason: string) => call<PauseRecord>("org_pause", { scope, reason }),
  /** Audited. Lifts only this scope's pause; a pause on a wider or narrower scope stays. */
  resume: (scope: PauseScope, note: string | null) => call<PauseRecord>("org_resume", { scope, note }),
  activePauses: (companyId: CompanyId) => call<PauseRecord[]>("org_active_pauses", { companyId }),
  /** Every employee of the company held by any active pause, with the pause that holds them. */
  pausedEmployees: (companyId: CompanyId) => call<Record<EmployeeId, PauseReason>>("org_paused_employees", { companyId }),
  /** Newest first; `limit` is capped at `MAX_PAUSE_HISTORY` by the backend. */
  history: (companyId: CompanyId, limit: number) => call<PauseRecord[]>("org_pause_history", { companyId, limit }),
};
