/**
 * File snapshots and restores (aai-undo types.rs; src-tauri commands/undo.rs).
 * Restoring needs a signed-in person; every restore is audited as `files.restore`.
 * Same mirroring rules as `api.ts`.
 */
import { call, type EmployeeId, type IsoDateTime, type RunId } from "./api";

export interface UndoRunInfo {
  run_id: RunId;
  employee_id: EmployeeId;
  /** Snapshots kept past retention. */
  kept: boolean;
  created_at: IsoDateTime;
  files: number;
}
/** `AfterState`: serde `tag = "state"`. */
export type AfterState = { state: "unrecorded" } | { state: "absent" } | { state: "present"; hash: string };
/** `SeenFile`: a file as the page showed it when the owner decided. */
export interface SeenFile {
  path: string;
  after: AfterState;
}
export interface FileRecord {
  run_id: RunId;
  path: string;
  root: string;
  rel_path: string;
  /** null: the file did not exist before the run. */
  before_hash: string | null;
  after: AfterState;
  captured_at: IsoDateTime;
  restored_at: IsoDateTime | null;
}
export type ChangeKind = "created" | "modified" | "deleted" | "unchanged";
export type AfterSource = "recorded" | "disk";
/** `Diff`: serde `tag = "kind"`. */
export type FileDiff =
  | { kind: "text"; unified: string }
  | { kind: "summary"; reason: string; before_size: number | null; before_hash: string | null; after_size: number | null; after_hash: string | null };
export interface FileChange {
  file: FileRecord;
  kind: ChangeKind;
  after_source: AfterSource;
  diff: FileDiff;
}
export interface RunChanges {
  run: UndoRunInfo;
  files: FileChange[];
}
export type RestoreOutcome = "restored" | "removed" | "already_restored" | "conflict" | "failed";
/** `ActorRef` (aai-security): who did it. */
export type ActorRef = Record<string, unknown>;
export interface RestoreRecord {
  id: string;
  run_id: RunId;
  employee_id: EmployeeId;
  path: string;
  rel_path: string;
  outcome: RestoreOutcome;
  detail: string;
  forced: boolean;
  replaced_hash: string | null;
  actor: ActorRef;
  at: IsoDateTime;
}

export const undoApi = {
  /** `limit` is clamped to 1..=500 by the backend. */
  recentRuns: (limit: number) => call<UndoRunInfo[]>("undo_recent_runs", { limit }),
  changes: (runId: RunId) => call<RunChanges>("undo_changes", { runId }),
  /**
   * `seen`: every file of the run as shown; the backend refuses with `undo.files_changed` when the
   * run has changed them since. `force` overwrites files changed after the run.
   */
  restoreRun: (runId: RunId, seen: SeenFile[], force: boolean) => call<RestoreRecord[]>("undo_restore_run", { runId, seen, force }),
  restoreFile: (runId: RunId, path: string, force: boolean) => call<RestoreRecord>("undo_restore_file", { runId, path, force }),
  setKept: (runId: RunId, kept: boolean) => call<null>("undo_set_kept", { runId, kept }),
};
