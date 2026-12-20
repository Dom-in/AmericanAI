import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button, ErrorState, Section } from "@/components/ui";
import { automationsApi, type PendingApproval, type WorkflowRun } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomationApprovals, useAutomationRuns } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { unansweredNote } from "./ask";
import "../records/records.css";

/**
 * Runs that cannot go on without a person: a held step to approve or reject,
 * or an action the app was interrupted in that must not simply run twice.
 * Shown only when there is something to decide.
 */
export function HeldRuns() {
  const approvals = useAutomationApprovals();
  const runs = useAutomationRuns(null);
  const checks = (runs.data ?? []).filter((r) => r.run.status === "needs_verification");
  const held = approvals.data ?? [];
  if (approvals.error) return <ErrorState compact error={approvals.error} title={t("automations.heldLoadFailed")} onRetry={() => void approvals.refetch()} />;
  if (held.length === 0 && checks.length === 0) return null;
  return (
    <Section title={t("automations.waitingForYou")} count={held.length + checks.length}>
      <ul className="rec-card">
        {held.map((p) => (
          <HeldStep key={p.run.id} pending={p} />
        ))}
        {checks.map((r) => (
          <Interrupted key={r.run.id} run={r.run} name={r.workflow_name} />
        ))}
      </ul>
    </Section>
  );
}

function useRefresh() {
  const client = useQueryClient();
  return () => void client.invalidateQueries({ queryKey: queryKeys.automations });
}

function HeldStep({ pending }: { pending: PendingApproval }) {
  const refresh = useRefresh();
  const [note, setNote] = useState("");
  const [noting, setNoting] = useState(false);
  const silence = unansweredNote(pending);
  const decide = useMutation({
    mutationFn: (approve: boolean) => automationsApi.decide(pending.run.id, approve, note.trim() || null),
    onSuccess: (_run, approve) => {
      refresh();
      toast("success", approve ? t("automations.approvedContinues") : t("automations.rejectedStep"));
    },
    onError: (err) => toast("error", t("automations.decisionFailed"), err.message),
  });
  return (
    <li className="rec-row rec-row-plain">
      <div className="rec-text">
        <span className="rec-title">
          <strong>{pending.workflow_name}</strong>: <span className="selectable">{pending.approval.prompt}</span>
        </span>
        <span className="rec-meta">
          <span>{t("automations.asked", { time: formatRelative(pending.approval.requested_at) })}</span>
          {silence && <span>{t(`automationAsk.${silence.key}`, { time: formatDateTime(silence.at) })}</span>}
          {pending.then && <span>{t("automationAsk.heldThen", { step: pending.then })}</span>}
          {!noting && (
            <button type="button" className="rec-link" onClick={() => setNoting(true)}>
              {t("records.auto.addNote")}
            </button>
          )}
        </span>
        {noting && <input className="input" autoFocus placeholder={t("automations.note")} aria-label={t("automations.noteLabel")} value={note} onChange={(e) => setNote(e.target.value)} />}
      </div>
      <span className="row-actions">
        <Button variant="primary" busy={decide.isPending && decide.variables === true} disabled={decide.isPending} onClick={() => decide.mutate(true)}>
          {t("automations.approve")}
        </Button>
        <Button variant="danger-quiet" busy={decide.isPending && decide.variables === false} disabled={decide.isPending} onClick={() => decide.mutate(false)}>
          {t("automations.reject")}
        </Button>
      </span>
    </li>
  );
}

function Interrupted({ run, name }: { run: WorkflowRun; name: string }) {
  const refresh = useRefresh();
  const resolve = useMutation({
    mutationFn: (retry: boolean) => automationsApi.resolve(run.id, retry),
    onSuccess: (_r, retry) => {
      refresh();
      toast("success", retry ? t("automations.stepAgain") : t("automations.endedFailed"));
    },
    onError: (err) => toast("error", t("automations.notSettled"), err.message),
  });
  return (
    <li className="rec-row rec-row-plain">
      <div className="rec-text">
        <span className="rec-title">
          <strong>{name}</strong>: {t("automations.interrupted", { step: run.failed_step ?? run.current_step ?? "?" })}
        </span>
        <span className="rec-meta">{t("automations.checkResult")}</span>
      </div>
      <span className="row-actions">
        <Button disabled={resolve.isPending} onClick={() => resolve.mutate(true)}>
          {t("automations.runStepAgain")}
        </Button>
        <Button variant="danger-quiet" disabled={resolve.isPending} onClick={() => resolve.mutate(false)}>
          {t("automations.endRun")}
        </Button>
      </span>
    </li>
  );
}
