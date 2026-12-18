import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Panel, Skeleton, Status } from "@/components/ui";
import { automationsApi, type AutomationRunView } from "@/lib/api-automations";
import { RUN_STATUS, STEP_STATUS, isFinished, triggeredBy } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomationRun, useAutomationRuns } from "@/lib/queries";
import { toast } from "@/lib/toast";

/** Runs, newest first: of one automation, or of all. */
export function RunHistory({ workflowId, workflowName, onShowAll }: { workflowId: string | null; workflowName: string | null; onShowAll: () => void }) {
  const runs = useAutomationRuns(workflowId);
  const [open, setOpen] = useState<string | null>(null);
  return (
    <Panel
      title={workflowName ? `Runs of "${workflowName}"` : "Run history"}
      flush
      actions={
        workflowId && (
          <Button size="sm" variant="ghost" onClick={onShowAll}>
            All automations
          </Button>
        )
      }
    >
      {runs.error && <ErrorState compact error={runs.error} title="Runs could not be loaded" onRetry={() => void runs.refetch()} />}
      {runs.isPending && (
        <div className="panel-body">
          <Skeleton lines={3} />
        </div>
      )}
      {runs.data && runs.data.length === 0 && <EmptyState compact title="No runs yet" />}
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
      toast("success", "Run cancelled", "What it already did stays done.");
    },
    onError: (err) => {
      setCancelling(false);
      toast("error", "The run was not cancelled", err.message);
    },
  });
  const d = detail.data;
  const names = new Map((d?.workflow?.steps ?? []).map((s) => [s.id, s.name || s.id] as const));
  return (
    <Dialog
      open={runId !== null}
      onClose={onClose}
      size="lg"
      title={d?.workflow ? `Run of "${d.workflow.name}"` : "Automation run"}
      footer={
        <>
          {d && !isFinished(d.run.status) && (
            <Button variant="danger-quiet" onClick={() => setCancelling(true)}>
              Cancel run
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            Close
          </Button>
        </>
      }
    >
      {detail.error && <ErrorState compact error={detail.error} title="The run could not be loaded" />}
      {detail.isPending && runId && <Skeleton lines={4} />}
      {d && (
        <>
          <dl className="dl">
            <dt>Status</dt>
            <dd>
              <Status tone={RUN_STATUS[d.run.status].tone}>{RUN_STATUS[d.run.status].label}</Status>
            </dd>
            <dt>Started</dt>
            <dd>
              {triggeredBy(d.run.trigger.kind, d.run.trigger.actor)} · {formatDateTime(d.run.created_at)}
            </dd>
            {d.run.finished_at && (
              <>
                <dt>Finished</dt>
                <dd>{formatDateTime(d.run.finished_at)}</dd>
              </>
            )}
            {d.run.error && (
              <>
                <dt>Problem</dt>
                <dd className="selectable">{d.run.error}</dd>
              </>
            )}
            <dt>Definition</dt>
            <dd>Version {d.run.workflow_version}</dd>
          </dl>
          {d.steps.length === 0 ? (
            <p className="muted">No step has started yet.</p>
          ) : (
            <ul className="fact-list">
              {d.steps.map((s) => (
                <li key={s.step_id}>
                  <span>
                    {names.get(s.step_id) ?? s.step_id}
                    {s.attempts > 1 && <span className="faint"> · {s.attempts} attempts</span>}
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
                          {s.approval.decision.approved ? "Approved" : "Rejected"}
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
        title="Cancel this run?"
        confirmLabel="Cancel run"
        danger
        busy={cancel.isPending}
      >
        <p>The run stops before its next step. Tasks, messages or notifications it already created stay.</p>
      </ConfirmDialog>
    </Dialog>
  );
}
