import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Building2, CheckCircle2 } from "lucide-react";
import { Link } from "react-router";
import { TaskBriefRow } from "@/features/companies/CompaniesPage";
import { RiskMark, RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Panel, Skeleton } from "@/components/ui";
import { api } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative, plural } from "@/lib/format";
import { useBriefing } from "@/lib/queries";
import { toast } from "@/lib/toast";

/** The owner's briefing: what needs a decision first, then what is in motion. Every line is a real record. */
export function Briefing() {
  const client = useQueryClient();
  const briefing = useBriefing();
  const dismiss = useMutation({
    mutationFn: (taskId: string) => api.workDismissError(taskId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", "Could not dismiss", e.message),
  });
  const b = briefing.data;

  if (briefing.error) return <ErrorState error={briefing.error} title="The briefing could not be loaded" onRetry={() => void briefing.refetch()} />;
  if (!b)
    return (
      <div className="panel">
        <Skeleton lines={3} />
      </div>
    );
  if (b.companies.length === 0)
    return (
      <Panel>
        <EmptyState
          compact
          icon={Building2}
          title="No company yet"
          actions={
            <Link to="/companies?new=1" className="btn btn-primary">
              <span>Create a company</span>
            </Link>
          }
        >
          <p>Create a company to hire AI employees and give them work. What needs your attention will be listed here.</p>
        </EmptyState>
      </Panel>
    );

  const needs = b.pending_approvals.length + b.reviewing_tasks.length + b.blocked_tasks.length + b.failed_tasks.length + b.work_errors.length + b.waiting_runs.length;
  const notResumed = (b.recovery?.interrupted ?? []).filter((r) => !r.resumed);

  return (
    <div className="home-grid home-grid-briefing">
      <Panel title={needs > 0 ? `Needs you · ${needs}` : "Needs you"} flush>
        {needs === 0 && notResumed.length === 0 ? (
          <EmptyState compact icon={CheckCircle2} title="Nothing is waiting for you">
            <p>No approvals, reviews, blocked or failed work across {plural(b.companies.length, "company", "companies")}.</p>
          </EmptyState>
        ) : (
          <ul className="link-list">
            {b.pending_approvals.map((a) => (
              <li key={a.request.id}>
                <Link to="/reviews" className="link-row">
                  <span className="truncate">
                    <strong>Approve?</strong> {a.employee_name ?? "An employee"} wants to use <span className="mono">{a.request.tool}</span>
                    <span className="muted"> · {a.request.summary}</span>
                  </span>
                  <span className="link-row-end">
                    <span className="faint">{formatRelative(a.request.created_at)}</span>
                    <RiskMark risk={a.request.risk} />
                  </span>
                </Link>
              </li>
            ))}
            {b.reviewing_tasks.map((t) => (
              <TaskBriefRow key={t.id} task={t} showCompany />
            ))}
            {b.work_errors.map((e) => (
              <li key={`err-${e.task_id}`} className="link-row link-row-static">
                <span className="truncate">
                  <strong className="tone-danger">Work could not continue</strong>{" "}
                  <Link to={`/tasks/${e.task_id}`} className="link-btn">
                    open the task
                  </Link>
                  <span className="muted selectable"> · {e.message}</span>
                </span>
                <Button size="sm" onClick={() => dismiss.mutate(e.task_id)}>
                  Dismiss
                </Button>
              </li>
            ))}
            {b.blocked_tasks.map((t) => (
              <TaskBriefRow key={t.id} task={t} showCompany />
            ))}
            {b.failed_tasks.map((t) => (
              <TaskBriefRow key={t.id} task={t} showCompany />
            ))}
            {notResumed.map((r) => (
              <li key={`rec-${r.run_id}`}>
                <Link to={`/agents/${r.run_id}`} className="link-row">
                  <span className="truncate">
                    <strong>Interrupted when the app closed</strong> {r.employee_name}
                    <span className="muted"> · not continued: {r.not_resumed_reason ?? "unknown reason"}</span>
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        )}
        {b.waiting_runs.length > 0 && (
          <ul className="run-list">
            {b.waiting_runs.map((r) => (
              <RunRow key={r.id} run={r} />
            ))}
          </ul>
        )}
      </Panel>

      <Panel
        title={`In progress · ${b.working.length}`}
        flush
        actions={
          <Link to="/agents" className="link-btn">
            All runs
          </Link>
        }
      >
        {b.working.length === 0 ? (
          <EmptyState compact title="Nobody is working right now">
            <p>Open a task and choose Start work to put its assignee on it.</p>
          </EmptyState>
        ) : (
          <ul className="run-list">
            {b.working.map((r) => (
              <RunRow key={r.id} run={r} />
            ))}
          </ul>
        )}
      </Panel>
    </div>
  );
}
