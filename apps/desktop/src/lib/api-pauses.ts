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

/** aai-org `WakeRules`: when an employee starts work by themselves (defaults when never set). */
export interface WakeRules {
  /** Off by default. When on, the employee's oldest assigned task is started every interval. */
  timer_enabled: boolean;
  timer_interval_minutes: number;
  /** Rest after a run ends before a timer wake starts the next. */
  cooldown_seconds: number;
  max_concurrent_runs: number;
}

/** aai-org `QuietThresholds`: minutes without progress before a run shows amber, then red. */
export interface QuietThresholds {
  amber_minutes: number;
  red_minutes: number;
}

export type QuietLevel = "normal" | "amber" | "red";

/** aai-app `QuietRun`: one task being worked on and its last progress. */
export interface QuietRun {
  task_id: TaskId;
  task_title: string;
  employee_id: EmployeeId | null;
  run_id: string | null;
  last_progress: IsoDateTime;
  level: QuietLevel;
}

/** aai-app `QuietRuns`. Display only: nothing stops, retries or reassigns a run because of its level. */
export interface QuietRuns {
  thresholds: QuietThresholds;
  evaluated_at: IsoDateTime;
  runs: QuietRun[];
}

/** aai-org `SettingsChange`: an owner change of wake rules or thresholds (audited). */
export interface SettingsChange<T> {
  before: T;
  after: T;
  by: ActingHuman;
  at: IsoDateTime;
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
  wakeRules: (employeeId: EmployeeId) => call<WakeRules>("employee_wake_rules", { employeeId }),
  /** Audited; only a signed-in person. Refused (`Invalid`) outside the bounds in `lib/wake-quiet.ts`. */
  setWakeRules: (employeeId: EmployeeId, rules: WakeRules) => call<SettingsChange<WakeRules>>("employee_wake_rules_set", { employeeId, rules }),
  quietThresholds: (companyId: CompanyId) => call<QuietThresholds>("company_quiet_thresholds", { companyId }),
  /** Audited; only a signed-in person. Requires `1 <= amber < red <= 1440`. */
  setQuietThresholds: (companyId: CompanyId, thresholds: QuietThresholds) => call<SettingsChange<QuietThresholds>>("company_quiet_thresholds_set", { companyId, thresholds }),
  /** Running work of the company with its quiet level, quietest first. */
  quietRuns: (companyId: CompanyId) => call<QuietRuns>("company_quiet_runs", { companyId }),
};
