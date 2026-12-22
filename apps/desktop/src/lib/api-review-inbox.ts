/**
 * The review inbox (aai-app review_inbox; src-tauri commands/review_inbox.rs).
 * One ranked list of held tool calls and handed-in work. The rank is computed in
 * Rust from recorded facts (aai-digest review_risk), never by a model.
 * Deciding through the inbox passes the item's fingerprint: if the item changed
 * after it was shown, the decision is refused and the item has to be looked at again.
 * Same mirroring rules as `api.ts`.
 */
import { call, type ApprovalId, type ApprovalOutcome, type ApprovalView, type CompanyId, type CriterionVerdict, type IsoDateTime, type RiskLevel, type RunId, type Task, type TaskId, type TaskView } from "./api";
import type { ChangeKind, FileDiff } from "./api-undo";

export type InboxKind = "tool_approval" | "work_review";
export type SeenState = "unseen" | "seen" | "changed_since_seen";
export type PathKind = "secret" | "ci" | "dependency" | "migration";

/** `RiskFactor` (serde `tag = "factor"`), flattened into `RiskReason` with its points. */
export type RiskReason = { points: number } & (
  | { factor: "risk_class"; level: RiskLevel }
  | { factor: "action_deletes" }
  | { factor: "action_reaches_outside" }
  | { factor: "deletes"; count: number }
  | { factor: "sensitive_paths"; kind: PathKind; paths: string[] }
  | { factor: "files_touched"; count: number }
  | { factor: "lines_changed"; lines: number }
  | { factor: "size_unknown"; files: number }
  | { factor: "checks_failed" }
  | { factor: "no_tests" }
  | { factor: "contradicted_claims"; count: number }
  | { factor: "unconfirmed_calls"; count: number }
  | { factor: "outside_agent"; count: number }
  | { factor: "files_unknown" }
);

export interface RiskRank {
  score: number;
  level: RiskLevel;
  /** Highest points first. */
  reasons: RiskReason[];
}

export interface DiffFile {
  run_id: RunId;
  path: string;
  kind: ChangeKind;
  /** Lines added plus removed; null for binary or oversized files. */
  lines_changed: number | null;
  sensitive: PathKind | null;
  /** The change itself, read with git, for an AI app's files; null: in the run's undo record. */
  diff: FileDiff | null;
}

export interface DiffSummary {
  files: DiffFile[];
  lines_changed: number | null;
  unmeasured_files: number;
  /** An AI app worked and its files could not all be read: there may be more than `files`. */
  files_unknown: boolean;
  /** Files too large to compare by content: a later change that keeps their size and time is not noticed. */
  files_by_size: number;
}

export interface ReportSummary {
  run_id: RunId;
  checks_passed: number;
  checks_failed: number;
  checks_unknown: number;
  tests_recorded: boolean;
  files_recorded: number;
  contradicted_claims: string[];
  unsupported_claims: number;
  unconfirmed_calls: number;
}

export interface InboxItem {
  /** `approval:<id>` or `task:<id>`. */
  key: string;
  kind: InboxKind;
  title: string;
  since: IsoDateTime;
  approval: ApprovalView | null;
  review: TaskView | null;
  diff: DiffSummary;
  report: ReportSummary | null;
  risk: RiskRank;
  fingerprint: string;
  seen: SeenState;
  seen_at: IsoDateTime | null;
  problems: string[];
}

export interface ReviewInbox {
  items: InboxItem[];
  unseen: number;
  changed_since_seen: number;
}

export const reviewInboxApi = {
  list: (companyId: CompanyId | null) => call<ReviewInbox>("review_inbox", { companyId }),
  markSeen: (key: string, fingerprint: string) => call<void>("review_inbox_mark_seen", { key, fingerprint }),
  approve: (id: ApprovalId, fingerprint: string, note: string | null) => call<ApprovalOutcome>("review_inbox_approve", { id, fingerprint, note }),
  complete: (taskId: TaskId, fingerprint: string, verified: CriterionVerdict[]) => call<Task>("review_inbox_complete", { taskId, fingerprint, verified }),
};
