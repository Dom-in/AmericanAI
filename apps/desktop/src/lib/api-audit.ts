/**
 * The security audit trail (aai-security: audit/mod.rs, audit/query.rs,
 * audit/log.rs, actor.rs; aai-app: audit.rs). Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime, type RiskLevel, type Uuid } from "./api";

export type AuditActorKind = "human" | "employee" | "system" | "device";
export type AuditOutcomeKind = "allowed" | "denied" | "failed";

/** `ActorRef`. */
export interface AuditActor {
  kind: AuditActorKind;
  id: string | null;
  session_id: string | null;
}

/** `aai_security::AuditRecord`. */
export interface AuditEntry {
  seq: number;
  id: Uuid;
  at: IsoDateTime;
  actor: AuditActor;
  action: string;
  resource_kind: string;
  resource_id: string | null;
  outcome: AuditOutcomeKind;
  risk: RiskLevel | null;
  reason: string | null;
  company_id: string | null;
  task_id: string | null;
  run_id: string | null;
  details: unknown;
  prev_hash: string;
  hash: string;
  key_id: string;
  mac: string;
}

/** `AuditQuery` (`deny_unknown_fields`: send only these keys). */
export interface AuditQuery {
  actor_kind?: AuditActorKind | null;
  actor_id?: string | null;
  /** Exact name, or a prefix ending in `.` or `*`. */
  action?: string | null;
  outcome?: AuditOutcomeKind | null;
  min_risk?: RiskLevel | null;
  company_id?: Uuid | null;
  task_id?: Uuid | null;
  run_id?: Uuid | null;
  from?: IsoDateTime | null;
  to?: IsoDateTime | null;
  text?: string | null;
  before_seq?: number | null;
  /** 1 to 500. */
  limit?: number | null;
}

export interface AuditPage {
  entries: AuditEntry[];
  next_before_seq: number | null;
}

/** `AnchorStatus`: a unit variant is a string; `Behind(n)` is `{ behind: n }`. */
export type AnchorStatus = "current" | "missing" | "empty" | { behind: number };

export interface ChainReport {
  ok: boolean;
  entries_checked: number;
  segments_checked: number;
  head_seq: number | null;
  first_break: { seq: number; kind: string; detail: string } | null;
  anchor: AnchorStatus;
  tamper_alerts: number;
  recording_gaps: number;
  lost_entries: number;
}

/** aai-app `AuditIntegrity`. */
export interface AuditIntegrity {
  checked_at: IsoDateTime;
  report: ChainReport | null;
  error: string | null;
  /** Empty when the trail is intact and complete. */
  problems: string[];
  /** Set when a restore at this start explains the finding: when the restored backup was made. Absent from older apps. */
  restored_backup_made_at?: IsoDateTime | null;
}

export const auditApi = {
  auditList: (query: AuditQuery) => call<AuditPage>("audit_list", { query }),
  auditIntegrity: () => call<AuditIntegrity | null>("audit_integrity"),
  auditVerify: () => call<AuditIntegrity>("audit_verify"),
} as const;
