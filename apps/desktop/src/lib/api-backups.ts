/**
 * Backups and restore (aai-backup: backup.rs, catalog.rs, history.rs,
 * planner.rs, restore.rs, apply.rs, schema.rs, secrets.rs; aai-app:
 * backups/mod.rs, backups/startup.rs, backups/export.rs). Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

/** `BackupKind`. */
export const BACKUP_KINDS = ["manual", "scheduled", "safety", "pre_migration"] as const;
export type BackupKind = (typeof BACKUP_KINDS)[number];

/** aai-app `BackupFolder`. */
export type BackupFolder = "backups" | "safety";

/** aai-app `BackupEntry`. */
export interface BackupEntry {
  path: string;
  file_name: string;
  folder: BackupFolder;
  backup_id: string;
  kind: BackupKind;
  size_bytes: number;
  content_bytes: number;
  encrypted: boolean;
  created_at: IsoDateTime;
  verified_at: IsoDateTime | null;
  app_version: string;
  schema_version: number | null;
}

/** `SecretReference`. */
export interface SecretReference {
  reference: string;
  source: string;
  owner_id?: string;
  label?: string;
  provider?: string;
}

export interface SecretFinding {
  table: string;
  column: string;
  detector: string;
  rows: number;
}

export interface RootManifest {
  name: string;
  present: boolean;
  exclude: string[];
  file_count: number;
  total_bytes: number;
}

export interface SkippedEntry {
  path: string;
  reason: string;
}

/** `BackupReport`. */
export interface BackupReport {
  backup_id: string;
  kind: BackupKind;
  path: string;
  descriptor_path: string;
  size_bytes: number;
  archive_sha256: string;
  encrypted: boolean;
  created_at: IsoDateTime;
  finished_at: IsoDateTime;
  verified: boolean;
  app_version: string;
  schema_version: number | null;
  database_bytes: number;
  file_count: number;
  content_bytes: number;
  roots: RootManifest[];
  excluded_count: number;
  skipped: SkippedEntry[];
  secret_refs: SecretReference[];
  secret_findings: SecretFinding[];
  warnings: string[];
}

/** `BackupRecord`: one finished attempt. */
export interface BackupRecord {
  id: string;
  kind: BackupKind;
  status: "completed" | "failed" | "cancelled";
  path: string | null;
  size_bytes: number | null;
  archive_sha256: string | null;
  encrypted: boolean;
  verified_at: IsoDateTime | null;
  started_at: IsoDateTime;
  finished_at: IsoDateTime;
  error: string | null;
  summary: unknown;
  pruned_at: IsoDateTime | null;
}

/** `SchemaCompatibility` (internally tagged by `status`). */
export type SchemaCompatibility =
  | { status: "same" }
  | { status: "older_migratable"; pending: number[] }
  | { status: "newer_than_app"; unknown: number[] }
  | { status: "incompatible"; reason: string };

export interface DatabaseReplacement {
  target: string;
  exists: boolean;
  current_bytes: number;
  incoming_bytes: number;
}

export interface RootReplacement {
  name: string;
  target: string;
  exists: boolean;
  current_files: number;
  current_bytes: number;
  incoming_files: number;
  incoming_bytes: number;
  excluded_patterns: string[];
}

/** `RestorePlan`: the token plus the flattened `RestoreDescription`. */
export interface RestorePlan {
  confirmation_token: string;
  expires_at: IsoDateTime;
  archive_path: string;
  archive_size: number;
  archive_sha256: string;
  encrypted: boolean;
  backup_id: string;
  backup_kind: BackupKind;
  backup_created_at: IsoDateTime;
  backup_app_version: string;
  compatibility: SchemaCompatibility;
  database: DatabaseReplacement;
  roots: RootReplacement[];
  roots_left_untouched: string[];
  archive_roots_not_restored: string[];
  incoming_row_counts: Record<string, number>;
  secret_refs: SecretReference[];
  warnings: string[];
}

/** `StagedRestore`. */
export interface StagedRestore {
  restore_id: string;
  marker_path: string;
  safety_backup: string | null;
  will_replace: string[];
  migrated: number[];
  secret_refs: SecretReference[];
  warnings: string[];
}

/** `PendingRestore` (the fields the screen uses). */
export interface PendingRestore {
  restore_id: string;
  state: "staged" | "swapping";
  staged_at: IsoDateTime;
  archive_path: string;
  backup_id: string;
  backup_created_at: IsoDateTime;
  safety_backup: string | null;
  items: { label: string; target: string }[];
}

/** `AppliedRestore`. */
export interface AppliedRestore {
  restore_id: string;
  applied_at: IsoDateTime;
  archive_path: string;
  archive_sha256: string;
  backup_id: string;
  backup_created_at: IsoDateTime;
  safety_backup: string | null;
  replaced: string[];
  previous_state_dirs: string[];
  migrated: number[];
  secret_refs: SecretReference[];
}

/** aai-app `StartupReport`. */
export interface StartupReport {
  restore_applied: boolean;
  pre_migration_backup: BackupReport | null;
  notices: string[];
}

/** aai-app `BackupStatus`. */
export interface BackupStatus {
  data_dir: string;
  backups_dir: string;
  safety_dir: string;
  running: "create" | "plan_restore" | "stage_restore" | null;
  pending_restore: PendingRestore | null;
  applied_restore: AppliedRestore | null;
  startup: StartupReport;
  min_passphrase_chars: number;
}

/** aai-app `ExportedBackup`. */
export interface ExportedBackup {
  path: string;
  descriptor_path: string;
  size_bytes: number;
}

export const backupsApi = {
  status: () => call<BackupStatus>("backup_status"),
  list: () => call<BackupEntry[]>("backups_list"),
  history: (limit: number) => call<BackupRecord[]>("backup_history", { limit }),
  create: (passphrase: string | null) => call<BackupReport>("backup_create", { passphrase }),
  cancel: () => call<boolean>("backup_cancel"),
  exportTo: (path: string, destination: string) => call<ExportedBackup>("backup_export", { path, destination }),
  plan: (path: string, passphrase: string | null) => call<RestorePlan>("restore_plan", { path, passphrase }),
  stage: (confirmationToken: string, passphrase: string | null, allowWithoutSafetyBackup: boolean) =>
    call<StagedRestore>("restore_stage", { confirmationToken, passphrase, allowWithoutSafetyBackup }),
  cancelStaged: () => call<void>("restore_cancel_staged"),
  discardPrevious: () => call<void>("restore_discard_previous"),
  restart: () => call<void>("restore_restart"),
} as const;
