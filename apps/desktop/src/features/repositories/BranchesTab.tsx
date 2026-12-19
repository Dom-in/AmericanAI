/** Branches & PRs: agent branches, their pull requests' CI, fix tasks, and stale branches to clean up. */
import { Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, Panel } from "@/components/ui";
import { toast } from "@/lib/toast";
import { BranchName, CiBadgeMark, Loaded, useAdapterLoad } from "./common";
import { agentBranchRows, attemptsLabel, cleanupCandidates, cleanupEligibility, employeeName, whereLabel } from "./logic";
import type { OpenAgentBranch, PrCiStatus, RepoSyncView, RepositoriesApi, StaleBranch } from "./types";
import { useT, plural, tr } from "@/lib/i18n";

export interface BranchesTabProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  onOpenTask?: ((taskId: string) => void) | undefined;
}

interface BranchData {
  branches: OpenAgentBranch[];
  statuses: PrCiStatus[];
  stale: StaleBranch[];
}

export function BranchesTab({ api, view, employees, onOpenTask }: BranchesTabProps) {
  const t = useT();
  const id = view.repository_id;
  const { load, reload } = useAdapterLoad<BranchData>(
    () => Promise.all([api.agentBranches(id), api.ciStatuses(id), api.staleBranches(id)]).then(([branches, statuses, stale]) => ({ branches, statuses, stale })),
    id,
  );
  return (
    <Loaded load={load} title={t("repositories.branches.loadFailed")} onRetry={reload} lines={5}>
      {(d) => <BranchesBody api={api} view={view} employees={employees} onOpenTask={onOpenTask} {...d} onCleanupRequested={reload} />}
    </Loaded>
  );
}

export interface BranchesBodyProps extends BranchesTabProps, BranchData {
  onCleanupRequested: () => void;
}

export function BranchesBody({ api, view, employees, onOpenTask, branches, statuses, stale, onCleanupRequested }: BranchesBodyProps) {
  const t = useT();
  const rows = agentBranchRows(branches, statuses, view.work_branch);
  const [cleanup, setCleanup] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  const candidates = cleanupCandidates(stale);
  /** Deleting remote branches has no backend yet; without `requestCleanup` the stale list is read-only. */
  const canCleanUp = api.requestCleanup !== undefined;

  const requestCleanup = async (names: string[]) => {
    if (!api.requestCleanup) return;
    setBusy(true);
    try {
      const r = await api.requestCleanup(view.repository_id, names);
      toast(
        "success",
        r.status === "approved" ? t("repositories.branches.cleaningUp", { what: names.length === 1 ? names[0]! : plural("repositories.branches.nBranches", names.length) }) : t("repositories.branches.cleanupWaiting"),
        r.status === "approved" ? undefined : t("repositories.branches.cleanupWaitingHint"),
      );
      setCleanup(null);
      onCleanupRequested();
    } catch (e) {
      toast("error", t("repositories.branches.cleanupFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="rp-stack">
      <Panel title={t("repositories.branches.agentTitle")} flush>
        {rows.length === 0 ? (
          <EmptyState compact title={t("repositories.branches.emptyTitle")}>
            {t("repositories.branches.emptyBody", { branch: view.work_branch })}
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th scope="col">{t("repositories.branches.branch")}</th>
                  <th scope="col">{t("repositories.branches.pr")}</th>
                  <th scope="col">{t("repositories.branches.employee")}</th>
                  <th scope="col">{t("repositories.branches.ci")}</th>
                  <th scope="col">{t("repositories.branches.fix")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map(({ branch: b, ci, badge, offBase }) => {
                  const attempts = ci ? attemptsLabel(ci) : null;
                  return (
                    <tr key={b.branch}>
                      <td>
                        <BranchName name={b.branch} />
                        {offBase && (
                          <div className="rp-sub">
                            <Badge tone="warn" title={t("repositories.branches.offBaseTitle")}>
                              {t("repositories.branches.targets", { branch: b.base_branch })}
                            </Badge>
                          </div>
                        )}
                      </td>
                      <td className="num">{b.pr_number !== null ? `#${b.pr_number}` : <span className="faint">{t("repositories.branches.noPrYet")}</span>}</td>
                      <td>{employeeName(employees, b.employee_id)}</td>
                      <td>
                        {badge ? <CiBadgeMark state={ci?.state ?? null} /> : <span className="faint">—</span>}
                        {ci && ci.failing.length > 0 && (
                          <ul className="rp-failing" aria-label={t("repositories.branches.failingChecks")}>
                            {ci.failing.map((f) => (
                              <li key={f} className="mono">
                                {f}
                              </li>
                            ))}
                          </ul>
                        )}
                        {ci && ci.possibly_flaky.length > 0 && <div className="rp-sub muted">{t("repositories.branches.flaky", { checks: ci.possibly_flaky.map((f) => `${f.job} › ${f.step}`).join(", ") })}</div>}
                      </td>
                      <td>
                        {ci?.fix_task ? (
                          onOpenTask ? (
                            <button type="button" className="link-btn" onClick={() => onOpenTask(ci.fix_task!)}>
                              {t("repositories.branches.fixTask")}
                            </button>
                          ) : (
                            <span>{t("repositories.branches.fixTask")}</span>
                          )
                        ) : (
                          <span className="faint">—</span>
                        )}
                        {attempts && (
                          <div className="rp-sub">
                            <Badge tone={attempts.tone}>{attempts.text}</Badge>
                          </div>
                        )}
                        {ci?.owner_notified_at && <div className="rp-sub muted">{t("repositories.branches.ownerNotified")}</div>}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title={t("repositories.branches.staleTitle")}
        flush
        actions={
          canCleanUp && candidates.length > 1 ? (
            <Button size="sm" icon={Trash2} onClick={() => setCleanup(candidates)}>
              {t("repositories.branches.cleanUpAll", { count: candidates.length })}
            </Button>
          ) : undefined
        }
      >
        {stale.length === 0 ? (
          <EmptyState compact title={t("repositories.branches.noStale")}>
            {t(canCleanUp ? "repositories.branches.staleBodyCleanup" : "repositories.branches.staleBody")}
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th scope="col">{t("repositories.branches.branch")}</th>
                  <th scope="col">{t("repositories.branches.pr")}</th>
                  <th scope="col">{t("repositories.branches.employee")}</th>
                  <th scope="col">{t("repositories.branches.where")}</th>
                  {canCleanUp && (
                    <th scope="col">
                      <span className="sr-only">{t("repositories.branches.actions")}</span>
                    </th>
                  )}
                </tr>
              </thead>
              <tbody>
                {stale.map((s) => {
                  const ok = cleanupEligibility(s);
                  return (
                    <tr key={s.branch}>
                      <td>
                        <BranchName name={s.branch} />
                      </td>
                      <td>
                        {s.pr_number !== null ? `#${s.pr_number} ` : ""}
                        <Badge tone={s.pr_state === "merged" ? "ok" : "neutral"}>{tr(`repositories.prState.${s.pr_state}`, s.pr_state)}</Badge>
                      </td>
                      <td>{employeeName(employees, s.employee_id)}</td>
                      <td>{whereLabel(s)}</td>
                      {canCleanUp && (
                        <td className="row-actions">
                          <Button size="sm" variant="ghost" icon={Trash2} disabled={!ok.allowed} aria-describedby={!ok.allowed && ok.reason ? `rp-cleanup-${s.branch}` : undefined} onClick={() => setCleanup([s.branch])}>
                            {t("repositories.branches.cleanUp")}
                          </Button>
                          {!ok.allowed && ok.reason && (
                            <span className="rp-reason" id={`rp-cleanup-${s.branch}`}>
                              {ok.reason}
                            </span>
                          )}
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <ConfirmDialog
        open={canCleanUp && cleanup !== null}
        onClose={() => setCleanup(null)}
        onConfirm={() => cleanup && void requestCleanup(cleanup)}
        title={cleanup && cleanup.length === 1 ? t("repositories.branches.deleteOne", { branch: cleanup[0]! }) : plural("repositories.branches.deleteMany", cleanup?.length ?? 0)}
        confirmLabel={t("repositories.branches.askToDelete")}
        danger
        busy={busy}
      >
        <p>{t("repositories.branches.deleteBody")}</p>
        <p className="muted">{t("repositories.branches.deleteQueue")}</p>
        {cleanup && cleanup.length > 1 && (
          <ul className="rp-affected">
            {cleanup.map((n) => (
              <li key={n}>
                <BranchName name={n} />
              </li>
            ))}
          </ul>
        )}
      </ConfirmDialog>
    </div>
  );
}
