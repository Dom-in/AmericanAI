import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import { AgentStatusMark } from "@/components/work";
import { Button } from "@/components/ui";
import { api, type RunDetail } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatInt, formatLatency, formatUsd } from "@/lib/format";
import { t } from "@/lib/i18n";
import { elapsedMs } from "@/lib/run-flow";
import { cliTotals, runTotals, stepTrace } from "@/lib/run-trace";
import { toast } from "@/lib/toast";
import { runFinished } from "@/lib/work";
import "./runs.css";
import { BackendReason } from "@/components/BackendReason";
import { runWaits, taskTitle } from "@/lib/backendText";

/** Now, ticking once a second while `live`. */
function useNow(live: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!live) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [live]);
  return now;
}

/** The run's sticky header: who, what, status, model, time, tokens, cost, Stop. Every figure is recorded or says so. */
export function RunHeader({ detail }: { detail: RunDetail }) {
  const r = detail.run;
  const client = useQueryClient();
  const done = runFinished(r.status);
  const now = useNow(!done);
  const totals = useMemo(() => runTotals(stepTrace(detail).values()), [detail]);
  const stop = useMutation({
    mutationFn: () => api.workStop(r.id),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", t("runs.stopFailed"), e.message),
  });
  const cli = useMemo(() => cliTotals(detail.trace.cli_launches), [detail.trace.cli_launches]);
  const notRecorded = t("runView.notRecorded");
  // A run on an external CLI has no gateway requests: its figures are what the CLI reported.
  const onCli = totals.requests === 0 && detail.trace.cli_launches.length > 0;
  const tin = onCli ? cli.input : totals.input;
  const tout = onCli ? cli.output : totals.output;
  // One side alone may be missing: it says so instead of reading 0.
  const reported = (n: number | null) => (n == null ? t("runTrace.notAvailable") : formatInt(n));
  const tokens = tin == null && tout == null ? notRecorded : t("runView.tokens", { input: reported(tin), output: reported(tout) });
  const cost = onCli
    ? cli.apiListPrice != null
      ? t("runTrace.apiEstimate", { amount: formatUsd(cli.apiListPrice) })
      : cli.ownEstimate != null
        ? t("runTrace.ownEstimateShort", { amount: formatUsd(cli.ownEstimate) })
        : t("runTrace.notAvailable")
    : totals.knownCost == null
      ? notRecorded
      : totals.unpriced > 0
        ? t("runTrace.atLeast", { amount: formatUsd(totals.knownCost) })
        : formatUsd(totals.knownCost);

  return (
    <header className="run-header">
      <div className="run-header-main">
        <AgentStatusMark status={r.status} />
        <div className="run-header-title">
          <Link to={`/employees/${r.employee_id}`} className="strong-link truncate">
            {r.employee_name}
          </Link>
          {r.task_id ? (
            <Link to={`/tasks/${r.task_id}`} className="link-btn truncate">
              {taskTitle(r.task_title) ?? t("runs.task")}
            </Link>
          ) : (
            <span className="muted">{t("runs.none")}</span>
          )}
        </div>
        {r.executing && (
          <Button size="sm" variant="danger-quiet" onClick={() => stop.mutate()} busy={stop.isPending} disabled={r.stop_requested}>
            {r.stop_requested ? t("ui.stopping") : t("app.stop")}
          </Button>
        )}
      </div>
      <dl className="run-header-facts">
        <div>
          <dt>{t("runs.model")}</dt>
          <dd className="mono truncate">{r.current_model ? r.current_model.model_id : <span className="muted">{t("runs.notChosen")}</span>}{r.model_switches > 0 && <span className="faint"> · {t("runs.switched", { count: r.model_switches })}</span>}</dd>
        </div>
        <div>
          <dt>{done ? t("runView.took") : t("runView.elapsed")}</dt>
          <dd className="num">{formatLatency(elapsedMs(r, now))}</dd>
        </div>
        <div>
          <dt>{t("runs.steps")}</dt>
          <dd className="num">{formatInt(r.steps)}</dd>
        </div>
        <div>
          <dt>{t("runs.tokens")}</dt>
          <dd className="num">{tokens}</dd>
        </div>
        <div>
          <dt>{t("runTrace.cost")}</dt>
          <dd className="num">{cost}</dd>
        </div>
      </dl>
      {r.status_reason && <p className="muted selectable run-header-reason"><BackendReason text={r.status_reason} waits={runWaits(r.status)} /></p>}
    </header>
  );
}
