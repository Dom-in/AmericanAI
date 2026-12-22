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
import { Play, Plug } from "lucide-react";
import { Link } from "react-router";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Status } from "@/components/ui";
import { runStatusApi, runStatusKey, type RunStatusLine } from "@/lib/api-run-status";
import { simpleStartApi } from "@/lib/api-simple-start";
import { RefusalStep, StepButton } from "@/components/Refusal";
import { RELEASE_STOP } from "@/lib/refusals";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { AllowFiles } from "../external-agents/AllowFiles";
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
  // Waiting for a model while none is connected at all: connecting one is the only thing that helps.
  const noModel = status.data?.reason === "no_model";
  const models = useQuery({ queryKey: [...queryKeys.models, "simple-start"], queryFn: simpleStartApi.models, enabled: noModel });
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
  return <RunStatusView line={line} noAi={noModel && models.data?.length === 0} busy={keepGoing.isPending} error={error} onKeepGoing={() => keepGoing.mutate(line.run_id)} />;
}

/** No AI is connected: one line that says so and one button to connect one for this employee. */
function NoAiLine({ line }: { line: RunStatusLine }) {
  const t = useT();
  return (
    <div className="run-status">
      <div className="run-status-text">
        <div role="status">
          <Status tone="warn">{t("runStatus.line.no_ai", { name: line.employee_name })}</Status>
        </div>
        <p className="run-status-note">{t("runStatus.hint.no_ai", { name: line.employee_name })}</p>
      </div>
      <div className="run-status-actions">
        <Link to={`/connect-ai/${line.employee_id}`} className="btn btn-primary btn-sm">
          <Plug size={16} aria-hidden />
          <span>{t("runStatus.link.connectAi")}</span>
        </Link>
      </div>
    </div>
  );
}

/** The line itself, from data. Exported for tests. */
export function RunStatusView({ line, noAi = false, busy = false, error = null, onKeepGoing }: { line: RunStatusLine; noAi?: boolean; busy?: boolean; error?: Error | null; onKeepGoing: () => void }) {
  const t = useT();
  if (noAi && line.reason === "no_model") return <NoAiLine line={line} />;
  const link = nextLink(line);
  const stopped = line.blocked_by === "emergency_stop";
  // Allowing it also lets the held work go on: one button, not two.
  const allowFiles = (line.reason === "files_not_allowed" || line.reason === "files_not_allowed_company") && !line.blocked_by;
  const goOn = allowFiles ? null : line.keep_going;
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
      {(link || goOn || allowFiles || stopped || error) && (
        <div className="run-status-actions">
          {stopped ? <StepButton step={RELEASE_STOP} /> : <RefusalStep error={error} />}
          {link && (
            <Link to={link.to} className="btn btn-secondary btn-sm">
              <span>{link.label}</span>
            </Link>
          )}
          {allowFiles && <AllowFiles employeeId={line.employee_id} name={line.employee_name} />}
          {goOn && (
            <Button size="sm" variant="primary" icon={Play} busy={busy} onClick={onKeepGoing}>
              {t(goOn === "continue" ? "runStatus.keepGoing" : "runStatus.startAgain")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
