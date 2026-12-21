/**
 * Owner notes: steer a running employee (aai-app steer.rs; src-tauri
 * commands/steer.rs). Sending needs a signed-in person and is audited as
 * `run.note`. A note is guidance only: it never changes grants, budgets or
 * approvals. Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime, type RunId, type TaskId } from "./api";

/** aai-app `NoteState`. */
export type NoteState = "queued" | "delivered" | "not_delivered";
/** aai-app `NoteReach`: when a note will be read, as far as is known on sending. */
export type NoteReach = "next_step" | "next_run" | "cli_next_run";
/** `chat`: a message written in the team chat. */
export type NoteChannel = "desk" | "phone" | "chat";

/** aai-app `NoteView` (aai-runtime `OwnerNote` flattened in). */
export interface NoteView {
  id: string;
  task_id: TaskId | null;
  run_id: RunId | null;
  body: string;
  sent_by: string;
  channel: NoteChannel;
  sent_at: IsoDateTime;
  status: "queued" | "delivered";
  delivered_run_id: RunId | null;
  /** Model turns the run had taken when it read the note. */
  delivered_step: number | null;
  delivered_seq: number | null;
  delivered_at: IsoDateTime | null;
  state: NoteState;
  /** Where the note stands in the transcript of the run being viewed. */
  transcript_index: number | null;
}

export interface NoteRequest {
  run_id: RunId | null;
  task_id: TaskId | null;
  body: string;
}

export interface SentNote {
  note: NoteView;
  reach: NoteReach;
}

/** Longest note the backend takes (aai-runtime `MAX_NOTE_CHARS`). */
export const MAX_NOTE_CHARS = 16_000;

export const steerApi = {
  send: (request: NoteRequest) => call<SentNote>("note_send", { request }),
  runNotes: (runId: RunId) => call<NoteView[]>("run_notes", { runId }),
  taskNotes: (taskId: TaskId) => call<NoteView[]>("task_notes", { taskId }),
};
