/** Sync history: a dry run of what a sync would do now, a manual sync, and past runs. */
import { Eye, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Badge, Button, EmptyState, ErrorState, Panel, Spinner, Status } from "@/components/ui";
import { formatDateTime, formatRelative } from "@/lib/format";
import { toast } from "@/lib/toast";
import { BranchName, Loaded, useAdapterLoad } from "./common";
import { branchClassLabel, employeeName, outcomeLabel, runSummary, shortSha } from "./logic";
import type { RepoSyncView, RepositoriesApi, SyncPlan, SyncRun } from "./types";
import { useT, plural } from "@/lib/i18n";

export const HISTORY_LIMIT = 30;

export interface SyncTabProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  /** After a manual sync, so the list row's times and counts are read again. */
  onSynced: () => void;
}

export function SyncTab({ api, view, employees, onSynced }: SyncTabProps) {
  const t = useT();
  const id = view.repository_id;
  const { load, reload, set } = useAdapterLoad(() => api.syncHistory(id, HISTORY_LIMIT), id);
  return (
    <Loaded load={load} title={t("repositories.sync.loadFailed")} onRetry={reload} lines={4}>
      {(runs) => <SyncBody api={api} view={view} employees={employees} runs={runs} onRun={(run) => { set([run, ...runs].slice(0, HISTORY_LIMIT)); onSynced(); }} />}
    </Loaded>
  );
}

type PreviewState = { status: "idle" } | { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; plan: SyncPlan };

export function SyncBody({ api, view, employees, runs, onRun, initialPreview }: { api: RepositoriesApi; view: RepoSyncView; employees: ReadonlyMap<string, string>; runs: SyncRun[]; onRun: (run: SyncRun) => void; initialPreview?: SyncPlan }) {
  const [preview, setPreview] = useState<PreviewState>(initialPreview ? { status: "ready", plan: initialPreview } : { status: "idle" });
  const t = useT();
  const [syncing, setSyncing] = useState(false);
  const canSync = view.settings.selected_for_agents && view.has_local_clone;

  const runPreview = () => {
    setPreview({ status: "loading" });
    api.previewSync(view.repository_id).then(
      (plan) => setPreview({ status: "ready", plan }),
      (error: unknown) => setPreview({ status: "error", error }),
    );
  };

  const syncNow = async () => {
    setSyncing(true);
    try {
      const run = await api.syncNow(view.repository_id);
      const s = runSummary(run);
      toast(s.problems > 0 ? "error" : "success", t("repositories.sync.finished"), t("repositories.sync.finishedDetail", { updated: s.updated, asked: s.asked, problems: s.problems }));
      setPreview({ status: "idle" });
      onRun(run);
    } catch (e) {
      toast("error", t("repositories.sync.failed"), e instanceof Error ? e.message : String(e));
    } finally {
      setSyncing(false);
    }
  };

  return (
    <div className="rp-stack">
      <div className="rp-toolbar">
        <span className="muted">
          {canSync ? t("repositories.sync.intro", { branch: view.work_branch }) : t(view.has_local_clone ? "repositories.sync.selectFirst" : "repositories.sync.noClone")}
        </span>
        <div className="rp-toolbar-actions">
          <Button size="sm" icon={Eye} why={!canSync && t(view.has_local_clone ? "repositories.sync.selectFirst" : "repositories.sync.noClone")} busy={preview.status === "loading"} onClick={runPreview}>
            {t("repositories.sync.preview")}
          </Button>
          <Button size="sm" variant="primary" icon={RefreshCw} why={!canSync && t(view.has_local_clone ? "repositories.sync.selectFirst" : "repositories.sync.noClone")} busy={syncing} onClick={() => void syncNow()}>
            {t("repositories.sync.now")}
          </Button>
        </div>
      </div>

      {preview.status === "loading" && <Spinner label={t("repositories.sync.previewing")} />}
      {preview.status === "error" && <ErrorState error={preview.error} title={t("repositories.sync.previewFailed")} onRetry={runPreview} compact />}
      {preview.status === "ready" && <PlanView plan={preview.plan} employees={employees} />}

      <Panel title={t("repositories.sync.history")} flush>
        {runs.length === 0 ? (
          <EmptyState compact title={t("repositories.sync.emptyTitle")}>
            {t("repositories.sync.emptyBody")}
          </EmptyState>
        ) : (
          <ul className="rp-runs">
            {runs.map((run) => {
              const s = runSummary(run);
              return (
                <li key={run.id}>
                  <details className="rp-details">
                    <summary>
                      <span title={formatDateTime(run.started_at)}>{formatRelative(run.started_at)}</span>
                      <Badge>{t(run.trigger === "manual" ? "repositories.sync.byHand" : "repositories.sync.scheduled")}</Badge>
                      <span className="muted">{t("repositories.sync.runOnto", { strategy: t(`repositories.strategy.${run.strategy === "rebase" ? "rebase" : "merge"}`), branch: run.base_branch, sha: shortSha(run.base_sha) })}</span>
                      <span className="rp-run-counts">
                        {s.updated > 0 && <Badge tone="ok">{t("repositories.sync.nUpdated", { count: s.updated })}</Badge>}
                        {s.asked > 0 && <Badge tone="warn">{t("repositories.sync.nHanded", { count: s.asked })}</Badge>}
                        {s.problems > 0 && <Badge tone="danger">{t("repositories.sync.nProblems", { count: s.problems })}</Badge>}
                        {run.outcomes.length === 0 && <span className="faint">{t("repositories.sync.noAgentBranches")}</span>}
                      </span>
                    </summary>
                    <ul className="rp-outcomes">
                      {run.outcomes.map((o) => {
                        const l = outcomeLabel(o.outcome);
                        return (
                          <li key={o.branch}>
                            <BranchName name={o.branch} />
                            <span className="muted">{o.pr_number !== null ? t("repositories.prNumber", { n: o.pr_number }) : ""}</span>
                            <span className="muted">{employeeName(employees, o.employee_id)}</span>
                            <Status tone={l.tone}>{l.label}</Status>
                            {l.detail && <span className="rp-detail selectable">{l.detail}</span>}
                          </li>
                        );
                      })}
                    </ul>
                  </details>
                </li>
              );
            })}
          </ul>
        )}
      </Panel>
    </div>
  );
}

function PlanView({ plan, employees }: { plan: SyncPlan; employees: ReadonlyMap<string, string> }) {
  const t = useT();
  const wb = plan.work_branch_sync;
  return (
    <Panel title={t("repositories.sync.planTitle", { strategy: t(`repositories.strategy.${plan.strategy}`), branch: plan.base_branch, sha: shortSha(plan.base_sha) })}>
      <p className="rp-sub">
        {wb.class === "up_to_date" && <Status tone="ok">{t("repositories.sync.baseCurrent", { branch: plan.base_branch })}</Status>}
        {wb.class === "fast_forward" && (
          <Status tone="accent">
            {t(wb.push_to_fork ? "repositories.sync.baseMovesFork" : "repositories.sync.baseMoves", { branch: plan.base_branch, from: shortSha(wb.from), to: shortSha(wb.to) })}
          </Status>
        )}
        {wb.class === "blocked" && <Status tone="warn">{t("repositories.sync.baseBlocked", { branch: plan.base_branch, reason: wb.reason })}</Status>}
      </p>
      {plan.branches.length === 0 ? (
        <p className="muted">{t("repositories.sync.nothingToUpdate")}</p>
      ) : (
        <ul className="rp-outcomes">
          {plan.branches.map((b) => {
            const l = branchClassLabel(b.class);
            return (
              <li key={b.branch}>
                <BranchName name={b.branch} />
                <span className="muted">{b.pr_number !== null ? t("repositories.prNumber", { n: b.pr_number }) : ""}</span>
                <span className="muted">{employeeName(employees, b.employee_id)}</span>
                <Status tone={l.tone}>{l.label}</Status>
                {b.push.kind === "force_with_lease" && <Badge title={t("repositories.sync.forcePushTitle")}>{t("repositories.sync.forcePush")}</Badge>}
                {l.detail && <span className="rp-detail selectable">{l.detail}</span>}
              </li>
            );
          })}
        </ul>
      )}
      {plan.stale_branches.length > 0 && <p className="muted">{plural("repositories.sync.staleCount", plan.stale_branches.length)}</p>}
      <p className="faint">{t("repositories.sync.previewOnly")}</p>
    </Panel>
  );
}
