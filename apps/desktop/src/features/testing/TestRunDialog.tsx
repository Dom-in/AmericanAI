/** One test run: how it ended, what it printed, and using it as proof. */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Play, Square } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Badge, Button, Skeleton, Status } from "@/components/ui";
import { repoActionsApi } from "@/lib/api-repo-actions";
import { testRunsApi, type TestRunDetail } from "@/lib/api-test-runs";
import { queryKeys } from "@/lib/events";
import { formatDateTime } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { formatDuration } from "@/lib/work";
import { useTestedCode } from "./TestRunRow";
import { resultTone, secondsOf } from "./logic";

export function TestRunDialog({ runId, onClose, onRunAgain }: { runId: string; onClose: () => void; onRunAgain: (run: TestRunDetail) => void }) {
  const t = useT();
  const client = useQueryClient();
  const [stopping, setStopping] = useState(false);
  const read = useQuery({
    queryKey: [...queryKeys.tasks, "test-run", runId],
    queryFn: () => testRunsApi.get(runId),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 1000 : false),
    gcTime: 0,
  });
  const run = read.data;
  const refresh = () => client.invalidateQueries({ queryKey: queryKeys.tasks });
  const stop = async () => {
    setStopping(true);
    try {
      await repoActionsApi.stop(runId);
    } catch (e) {
      toast("error", t("testRuns.notStopped"), failText(e));
    } finally {
      setStopping(false);
      void refresh();
    }
  };
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={run?.command ?? t("testRuns.oneTitle")}
      description={run && t(run.source === "action" ? "testRuns.ranByYou" : "testRuns.ranBy", { name: run.employee_name ?? t("testRuns.formerEmployee"), when: formatDateTime(run.started_at) })}
      footer={
        run && (
          <>
            {run.task_id && run.task_title && (
              <Link to={`/tasks/${run.task_id}`} className="btn btn-ghost">
                <span>{t("testRuns.openTask")}</span>
              </Link>
            )}
            {/* An employee's command is stopped with their work, on the task. */}
            {run.status === "running" && run.source === "action" && (
              <Button variant="danger" icon={Square} busy={stopping} onClick={() => void stop()}>
                {t("repoActions.stop")}
              </Button>
            )}
            {run.status !== "running" && run.repository_id && (
              <Button variant="primary" icon={Play} onClick={() => onRunAgain(run)}>
                {t("testRuns.runAgain")}
              </Button>
            )}
          </>
        )
      }
    >
      {read.error ? (
        <LoadProblem compact error={read.error} title={t("testRuns.oneLoadFailed")} onRetry={() => void read.refetch()} />
      ) : !run ? (
        <Skeleton lines={6} />
      ) : (
        <RunBody run={run} onProven={refresh} />
      )}
    </Dialog>
  );
}

function RunBody({ run, onProven }: { run: TestRunDetail; onProven: () => Promise<void> }) {
  const t = useT();
  const code = useTestedCode([run]).get(run.id);
  const took = secondsOf(run);
  const why = run.status === "unclear" || run.status === "no_tests" ? t(`testRuns.why.${run.status}`) : null;
  const nothing = run.status !== "running" ? "repoActions.noOutput" : run.source === "action" ? "repoActions.noOutputYet" : "testRuns.outputLater";
  return (
    <div className="test-run-body">
      <p className="test-run-facts">
        <Status tone={code === "changed" ? "neutral" : resultTone(run.status)}>{t(`testRuns.status.${run.status}`)}</Status>
        {code === "changed" && <Badge tone="warn">{t("testRuns.outOfDate")}</Badge>}
        {run.counts && <span>{t("testRuns.countsAll", { ...run.counts })}</span>}
        {took !== null && <span className="muted">{formatDuration(took)}</span>}
        {run.exit_code !== null && <span className="muted">{t("repoActions.exitCode", { code: run.exit_code })}</span>}
        {run.commit && <span className="muted">{t(run.uncommitted ? "repoActions.commitPlus" : "repoActions.commit", { commit: run.commit.slice(0, 10) })}</span>}
        {run.subfolder && <span className="muted">{t("testRuns.inFolder", { folder: run.subfolder })}</span>}
      </p>
      {why && <p className="muted">{why}</p>}
      {code === "changed" && <p className="muted">{t("testRuns.outOfDateHelp")}</p>}
      {run.error && <p className="field-error selectable">{run.error}</p>}
      {run.output_cut && <p className="muted">{t("testRuns.outputCut")}</p>}
      <pre className="test-run-output mono selectable" role="region" tabIndex={0} aria-label={t("testRuns.output")}>
        {run.output || t(nothing)}
      </pre>
      {run.criteria.length > 0 && code !== "changed" && <UseAsProof run={run} onProven={onProven} />}
    </div>
  );
}

function UseAsProof({ run, onProven }: { run: TestRunDetail; onProven: () => Promise<void> }) {
  const t = useT();
  const id = useId();
  const [criterion, setCriterion] = useState(0);
  const [busy, setBusy] = useState(false);
  const used = run.proof_criterion === criterion;
  const prove = async () => {
    setBusy(true);
    try {
      await testRunsApi.useAsProof(run.id, criterion);
      toast("success", t("repoActions.proofSaved"));
    } catch (e) {
      toast("error", t("repoActions.proofFailed"), failText(e));
    } finally {
      setBusy(false);
      void onProven();
    }
  };
  return (
    <div className="test-run-proof">
      <label htmlFor={id}>{t("repoActions.proofFor")}</label>
      <select id={id} className="select" value={criterion} onChange={(e) => setCriterion(Number(e.currentTarget.value))}>
        {run.criteria.map((c, i) => (
          <option key={i} value={i}>
            {c}
          </option>
        ))}
      </select>
      <Button size="sm" busy={busy} disabled={used} onClick={() => void prove()}>
        {t(used ? "repoActions.proofUsed" : "repoActions.useAsProof")}
      </Button>
    </div>
  );
}
