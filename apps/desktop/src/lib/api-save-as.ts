/**
 * "Save as…" (aai-app save_as; src-tauri commands/save_as.rs). The backend builds the file from what
 * the signed-in person may read, then opens the system save dialog itself: no path is ever passed
 * from here. `null` means the person cancelled the dialog.
 */
import { call, type EmployeeId, type TaskId } from "./api";

export type SaveFormat = "markdown" | "html";

/** The words of the saved file, in the app's language (`SaveLabels`). */
export interface SaveLabels {
  language: string;
  conversation: string;
  task: string;
  saved: string;
  company: string;
  participants: string;
  messages: string;
  steps: string;
  result: string;
  no_result: string;
  files: string;
  no_files: string;
  files_incomplete: string;
  cost: string;
  unknown: string;
  at_least: string;
  owner: string;
  system: string;
  older_left_out: string;
  redacted_note: string;
}

/** What was written: the file name only. */
export interface SavedFile {
  name: string;
}

export type SaveTarget = { kind: "conversation"; employeeId: EmployeeId } | { kind: "task"; taskId: TaskId };

/** Minutes east of UTC on this computer now, for the times in the file. */
export function utcOffsetMinutes(at: Date = new Date()): number {
  return -at.getTimezoneOffset();
}

export const saveAsApi = {
  save: (target: SaveTarget, format: SaveFormat, labels: SaveLabels, offsetMinutes: number) =>
    target.kind === "conversation"
      ? call<SavedFile | null>("save_as_conversation", { employeeId: target.employeeId, format, labels, offsetMinutes })
      : call<SavedFile | null>("save_as_task", { taskId: target.taskId, format, labels, offsetMinutes }),
};
