import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge } from "@/components/ui";
import type { RunDetail } from "@/lib/api";
import { steerApi, type NoteView } from "@/lib/api-steer";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { STEER_KEY, canNoteRun, noteStateLabel, noteTone, notesByIndex, notesOutsideTranscript } from "@/lib/steer";
import { NoteComposer } from "./NoteComposer";

export interface RunNotes {
  /** The owner note shown in place of the transcript message at `index`, if that message is one. */
  at: (index: number) => ReactNode;
  /** Notes the run has not read (yet), the load error, and the "Send a note" box: shown after the flow. */
  tail: ReactNode;
}

/**
 * Owner notes for the run view, kept apart from the flow: delivered notes
 * sit where the run read them, the rest wait at the end with the note box.
 */
export function useRunNotes(detail: RunDetail): RunNotes {
  const r = detail.run;
  const notes = useQuery({ queryKey: [...STEER_KEY, "run", r.id], queryFn: () => steerApi.runNotes(r.id) });
  const byIndex = notesByIndex(notes.data ?? []);
  const waiting = notesOutsideTranscript(notes.data ?? []);
  const working = r.executing || !["completed", "failed"].includes(r.status);

  const at = (index: number) => {
    const note = byIndex.get(index);
    return note ? <OwnerNote key={`n${index}`} note={note} working={working} /> : null;
  };
  const tail = (
    <>
      {waiting.length > 0 && (
        <ol className="flow flow-notes">
          {waiting.map((n) => (
            <OwnerNote key={n.id} note={n} working={working} pending />
          ))}
        </ol>
      )}
      {notes.error && <LoadProblem error={notes.error} title={t("steer.loadFailed")} onRetry={() => void notes.refetch()} />}
      {canNoteRun(r, false) && <NoteComposer runId={r.id} taskId={r.task_id} hint={r.executing ? t("steer.hintWorking") : t("steer.hintIdle")} />}
    </>
  );
  return { at, tail };
}

function OwnerNote({ note, working, pending = false }: { note: NoteView; working: boolean; pending?: boolean }) {
  return (
    <li className={pending ? "flow-message flow-owner flow-pending" : "flow-message flow-owner"}>
      <div className="flow-head">
        <span className="flow-role">
          {t("steer.ownerNote")}
          {pending && <span className="faint"> · {formatRelative(note.sent_at)}</span>}
        </span>
        <Badge tone={noteTone(note)}>{noteStateLabel(note, working)}</Badge>
      </div>
      <p className="prose selectable">{note.body}</p>
    </li>
  );
}
