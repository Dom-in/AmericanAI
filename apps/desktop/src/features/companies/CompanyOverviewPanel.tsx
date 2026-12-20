import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { GoalsPanel } from "@/features/goals/GoalsPanel";
import { CompanyPausePanel, CompanyPausedMark } from "@/features/pauses/CompanyPausePanel";
import { PlanFirstSetting } from "@/features/plan-first/PlanFirstSetting";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ListChecks, Pencil, ShieldCheck, Users } from "lucide-react";
import { Link } from "react-router";
import { RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Metric, Panel, Skeleton } from "@/components/ui";
import { api, type Company } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatInt, formatUsd } from "@/lib/format";
import { useCompanyOverview } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { BossProposalsPanel } from "./BossProposalsPanel";
import { HandbookPanel } from "./HandbookPanel";
import { TaskBriefRow } from "./TaskBriefRow";

export function CompanyOverviewPanel({ company, onEdit }: { company: Company; onEdit: () => void }) {
  const overview = useCompanyOverview(company.id);
  const client = useQueryClient();
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", tt("companies.stopFailed"), e.message),
  });
  const o = overview.data;
  const counts = o?.task_stats.counts;

  return (
    <div className="company-overview">
      <section className="panel">
        <header className="panel-head">
          <h2>{company.name}</h2>
          <div className="panel-actions">
            <CompanyPausedMark company={company} />
            <Button size="sm" icon={Pencil} onClick={onEdit}>
              {tt("common.edit")}
            </Button>
          </div>
        </header>
        <div className="panel-body">
          <dl className="dl">
            <dt>{tt("companies.mission")}</dt>
            <dd className="selectable">{company.mission || <span className="muted">{tt("companies.notSet")}</span>}</dd>
            {company.description && (
              <>
                <dt>{tt("companies.descriptionLabel")}</dt>
                <dd className="selectable">{company.description}</dd>
              </>
            )}
            <dt>{tt("companies.monthlyBudget")}</dt>
            <dd>{company.monthly_budget_usd != null ? formatUsd(company.monthly_budget_usd) : <span className="muted">{tt("companies.noBudget")}</span>}</dd>
            <dt>{tt("companies.approvals")}</dt>
            <dd>{tt(`companies.policy.${company.policy.approval_policy}`)}</dd>
          </dl>
        </div>
      </section>

      {overview.error && <ErrorState error={overview.error} title={tt("companies.overviewFailed")} onRetry={() => void overview.refetch()} />}
      {overview.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {o && counts && (
        <>
          <div className="metric-strip" aria-label={tt("companies.atAGlance")}>
            <Metric label={tt("companies.employees")} value={formatInt(o.stats.headcount)} note={`${tt("companies.nDepartments", { count: o.stats.departments })}${o.stats.retired > 0 ? ` · ${tt("companies.nRetired", { count: o.stats.retired })}` : ""}`} />
            <Metric label={tt("companies.workingNow")} value={formatInt(o.working.length)} note={o.waiting_runs.length > 0 ? tt("companies.nHeldUp", { count: o.waiting_runs.length }) : tt("companies.runsInMotion")} tone={o.working.length > 0 ? "accent" : undefined} />
            <Metric
              label={tt("companies.openTasks")}
              value={formatInt(counts.remaining)}
              note={[tt("companies.nCompleted", { count: counts.completed }), counts.blocked > 0 && tt("companies.nBlocked", { count: counts.blocked }), counts.overdue > 0 && tt("companies.nOverdue", { count: counts.overdue })].filter(Boolean).join(" · ")}
            />
            <Metric
              label={tt("companies.waitingForYou")}
              value={formatInt(o.pending_approvals + o.reviewing_tasks.length)}
              note={`${tt("companies.nApprovals", { count: o.pending_approvals })} · ${tt("companies.nReviews", { count: o.reviewing_tasks.length })}`}
              tone={o.pending_approvals + o.reviewing_tasks.length > 0 ? "warn" : undefined}
            />
          </div>

          <div className="quick-links">
            <Link to="/employees" className="btn btn-secondary">
              <Users size={14} aria-hidden />
              <span>{tt("companies.organisation")}</span>
            </Link>
            <Link to="/tasks" className="btn btn-secondary">
              <ListChecks size={14} aria-hidden />
              <span>{tt("companies.tasks")}</span>
            </Link>
            <Link to="/board" className="btn btn-secondary">
              <span>{tt("companies.taskBoard")}</span>
            </Link>
            {o.pending_approvals + o.reviewing_tasks.length > 0 && (
              <Link to="/reviews" className="btn btn-secondary">
                <ShieldCheck size={14} aria-hidden />
                <span>{tt("companies.reviewsAndApprovals")}</span>
              </Link>
            )}
          </div>

          <Panel title={tt("companies.workingNow")} flush>
            {o.working.length + o.waiting_runs.length === 0 ? (
              <EmptyState compact title={tt("companies.nobodyWorking")}>
                <p>{tt("companies.nobodyWorkingBody")}</p>
              </EmptyState>
            ) : (
              <ul className="run-list">
                {[...o.working, ...o.waiting_runs].map((r) => (
                  <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
                ))}
              </ul>
            )}
          </Panel>

          <ExtensionGrantsPanel companyId={company.id} name={company.name} />

          {(o.blocked_tasks.length > 0 || o.reviewing_tasks.length > 0) && (
            <Panel title={tt("companies.needsAttention")} flush>
              <ul className="link-list">
                {[...o.reviewing_tasks, ...o.blocked_tasks].map((t) => (
                  <TaskBriefRow key={t.id} task={t} />
                ))}
              </ul>
            </Panel>
          )}
        </>
      )}

      <GoalsPanel company={company} />

      <HandbookPanel company={company} />

      <BossProposalsPanel companyId={company.id} />
      <CompanyPausePanel company={company} />

      <Panel title={tt("planFirst.title")}>
        <PlanFirstSetting scope={{ scope: "company", id: company.id }} />
      </Panel>
    </div>
  );
}
