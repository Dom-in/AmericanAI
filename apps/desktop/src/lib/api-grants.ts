/**
 * Scoped approval grants (aai-security grants/types.rs; src-tauri commands/grants.rs).
 * The backend authorises and audits every change itself. Turning an approval
 * into a grant is not connected yet, so it is not offered here.
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type RiskLevel, type RunId, type Uuid } from "./api";

export type GrantKind = "standing" | "run";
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

export const grantsApi = {
  list: (companyId: CompanyId, employeeId: EmployeeId | null, includeInactive: boolean) => call<Grant[]>("grants_list", { companyId, employeeId, includeInactive }),
  revoke: (grantId: Uuid, reason: string) => call<Grant>("grant_revoke", { grantId, reason }),
  /** Returns the grants revoked because of it. */
  setForbidStanding: (companyId: CompanyId, forbid: boolean, reason: string) => call<Uuid[]>("grant_set_forbid_standing", { companyId, forbid, reason }),
  hardRefused: () => call<HardRefusal[]>("grants_hard_refused"),
};
