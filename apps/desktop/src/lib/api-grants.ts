/**
 * Scoped approval grants (aai-security grants/types.rs; src-tauri commands/grants.rs).
 * The backend authorises and audits every change itself. A grant is made from a
 * held call on the Reviews card: the call is approved and run once, then the
 * grant covers exactly that call (aai-app grant_choices.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type ApprovalId, type ApprovalOutcome, type CompanyId, type EmployeeId, type IsoDateTime, type RiskLevel, type RunId, type Uuid } from "./api";

/** `day`: ends 24 hours after it was given, or at once when the computer's clock is set back. */
export type GrantKind = "standing" | "run" | "day";
/** `revoke_reason` of a 24-hour permission that ended because the clock was set back (aai-security timekeeper.rs). */
export const CLOCK_SET_BACK = "the computer's clock was set back";
export type ActionKind = "read" | "write" | "execute" | "network" | "install" | "publish" | "delete" | "spend" | "credentials" | "permissions" | "security_policy" | (string & {});
/** `ArgScope`: serde `tag = "type"`. */
export type ArgScope = { type: "exact" } | { type: "read_pattern"; pattern: unknown };
export interface Grant {
  id: Uuid;
  kind: GrantKind;
  company: CompanyId;
  employee: EmployeeId;
  run: RunId | null;
  tool: string;
  action: ActionKind;
  max_risk: RiskLevel;
  arg_scope: ArgScope;
  arg_fingerprint: string | null;
  working_folder: string;
  summary: string;
  created_by: string;
  created_at: IsoDateTime;
  expires_at: IsoDateTime;
  create_audit_seq: number;
  revoked_at: IsoDateTime | null;
  revoked_by: string | null;
  revoke_reason: string | null;
  use_count: number;
  last_used_at: IsoDateTime | null;
}
/** `HardRefusalView`: an action no grant can allow. */
export interface HardRefusal {
  id: string;
  description: string;
}

/** `GrantProposal`: a suggested standing grant; never applied by itself. */
export interface GrantProposal {
  expires_in_days: number;
  approvals_seen: number;
  explanation: string;
}
/** `GrantOptions`: what the Reviews card may offer for one held call. */
export interface GrantOptions {
  /** Why no grant covered the call, from the gatekeeper. */
  grant_note: string | null;
  action: ActionKind;
  can_allow_for_run: boolean;
  /** Offered under the same rules as "always allow". */
  can_allow_for_day: boolean;
  can_always_allow: boolean;
  /** Why an option is not offered (backend English). */
  not_offered: string | null;
  suggestion: GrantProposal | null;
}
/** `GrantDecision`: the held call was approved and run once; the grant, if it could be made. */
export interface GrantDecision {
  outcome: ApprovalOutcome;
  grant: Grant | null;
  grant_error: string | null;
}

export const grantsApi = {
  options: (approvalId: ApprovalId) => call<GrantOptions>("grant_options", { approvalId }),
  /** Approves and runs the held call once, then allows exactly it again in the same run. */
  allowForRun: (approvalId: ApprovalId, note: string | null) => call<GrantDecision>("grant_allow_for_run", { approvalId, note }),
  /** Approves and runs the held call once, then allows exactly it for 24 hours. */
  allowForDay: (approvalId: ApprovalId, note: string | null) => call<GrantDecision>("grant_allow_for_day", { approvalId, note }),
  /** Approves and runs the held call once, then always allows exactly it (`days`: 30 by default, at most 90). */
  createStanding: (approvalId: ApprovalId, days: number | null, note: string | null) => call<GrantDecision>("grant_create_standing", { approvalId, days, note }),
  list: (companyId: CompanyId, employeeId: EmployeeId | null, includeInactive: boolean) => call<Grant[]>("grants_list", { companyId, employeeId, includeInactive }),
  revoke: (grantId: Uuid, reason: string) => call<Grant>("grant_revoke", { grantId, reason }),
  /** Returns the grants revoked because of it. */
  setForbidStanding: (companyId: CompanyId, forbid: boolean, reason: string) => call<Uuid[]>("grant_set_forbid_standing", { companyId, forbid, reason }),
  hardRefused: () => call<HardRefusal[]>("grants_hard_refused"),
};
