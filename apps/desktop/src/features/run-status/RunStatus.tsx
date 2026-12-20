/**
 * The last line of a conversation or run: what is true now, why, and "Keep
 * going" where the work can continue.
 *
 * Mount it under the messages or steps, once:
 *
 *   <RunStatus runId={run.id} />              one run (also right for a chat reply with a run id)
 *   <RunStatus employeeId={employee.id} />    an employee's newest run; nothing if they never worked
 *
 * Optional: `showWorking={false}` hides the line while work is going on, for
 * screens that already show it; `showFinished={false}` hides it for work that
 * simply finished, where the messages or the run say so already. It loads and refreshes itself on run and task
 * events, and takes the full width it is given.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { Link } from "react-router";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Status } from "@/components/ui";
import { runStatusApi, runStatusKey, type RunStatusLine } from "@/lib/api-run-status";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { hints, nextLink, sentence, toneOf } from "./logic";
import "./run-status.css";

export type RunStatusProps = ({ runId: string; employeeId?: undefined } | { employeeId: string; runId?: undefined }) & {
  /** Show the line while work is going on. Default true. */
  showWorking?: boolean;
  /** Show the line when the work finished and nothing is left to do. Default true. */
  showFinished?: boolean;
};

export function RunStatus({ runId, employeeId, showWorking = true, showFinished = true }: RunStatusProps) {
  const t = useT();
  const client = useQueryClient();
  const status = useQuery<RunStatusLine | null>({
    queryKey: runId !== undefined ? runStatusKey({ runId }) : runStatusKey({ employeeId }),
    queryFn: () => (runId !== undefined ? runStatusApi.run(runId) : runStatusApi.employee(employeeId)),
    // A raised spending limit is no run event: read again whenever the line comes back on screen.
    staleTime: 0,
  });
  const keepGoing = useMutation({
    mutationFn: (id: string) => runStatusApi.keepGoing(id),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.work });
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
    },
  });
  if (status.error) return <LoadProblem error={status.error} title={t("runStatus.loadFailed")} onRetry={() => void status.refetch()} />;
  const line = status.data;
  if (!line || (line.phase === "working" && !showWorking) || (line.reason === "finished" && !line.keep_going && !showFinished)) return null;
  // A refusal belongs to the run it was about, and ends when that run works again.
  const error = keepGoing.variables === line.run_id && line.phase !== "working" ? keepGoing.error : null;
  return <RunStatusView line={line} busy={keepGoing.isPending} error={error} onKeepGoing={() => keepGoing.mutate(line.run_id)} />;
}

/** The line itself, from data. Exported for tests. */
export function RunStatusView({ line, busy = false, error = null, onKeepGoing }: { line: RunStatusLine; busy?: boolean; error?: Error | null; onKeepGoing: () => void }) {
  const t = useT();
  const link = nextLink(line);
  return (
    <div className="run-status">
      <div className="run-status-text">
        <div role="status">
          <Status tone={toneOf(line)}>{sentence(line)}</Status>
        </div>
        {line.detail && <p className="run-status-note selectable">{line.detail}</p>}
        {hints(line).map((note) => (
          <p key={note} className="run-status-note">
            {note}
          </p>
        ))}
        {error && (
          <p className="run-status-note run-status-error" role="alert">
            {t("runStatus.failed")}: {failText(error)}
          </p>
        )}
      </div>
      {(link || line.keep_going) && (
        <div className="run-status-actions">
          {link && (
            <Link to={link.to} className="btn btn-secondary btn-sm">
              <span>{link.label}</span>
            </Link>
          )}
          {line.keep_going && (
            <Button size="sm" variant="primary" icon={Play} busy={busy} onClick={onKeepGoing}>
              {t(line.keep_going === "continue" ? "runStatus.keepGoing" : "runStatus.startAgain")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
