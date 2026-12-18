import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button, ErrorState, Panel } from "@/components/ui";
import { automationsApi, type PendingApproval, type WorkflowRun } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useAutomationApprovals, useAutomationRuns } from "@/lib/queries";
import { toast } from "@/lib/toast";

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
  if (approvals.error) return <ErrorState compact error={approvals.error} title="Held automation steps could not be loaded" onRetry={() => void approvals.refetch()} />;
  if (held.length === 0 && checks.length === 0) return null;
  return (
    <Panel title="Waiting for you" flush>
      <ul className="fact-list">
        {held.map((p) => (
          <HeldStep key={p.run.id} pending={p} />
        ))}
        {checks.map((r) => (
          <Interrupted key={r.run.id} run={r.run} name={r.workflow_name} />
        ))}
      </ul>
    </Panel>
  );
}

function useRefresh() {
  const client = useQueryClient();
  return () => void client.invalidateQueries({ queryKey: queryKeys.automations });
}

function HeldStep({ pending }: { pending: PendingApproval }) {
  const refresh = useRefresh();
  const [note, setNote] = useState("");
  const decide = useMutation({
    mutationFn: (approve: boolean) => automationsApi.decide(pending.run.id, approve, note.trim() || null),
    onSuccess: (_run, approve) => {
      refresh();
      toast("success", approve ? "Approved; the run continues" : "Rejected; the step will not run");
    },
    onError: (err) => toast("error", "The decision was not applied", err.message),
  });
  return (
    <li>
      <span>
        <strong>{pending.workflow_name}</strong>: <span className="selectable">{pending.approval.prompt}</span>
        <br />
        <span className="faint">Asked {formatRelative(pending.approval.requested_at)}</span>
        <br />
        <input className="input" placeholder="Note (optional)" aria-label="Note for this decision" value={note} onChange={(e) => setNote(e.target.value)} />
      </span>
      <span className="row-actions">
        <Button size="sm" variant="primary" busy={decide.isPending && decide.variables === true} disabled={decide.isPending} onClick={() => decide.mutate(true)}>
          Approve
        </Button>
        <Button size="sm" variant="danger-quiet" busy={decide.isPending && decide.variables === false} disabled={decide.isPending} onClick={() => decide.mutate(false)}>
          Reject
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
      toast("success", retry ? "The step will run again" : "The run was ended as failed");
    },
    onError: (err) => toast("error", "The run was not settled", err.message),
  });
  return (
    <li>
      <span>
        <strong>{name}</strong>: the app stopped while step "{run.failed_step ?? run.current_step ?? "?"}" was running. Nobody knows whether it finished.
        <br />
        <span className="muted">Check its result (a task or a message it would have created). Run it again only if it did not happen.</span>
      </span>
      <span className="row-actions">
        <Button size="sm" disabled={resolve.isPending} onClick={() => resolve.mutate(true)}>
          Run the step again
        </Button>
        <Button size="sm" variant="danger-quiet" disabled={resolve.isPending} onClick={() => resolve.mutate(false)}>
          End the run
        </Button>
      </span>
    </li>
  );
}
