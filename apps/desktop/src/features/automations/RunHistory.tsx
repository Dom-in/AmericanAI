import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Panel, Skeleton, Status } from "@/components/ui";
import { automationsApi, type AutomationRunView } from "@/lib/api-automations";
import { RUN_STATUS, STEP_STATUS, isFinished, triggeredBy } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomationRun, useAutomationRuns } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Runs, newest first: of one automation, or of all. */
export function RunHistory({ workflowId, workflowName, onShowAll }: { workflowId: string | null; workflowName: string | null; onShowAll: () => void }) {
  const runs = useAutomationRuns(workflowId);
  const [open, setOpen] = useState<string | null>(null);
  return (
    <Panel
      title={workflowName ? t("automations.runsOf", { name: workflowName }) : t("automations.runHistory")}
      flush
      actions={
        workflowId && (
          <Button size="sm" variant="ghost" onClick={onShowAll}>
            {t("automations.allAutomations")}
          </Button>
        )
      }
    >
      {runs.error && <ErrorState compact error={runs.error} title={t("automations.runsLoadFailed")} onRetry={() => void runs.refetch()} />}
      {runs.isPending && (
        <div className="panel-body">
          <Skeleton lines={3} />
        </div>
      )}
      {runs.data && runs.data.length === 0 && <EmptyState compact title={t("automations.noRuns")} />}
      {runs.data && runs.data.length > 0 && (
        <ul className="fact-list">
          {runs.data.map((r) => (
            <RunRow key={r.run.id} view={r} onOpen={() => setOpen(r.run.id)} />
          ))}
        </ul>
      )}
      <RunDialog runId={open} onClose={() => setOpen(null)} />
    </Panel>
  );
}

function RunRow({ view, onOpen }: { view: AutomationRunView; onOpen: () => void }) {
  const r = view.run;
  const s = RUN_STATUS[r.status];
  return (
    <li>
      <span className="truncate">
        <button type="button" className="link-btn" onClick={onOpen}>
          {view.workflow_name}
        </button>{" "}
        <span className="faint">{triggeredBy(r.trigger.kind, r.trigger.actor)}</span>
        {r.error && (
          <>
            <br />
            <span className="muted selectable">{r.error}</span>
          </>
        )}
      </span>
      <span className="row-actions">
        <Status tone={s.tone}>{s.label}</Status>
        <span className="faint">{formatRelative(r.created_at)}</span>
      </span>
    </li>
  );
}

function RunDialog({ runId, onClose }: { runId: string | null; onClose: () => void }) {
  const detail = useAutomationRun(runId);
  const client = useQueryClient();
  const [cancelling, setCancelling] = useState(false);
  const cancel = useMutation({
    mutationFn: (id: string) => automationsApi.cancelRun(id),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      setCancelling(false);
      toast("success", t("automations.runCancelled"), t("automations.staysDone"));
    },
    onError: (err) => {
      setCancelling(false);
      toast("error", t("automations.notCancelled"), err.message);
    },
  });
  const d = detail.data;
  const names = new Map((d?.workflow?.steps ?? []).map((s) => [s.id, s.name || s.id] as const));
  return (
    <Dialog
      open={runId !== null}
      onClose={onClose}
      size="lg"
      title={d?.workflow ? t("automations.runOf", { name: d.workflow.name }) : t("automations.automationRun")}
      footer={
        <>
          {d && !isFinished(d.run.status) && (
            <Button variant="danger-quiet" onClick={() => setCancelling(true)}>
              {t("automations.cancelRun")}
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
        </>
      }
    >
      {detail.error && <ErrorState compact error={detail.error} title={t("automations.runLoadFailed")} />}
      {detail.isPending && runId && <Skeleton lines={4} />}
      {d && (
        <>
          <dl className="dl">
            <dt>{t("automations.status")}</dt>
            <dd>
              <Status tone={RUN_STATUS[d.run.status].tone}>{RUN_STATUS[d.run.status].label}</Status>
            </dd>
            <dt>{t("automations.startedLabel")}</dt>
            <dd>
              {triggeredBy(d.run.trigger.kind, d.run.trigger.actor)} · {formatDateTime(d.run.created_at)}
            </dd>
            {d.run.finished_at && (
              <>
                <dt>{t("automations.finished")}</dt>
                <dd>{formatDateTime(d.run.finished_at)}</dd>
              </>
            )}
            {d.run.error && (
              <>
                <dt>{t("automations.problem")}</dt>
                <dd className="selectable">{d.run.error}</dd>
              </>
            )}
            <dt>{t("automations.definition")}</dt>
            <dd>{t("automations.version", { version: d.run.workflow_version })}</dd>
          </dl>
          {d.steps.length === 0 ? (
            <p className="muted">{t("automations.noStep")}</p>
          ) : (
            <ul className="fact-list">
              {d.steps.map((s) => (
                <li key={s.step_id}>
                  <span>
                    {names.get(s.step_id) ?? s.step_id}
                    {s.attempts > 1 && <span className="faint"> · {t("automations.attempts", { count: s.attempts })}</span>}
                    {s.error && (
                      <>
                        <br />
                        <span className="muted selectable">{s.error}</span>
                      </>
                    )}
                    {s.approval?.decision && (
                      <>
                        <br />
                        <span className="faint">
                          {s.approval.decision.approved ? t("automations.approved") : t("automations.rejected")}
                          {s.approval.decision.note ? `: ${s.approval.decision.note}` : ""}
                        </span>
                      </>
                    )}
                  </span>
                  <span className="faint">{STEP_STATUS[s.status]}</span>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
      <ConfirmDialog
        open={cancelling}
        onClose={() => setCancelling(false)}
        onConfirm={() => runId && cancel.mutate(runId)}
        title={t("automations.cancelTitle")}
        confirmLabel={t("automations.cancelRun")}
        danger
        busy={cancel.isPending}
      >
        <p>{t("automations.cancelBody")}</p>
      </ConfirmDialog>
    </Dialog>
  );
}
