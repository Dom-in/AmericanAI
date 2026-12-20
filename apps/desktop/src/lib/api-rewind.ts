/**
 * Rewind a run to step N (aai-app rewind.rs; src-tauri commands/rewind.rs).
 * Rewinding needs a signed-in person and is audited as `run.rewind` plus one
 * `files.restore` entry per file. Same mirroring rules as `api.ts`.
 */
import { call, type AgentStatus, type ContentPart, type IsoDateTime, type Role, type RunId } from "./api";
import type { FileRecord, RestoreRecord } from "./api-undo";

/** aai-undo `StepState`: serde `tag = "state"`. */
export type StepState = { state: "absent" } | { state: "present"; hash: string } | { state: "unknown"; reason: string };
export type RewindAction = "restore" | "remove" | "keep" | "unknown";
export interface RewindFile {
  file: FileRecord;
  target: StepState;
  action: RewindAction;
  /** The file changed after the run: left alone unless the rewind overwrites. */
  conflict: string | null;
}
export type SideEffectKind = "command" | "network" | "git" | "message" | "other";
export type ExecutionStatus = "started" | "succeeded" | "failed" | "uncertain" | "awaiting_approval" | "cancelled";
/** A cut-off call whose effect outside the workspace a rewind does not take back. */
export interface NotUndone {
  call_id: string;
  tool: string;
  kind: SideEffectKind;
  status: ExecutionStatus;
  started_at: IsoDateTime;
}
export interface RewindPreview {
  run_id: RunId;
  to_step: number;
  from_step: number;
  messages: number;
  files: RewindFile[];
  conflicts: number;
  not_undone: NotUndone[];
  /** Why the run could not continue right after the rewind. */
  continue_blocker: string | null;
}
export interface RewindRequest {
  run_id: RunId;
  to_step: number;
  instruction: string | null;
  force: boolean;
  resume: boolean;
}
export interface RewindOutcome {
  rewind_id: string;
  run_id: RunId;
  to_step: number;
  from_step: number;
  files: RestoreRecord[];
  not_undone: NotUndone[];
  resumed: boolean;
  resume_error: string | null;
}
export interface ArchivedMessage {
  seq: number;
  message: { role: Role; content: ContentPart[] };
  at: IsoDateTime;
}
/** What one rewind cut off, kept as an archived branch. */
export interface RewindBranch {
  id: string;
  to_step: number;
  from_step: number;
  instruction: string | null;
  at: IsoDateTime;
  messages: ArchivedMessage[];
  not_undone: NotUndone[];
}

export const rewindApi = {
  preview: (runId: RunId, toStep: number) => call<RewindPreview>("run_rewind_preview", { runId, toStep }),
  rewind: (request: RewindRequest) => call<RewindOutcome>("run_rewind", { request }),
  branches: (runId: RunId) => call<RewindBranch[]>("run_rewinds", { runId }),
};

/** Statuses in which a run may be rewound: it is still and holds no call for a decision. */
export const REWINDABLE: readonly AgentStatus[] = ["idle", "available", "paused", "blocked", "waiting_for_resources", "waiting_for_agent", "completed", "failed"];
