import { useMutation, useQueryClient } from "@tanstack/react-query";
import { History, Play, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Panel, Skeleton, Switch } from "@/components/ui";
import { automationsApi, type AutomationView } from "@/lib/api-automations";
import { runCountsText } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomations, useEmergencyStop } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { HeldRuns } from "./HeldRuns";
import { RunHistory } from "./RunHistory";
import { TemplateDialog } from "./TemplateDialog";

export function AutomationsPage() {
  const list = useAutomations();
  const stop = useEmergencyStop();
  const client = useQueryClient();
  const [creating, setCreating] = useState(false);
  const [history, setHistory] = useState<AutomationView | null>(null);

  return (
    <Page
      wide
      title="Automations"
      description="Work that starts on a schedule, on an event or when you choose Run now. Automations act as the system, never as you; risky steps wait for your decision and the emergency stop halts them."
      actions={
        <>
          <Button variant="ghost" icon={RefreshCw} onClick={() => void client.invalidateQueries({ queryKey: queryKeys.automations })}>
            Refresh
          </Button>
          <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
            New from a starter
          </Button>
        </>
      }
    >
      {stop.data?.engaged && <ErrorState compact error={new Error("The emergency stop is engaged: no automation runs or takes its next step until it is released.")} title="Automations are halted" />}
      <HeldRuns />
      <Panel title="Automations" flush>
        {list.error && <ErrorState compact error={list.error} title="Automations could not be loaded" onRetry={() => void list.refetch()} />}
        {list.isPending && (
          <div className="panel-body">
            <Skeleton lines={3} />
          </div>
        )}
        {list.data && list.data.length === 0 && (
          <EmptyState compact title="No automations yet" actions={<Button onClick={() => setCreating(true)}>Choose a starter</Button>}>
            <p>Start from a starter. It is created switched off, so you can look at it before it does anything.</p>
          </EmptyState>
        )}
        {list.data && list.data.length > 0 && (
          <ul className="fact-list">
            {list.data.map((a) => (
              <AutomationRow key={a.workflow.id} view={a} onHistory={() => setHistory(a)} />
            ))}
          </ul>
        )}
      </Panel>
      <RunHistory workflowId={history?.workflow.id ?? null} workflowName={history?.workflow.name ?? null} onShowAll={() => setHistory(null)} />
      <TemplateDialog open={creating} onClose={() => setCreating(false)} />
    </Page>
  );
}

function AutomationRow({ view, onHistory }: { view: AutomationView; onHistory: () => void }) {
  const client = useQueryClient();
  const wf = view.workflow;
  const [deleting, setDeleting] = useState(false);
  const runnable = view.availability.unavailable.length === 0;
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.automations });

  const toggle = useMutation({
    mutationFn: (enabled: boolean) => automationsApi.setEnabled(wf.id, enabled),
    onSuccess: (w) => {
      refresh();
      toast("success", w.enabled ? `"${w.name}" is on` : `"${w.name}" is off`);
    },
    onError: (err) => toast("error", "The automation was not changed", err.message),
  });
  const run = useMutation({
    mutationFn: () => automationsApi.runNow(wf.id),
    onSuccess: (outcome) => {
      refresh();
      if (outcome.run) toast("success", `"${wf.name}" started`, "Its progress shows in the run history.");
      else toast("info", "No run was started", outcome.skipped ?? undefined);
    },
    onError: (err) => toast("error", "The automation did not run", err.message),
  });
  const remove = useMutation({
    mutationFn: () => automationsApi.remove(wf.id),
    onSuccess: () => {
      refresh();
      setDeleting(false);
      toast("success", `"${wf.name}" deleted`);
    },
    onError: (err) => {
      setDeleting(false);
      toast("error", "The automation was not deleted", err.message);
    },
  });

  const counts = runCountsText(view.stats);
  return (
    <li>
      <span>
        <strong>{wf.name}</strong> {view.company_name ? <Badge>{view.company_name}</Badge> : <Badge>No company</Badge>}
        <br />
        <span className="muted">{view.trigger}</span>
        {view.next_run_at && <span className="faint"> · next {formatDateTime(view.next_run_at)}</span>}
        <br />
        <span className="faint">
          {counts ?? "Never ran"}
          {view.stats.last_run_at && ` · last ${formatRelative(view.stats.last_run_at)}`}
        </span>
        {view.availability.unavailable.map((u) => (
          <span key={u.step} className="tone-warn">
            <br />
            {u.step}: {u.reason}
          </span>
        ))}
        {view.availability.trigger_note && (
          <>
            <br />
            <span className="muted">{view.availability.trigger_note}</span>
          </>
        )}
      </span>
      <span className="row-actions">
        <Switch label={`${wf.name} on`} compact checked={wf.enabled} disabled={toggle.isPending || (!wf.enabled && !runnable)} onChange={(on) => toggle.mutate(on)} />
        <Button size="sm" icon={Play} busy={run.isPending} disabled={!runnable || !wf.enabled} onClick={() => run.mutate()} title={wf.enabled ? undefined : "Switch it on first"}>
          Run now
        </Button>
        <IconButton icon={History} label="Show its runs" onClick={onHistory} />
        <IconButton icon={Trash2} label="Delete automation" onClick={() => setDeleting(true)} />
      </span>
      <ConfirmDialog open={deleting} onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} title={`Delete "${wf.name}"?`} confirmLabel="Delete automation" danger busy={remove.isPending}>
        <p>It stops running and its definition is removed. Its past runs stay in the history, and the tasks and messages it created are kept. This cannot be undone.</p>
      </ConfirmDialog>
    </li>
  );
}
