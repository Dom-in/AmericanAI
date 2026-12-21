import { ExtensionGrantsPanel } from "@/features/extensions/ExtensionGrantsPanel";
import { GoalsPanel } from "@/features/goals/GoalsPanel";
import { CompanyPausedMark } from "@/features/pauses/CompanyPausePanel";
import { CompanyPauseButton, CompanyPauseSection } from "@/features/pauses/CompanyPauseSection";
import { PlanFirstSetting } from "@/features/plan-first/PlanFirstSetting";
import { SuggestedWorkPanel } from "@/features/suggested-work/SuggestedWorkPanel";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Pencil, Trash2, Users } from "lucide-react";
import { Link } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { Spot } from "@/components/Spot";
import { Avatar, RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Panel, Skeleton, StatTile } from "@/components/ui";
import { api, type Company } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatInt, formatUsd } from "@/lib/format";
import { useCompanyOverview } from "@/lib/queries";
import { splitWork } from "@/lib/work";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";
import { BossProposalsPanel } from "./BossProposalsPanel";
import { HandbookPanel } from "./HandbookPanel";
import { TaskBriefRow } from "./TaskBriefRow";

/**
 * One company. What is happening and what waits for the owner stay in view; set-up most people
 * touch once or never is closed below it.
 */
export function CompanyOverviewPanel({ company, onEdit, onDelete }: { company: Company; onEdit: () => void; onDelete: () => void }) {
  const overview = useCompanyOverview(company.id);
  const client = useQueryClient();
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", tt("companies.stopFailed"), e),
  });
  const o = overview.data;
  const counts = o?.task_stats.counts;
  // The same "working" and "waiting" as on Start.
  const { working, waiting } = o ? splitWork(o) : { working: [], waiting: [] };
  const forYou = o ? o.pending_approvals + o.reviewing_tasks.length + waiting.length : 0;
  // Work that outlived its last employee still needs the owner, so it keeps the figures in view.
  const nobodyYet = o !== undefined && o.stats.headcount === 0 && o.pending_approvals + o.reviewing_tasks.length + o.blocked_tasks.length + working.length + waiting.length === 0;

  return (
    <div className="company-overview">
      <section className="company-hero">
        <Avatar id={company.id} name={company.name} size="lg" square />
        <div className="company-hero-text">
          <h2 className="truncate">{company.name}</h2>
          {company.mission ? <p className="selectable">{templateText(company.mission)}</p> : <p>{tt("companyScreens.noMission")}</p>}
          {company.description && <p className="selectable">{templateText(company.description)}</p>}
          <div className="company-rules muted">
            <span>{tt(`companies.policy.${company.policy.approval_policy}`)}</span>
            <span>{company.monthly_budget_usd != null ? `${tt("companies.monthlyBudget")}: ${formatUsd(company.monthly_budget_usd)}` : tt("companies.noBudget")}</span>
          </div>
        </div>
        <div className="company-hero-actions">
          <CompanyPausedMark company={company} />
          <Button icon={Pencil} onClick={onEdit}>
            {tt("common.edit")}
          </Button>
          <CompanyPauseButton company={company} />
          <Link to="/employees" className="btn btn-secondary">
            <Users size={14} aria-hidden />
            <span>{tt("org.employees")}</span>
          </Link>
          <Button variant="ghost" icon={Trash2} onClick={onDelete}>
            {tt("companyDelete.open")}
          </Button>
        </div>
      </section>

      <BossProposalsPanel companyId={company.id} />

      {overview.error && <ErrorState error={overview.error} title={tt("companies.overviewFailed")} onRetry={() => void overview.refetch()} />}
      {overview.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {o && counts && nobodyYet && (
        <div className="panel">
          <EmptyState
            icon={Users}
            title={tt("org.nobodyYet")}
            actions={
              <Link to="/employees" className="btn btn-primary">
                <span>{tt("org.hireFirst")}</span>
              </Link>
            }
          >
            <p>{tt("companyScreens.hireFirstBody")}</p>
          </EmptyState>
        </div>
      )}
      {o && counts && !nobodyYet && (
        <>
          <div className="stat-grid" role="group" aria-label={tt("companies.atAGlance")}>
            <StatTile
              to="/reviews"
              label={tt("companies.waitingForYou")}
              value={formatInt(forYou)}
              note={[tt("companies.nApprovals", { count: o.pending_approvals }), tt("companies.nReviews", { count: o.reviewing_tasks.length }), waiting.length > 0 && tt("companies.nHeldUp", { count: waiting.length })].filter(Boolean).join(" · ")}
              tone={forYou > 0 ? "warn" : undefined}
            />
            <StatTile
              to="/agents"
              label={tt("companies.workingNow")}
              value={formatInt(working.length)}
              tone={working.length > 0 ? "accent" : undefined}
            />
            <StatTile
              to="/tasks"
              label={tt("companies.openTasks")}
              value={formatInt(counts.remaining)}
              note={[tt("companies.nCompleted", { count: counts.completed }), counts.blocked > 0 && tt("companies.nBlocked", { count: counts.blocked }), counts.overdue > 0 && tt("companies.nOverdue", { count: counts.overdue })].filter(Boolean).join(" · ")}
            />
            <StatTile
              to="/employees"
              label={tt("companies.employees")}
              value={formatInt(o.stats.headcount)}
              note={`${tt("companies.nDepartments", { count: o.stats.departments })}${o.stats.retired > 0 ? ` · ${tt("companies.nRetired", { count: o.stats.retired })}` : ""}`}
            />
          </div>

          {(o.blocked_tasks.length > 0 || o.reviewing_tasks.length > 0) && (
            <Panel title={tt("companies.needsAttention")} flush>
              <ul className="link-list">
                {[...o.reviewing_tasks, ...o.blocked_tasks].map((t) => (
                  <TaskBriefRow key={t.id} task={t} />
                ))}
              </ul>
            </Panel>
          )}

          {waiting.length > 0 && (
            <Panel title={tt("companies.waitingForYou")} flush>
              <ul className="run-list">
                {waiting.map((r) => (
                  <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
                ))}
              </ul>
            </Panel>
          )}

          <Panel title={tt("companies.workingNow")} flush>
            {working.length === 0 ? (
              <EmptyState compact title={tt("companies.nobodyWorking")}>
                <p>{tt("companies.nobodyWorkingBody")}</p>
              </EmptyState>
            ) : (
              <ul className="run-list">
                {working.map((r) => (
                  <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
                ))}
              </ul>
            )}
          </Panel>
        </>
      )}

      <GoalsPanel company={company} />
      <SuggestedWorkPanel companyId={company.id} />

      <Disclosure title={tt("handbook.title")} summary={tt("companyScreens.handbookHint")}>
        <HandbookPanel company={company} />
      </Disclosure>
      <Disclosure title={tt("planFirst.title")} summary={tt("companyScreens.planFirstHint")}>
        <PlanFirstSetting scope={{ scope: "company", id: company.id }} />
      </Disclosure>
      <Disclosure title={tt("companyScreens.extensionsTitle")} summary={tt("companyScreens.extensionsHint")}>
        <ExtensionGrantsPanel companyId={company.id} name={company.name} />
      </Disclosure>
      <Spot id="pauses">
        <CompanyPauseSection company={company} />
      </Spot>
    </div>
  );
}
