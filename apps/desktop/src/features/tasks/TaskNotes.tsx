import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Panel } from "@/components/ui";
import { steerApi } from "@/lib/api-steer";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { STEER_KEY, noteStateLabel, noteTone } from "@/lib/steer";
import { NoteComposer } from "@/features/agents/NoteComposer";

/**
 * Notes to the task's employee: read by a working run at its next step, or
 * by the next run of the task when none is working. Each shows whether, and
 * where, it was read.
 */
export function TaskNotes({ taskId, open, working }: { taskId: string; open: boolean; working: boolean }) {
  const notes = useQuery({ queryKey: [...STEER_KEY, "task", taskId], queryFn: () => steerApi.taskNotes(taskId) });
  const list = notes.data ?? [];
  if (!open && list.length === 0) return null;
  const hint = working ? t("steer.hintWorking") : t("steer.hintIdle");
  return (
    <Panel title={t("steer.title")}>
      {notes.error && <LoadProblem error={notes.error} title={t("steer.loadFailed")} onRetry={() => void notes.refetch()} />}
      {list.length > 0 && (
        <ol className="transcript">
          {[...list].reverse().map((n) => (
            <li key={n.id} className={n.state === "delivered" ? "transcript-owner" : "transcript-owner transcript-pending"}>
              <div className="transcript-head">
                <span className="transcript-role">
                  {t("steer.ownerNote")} <span className="faint">· {formatRelative(n.sent_at)}</span> <Badge tone={noteTone(n)}>{noteStateLabel(n, working)}</Badge>
                </span>
                {n.delivered_run_id && (
                  <Link to={`/agents/${n.delivered_run_id}`} className="btn btn-ghost btn-sm">
                    {t("steer.openRun")}
                  </Link>
                )}
              </div>
              <p className="prose selectable">{n.body}</p>
            </li>
          ))}
        </ol>
      )}
      {open && <NoteComposer runId={null} taskId={taskId} hint={hint} />}
    </Panel>
  );
}
