import { useQuery } from "@tanstack/react-query";
import { History } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, Panel } from "@/components/ui";
import type { ContentPart, RunDetail } from "@/lib/api";
import { rewindApi, type ArchivedMessage } from "@/lib/api-rewind";
import { steerApi, type NoteView } from "@/lib/api-steer";
import { formatRelative } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { REWIND_KEY, canRewind, sideEffectLabel, stepNumbers } from "@/lib/rewind";
import { STEER_KEY, canNoteRun, noteStateLabel, noteTone, notesByIndex, notesOutsideTranscript } from "@/lib/steer";
import { prettyArguments } from "@/lib/work";
import { NoteComposer } from "./NoteComposer";
import { RewindDialog } from "./RewindDialog";

/**
 * The run timeline: every message, with "Rewind to here" on each step but the
 * last. Owner notes show as owner messages, delivered or still pending, and
 * a note box sends a new one while the run is going.
 */
export function RunTranscript({ detail }: { detail: RunDetail }) {
  const r = detail.run;
  const [target, setTarget] = useState<number | null>(null);
  const notes = useQuery({ queryKey: [...STEER_KEY, "run", r.id], queryFn: () => steerApi.runNotes(r.id) });
  const byIndex = notesByIndex(notes.data ?? []);
  const waiting = notesOutsideTranscript(notes.data ?? []);
  const working = r.executing || !["completed", "failed"].includes(r.status);
  const steps = stepNumbers(detail.transcript);
  const last = steps.reduce<number>((n, s) => s ?? n, 0);
  const rewindable = canRewind(r) && last > 0;
  const roleLabel = (role: string) => (role === "user" ? t("runs.givenToEmployee") : role === "assistant" ? r.employee_name : t("runs.tool"));

  return (
    <>
      <Panel title={t("runs.transcript")}>
        {detail.transcript.length === 0 ? (
          <p className="muted">{t("runs.noMessages")}</p>
        ) : (
          <ol className="transcript">
            {detail.transcript.map((m, i) => {
              const step = steps[i] ?? null;
              const rewindTo = i === 0 ? 0 : step !== null && step < last ? step : null;
              const note = byIndex.get(i);
              return (
                <li key={i} className={note ? "transcript-owner" : `transcript-${m.role}`}>
                  <div className="transcript-head">
                    <span className="transcript-role">
                      {note ? t("steer.ownerNote") : roleLabel(m.role)}
                      {step !== null && <span className="faint"> · {t("runs.step", { count: step })}</span>}
                      {note && (
                        <>
                          {" "}
                          <Badge tone={noteTone(note)}>{noteStateLabel(note, working)}</Badge>
                        </>
                      )}
                    </span>
                    {rewindable && rewindTo !== null && (
                      <Button size="sm" variant="ghost" icon={History} onClick={() => setTarget(rewindTo)}>
                        {rewindTo === 0 ? t("rewind.rewindStart") : t("rewind.rewindHere")}
                      </Button>
                    )}
                  </div>
                  {note ? (
                    <p className="prose selectable">{note.body}</p>
                  ) : (
                    m.content.map((part, j) => <PartView key={j} part={part} />)
                  )}
                </li>
              );
            })}
            {waiting.map((n) => (
              <PendingNote key={n.id} note={n} working={working} />
            ))}
          </ol>
        )}
        {notes.error && <LoadProblem error={notes.error} title={t("steer.loadFailed")} onRetry={() => void notes.refetch()} />}
        {canNoteRun(r, false) && <NoteComposer runId={r.id} taskId={r.task_id} hint={detail.run.executing ? t("steer.hintWorking") : t("steer.hintIdle")} />}
      </Panel>
      <RewindBranches runId={r.id} />
      {target !== null && <RewindDialog runId={r.id} step={target} onClose={() => setTarget(null)} />}
    </>
  );
}

/** A note the run has not read (yet): shown where it will go, at the end. */
function PendingNote({ note, working }: { note: NoteView; working: boolean }) {
  return (
    <li className="transcript-owner transcript-pending">
      <div className="transcript-head">
        <span className="transcript-role">
          {t("steer.ownerNote")} <span className="faint">· {formatRelative(note.sent_at)}</span> <Badge tone={noteTone(note)}>{noteStateLabel(note, working)}</Badge>
        </span>
      </div>
      <p className="prose selectable">{note.body}</p>
    </li>
  );
}

/** What earlier rewinds cut off: kept, never deleted. */
function RewindBranches({ runId }: { runId: string }) {
  const branches = useQuery({ queryKey: [...REWIND_KEY, "branches", runId], queryFn: () => rewindApi.branches(runId) });
  if (branches.error) return <LoadProblem error={branches.error} title={t("rewind.branchesFailed")} onRetry={() => void branches.refetch()} />;
  if (!branches.data || branches.data.length === 0) return null;
  return (
    <Panel title={t("rewind.branchesTitle")}>
      <ul className="plain-list">
        {[...branches.data].reverse().map((b) => (
          <li key={b.id} className="stack">
            <strong>{t("rewind.branch", { from: b.from_step, to: b.to_step, when: formatRelative(b.at) })}</strong>
            {b.instruction && <p className="muted selectable">{t("rewind.branchInstruction", { text: b.instruction })}</p>}
            {b.not_undone.length > 0 && (
              <p className="row-actions">
                <Badge tone="warn">{plural("rewind.notUndoneCount", b.not_undone.length)}</Badge>
                {b.not_undone.map((x) => (
                  <span key={x.call_id} className="faint">
                    {sideEffectLabel(x.kind)}: <span className="mono">{x.tool}</span>
                  </span>
                ))}
              </p>
            )}
            <details>
              <summary>
                {t("rewind.showBranch")} ({plural("rewind.branchMessages", b.messages.length)})
              </summary>
              <ArchivedMessages messages={b.messages} />
            </details>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

function ArchivedMessages({ messages }: { messages: ArchivedMessage[] }) {
  return (
    <ol className="transcript">
      {messages.map((m) => (
        <li key={m.seq} className={`transcript-${m.message.role}`}>
          {m.message.content.map((part, j) => (
            <PartView key={j} part={part} />
          ))}
        </li>
      ))}
    </ol>
  );
}

export function PartView({ part }: { part: ContentPart }) {
  switch (part.type) {
    case "text":
      return <p className="prose selectable">{part.text}</p>;
    case "tool_call":
      return (
        <div className="transcript-tool">
          <span className="faint">{t("runs.calls")}</span> <span className="mono">{part.name}</span>
          <pre className="code-plain selectable">{prettyArguments(part.arguments)}</pre>
        </div>
      );
    case "tool_result":
      return (
        <div className="transcript-tool">
          <span className={part.is_error ? "tone-danger" : "faint"}>{part.is_error ? t("runs.toolError") : t("runs.toolResult")}</span>
          <pre className="code-plain selectable">{part.content}</pre>
        </div>
      );
    case "image":
      return <p className="muted">{t("runs.image", { type: part.media_type })}</p>;
  }
}
