/**
 * Owner-note presentation: which transcript message is a note, which notes
 * still wait, and their labels. No JSX; unit tested in `steer.test.ts`.
 */
import type { AgentStatus } from "./api";
import type { NoteReach, NoteView } from "./api-steer";
import { t } from "./i18n";
import type { WorkTone as Tone } from "./work";

/** Query-key prefix; under "work" so run events refresh the notes too. */
export const STEER_KEY = ["work", "notes"] as const;

/** Delivered notes by their place in the transcript being shown. */
export function notesByIndex(notes: readonly NoteView[]): Map<number, NoteView> {
  const out = new Map<number, NoteView>();
  for (const n of notes) if (n.state === "delivered" && n.transcript_index !== null) out.set(n.transcript_index, n);
  return out;
}

/** Notes not (or no longer) in the transcript shown: waiting, not delivered, or cut off by a rewind. */
export function notesOutsideTranscript(notes: readonly NoteView[]): NoteView[] {
  return notes.filter((n) => n.state !== "delivered" || n.transcript_index === null);
}

export function noteStateLabel(n: NoteView, runWorking: boolean): string {
  switch (n.state) {
    case "delivered":
      return t("steer.deliveredAt", { step: n.delivered_step ?? 0 });
    case "not_delivered":
      return t("steer.notDelivered");
    case "queued":
      return runWorking ? t("steer.pendingStep") : t("steer.pendingRun");
  }
}

export function noteTone(n: NoteView): Tone {
  return n.state === "delivered" ? "ok" : n.state === "not_delivered" ? "warn" : "accent";
}

export function reachText(reach: NoteReach): string {
  return t(`steer.reach.${reach}`);
}

const ENDED: readonly AgentStatus[] = ["completed", "failed"];

/** A note can go to this run: it is still going, or its task can carry the note to a next run. */
export function canNoteRun(run: { status: AgentStatus; task_id: string | null }, taskOpen: boolean): boolean {
  return !ENDED.includes(run.status) || (run.task_id !== null && taskOpen);
}
