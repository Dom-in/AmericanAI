/**
 * "Check my setup" (aai-checkup finding.rs; src-tauri commands/checkup.rs).
 * Read-only checks; applying one fix runs the authorised call it names
 * (aai-app checkup.rs) and only ever makes the setup stricter.
 * Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

export type Severity = "info" | "warn" | "high";
export type FindingKind = "problem" | "could_not_check";
export interface Subject {
  kind: string;
  id: string;
  name: string | null;
}
/** `Fix`: a label with its `FixAction` flattened in (serde `tag = "action"`). */
export type Fix = { label: string; action: string } & Record<string, unknown>;
export interface Finding {
  id: string;
  kind: FindingKind;
  severity: Severity;
  title: string;
  explanation: string;
  subject: Subject | null;
  details: string[];
  fix: Fix | null;
}
/** `CheckStatus`: serde `tag = "status"`. */
export type CheckStatus = { status: "ran"; findings: number } | { status: "could_not_check"; reason: string };
export interface CheckSummary {
  group: string;
  area: string;
  status: CheckStatus;
}
export interface CheckupReport {
  generated_at: IsoDateTime;
  findings: Finding[];
  checks: CheckSummary[];
}

/** `FixOutcome` (serde `tag = "result"`): open a screen, or what was changed. */
export type FixOutcome = { result: "navigate"; route: string } | { result: "applied"; summary: string };

export const checkupApi = {
  /** `config: null` uses the backend's defaults. */
  run: () => call<CheckupReport>("checkup_run", { config: null }),
  applyFix: (fix: Fix) => call<FixOutcome>("checkup_apply_fix", { fix }),
};

// ---- Storage health (aai-app storage_health.rs; aai-checkup storage.rs) ----

/** `RetentionKind`: what a retention rule removes, only from finished runs. */
export type RetentionKind = "transcripts" | "run_logs";
export const RETENTION_KINDS: RetentionKind[] = ["transcripts", "run_logs"];
/** Ages a rule may keep (aai-app `RETENTION_CHOICES`); null keeps everything. */
export const RETENTION_CHOICES = [30, 90, 365] as const;

export interface RetentionSettings {
  transcripts_days: number | null;
  run_logs_days: number | null;
}
export interface RetentionCount {
  kind: RetentionKind;
  rows: number;
  runs: number;
}
export interface RetentionPreview {
  kind: RetentionKind;
  keep_days: number | null;
  /** What deleting now would remove; null while everything is kept. */
  would_remove: RetentionCount | null;
}
export interface TableSize {
  table: string;
  bytes: number;
  rows: number;
}
export interface DbReport {
  size: { page_size: number; page_count: number; free_pages: number };
  bytes: number;
  /** Free pages inside the file: what compacting can give back. */
  free_bytes: number;
  largest_tables: TableSize[];
}
export interface FolderSize {
  bytes: number;
  files: number;
  /** The walk stopped early: `bytes` is a lower bound. */
  truncated: boolean;
  unreadable: number;
}
export interface DataFolder {
  path: string;
  total: FolderSize;
  parts: { name: string; size: FolderSize }[];
}
export interface StorageSample {
  at: IsoDateTime;
  db_bytes: number;
  data_bytes: number | null;
}
/** Bytes per day between the oldest and newest measurement of the last 30 days. */
export interface Growth {
  from: IsoDateTime;
  to: IsoDateTime;
  samples: number;
  db_bytes_per_day: number;
  data_bytes_per_day: number | null;
}
/** `CompactBlocker` (serde `tag = "kind"`). */
export type CompactBlocker = { kind: "work"; count: number } | { kind: "chat_replies"; count: number };
export interface StorageReport {
  measured_at: IsoDateTime;
  database: DbReport | null;
  database_error: string | null;
  /** null for an in-memory database. */
  data_folder: DataFolder | null;
  samples: StorageSample[];
  /** null until two measurements exist. */
  growth: Growth | null;
  retention: RetentionSettings;
  retention_previews: RetentionPreview[];
  retention_error: string | null;
  compact_blockers: CompactBlocker[];
}
export interface CompactOutcome {
  bytes_before: number;
  bytes_after: number;
}

export const storageApi = {
  /** Reading the report saves a size measurement (at most one an hour); nothing else changes. */
  report: () => call<StorageReport>("storage_report"),
  setRetention: (settings: RetentionSettings) => call<RetentionSettings>("storage_set_retention", { settings }),
  /** Deletes now, after the owner confirmed. Audited. */
  applyRetention: (kind: RetentionKind) => call<RetentionCount>("storage_apply_retention", { kind }),
  /** VACUUM, after the owner approved. Refused while work runs. Audited. */
  compact: () => call<CompactOutcome>("storage_compact"),
};

/** The setting field for one retention kind. */
export function retentionDays(s: RetentionSettings, kind: RetentionKind): number | null {
  return kind === "transcripts" ? s.transcripts_days : s.run_logs_days;
}

/** `s` with one kind's age changed. */
export function withRetention(s: RetentionSettings, kind: RetentionKind, days: number | null): RetentionSettings {
  return kind === "transcripts" ? { ...s, transcripts_days: days } : { ...s, run_logs_days: days };
}
