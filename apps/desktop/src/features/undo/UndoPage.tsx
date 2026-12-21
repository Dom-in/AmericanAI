import { useQuery } from "@tanstack/react-query";
import { History } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, EmptyState, Page, Panel, Skeleton, cx } from "@/components/ui";
import { api } from "@/lib/api";
import { undoApi } from "@/lib/api-undo";
import { taskTitle } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { UNDO_KEY } from "@/lib/undo";
import { formatDateTime, formatRelative } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { RunChangesPanel } from "./RunChangesPanel";
import "./undo.css";

const RECENT = 100;

/** Runs that changed files, what each changed, and putting files back as they were before the run. */
export function UndoPage() {
  const runs = useQuery({ queryKey: [...UNDO_KEY, "runs"], queryFn: () => undoApi.recentRuns(RECENT) });
  const [selected, setSelected] = useState<string | null>(null);
  // Who did the work and for which task. The list is still useful without it.
  const work = useQuery({ queryKey: [...queryKeys.work, "undo", RECENT], queryFn: () => api.agentRuns(null, RECENT) });
  const byRun = useMemo(() => new Map((work.data ?? []).map((r) => [r.id, r])), [work.data]);
  const newest = runs.data?.[0]?.run_id ?? null;
  const current = selected ?? newest;
  /** The chosen work dropped off the list. Say so; never put other work under the same button. */
  const gone = !!selected && !!runs.data && !runs.data.some((r) => r.run_id === selected);
  // Stay on what is on screen: newer work joining the list must not move the owner to other files.
  useEffect(() => {
    if (!selected && newest && !runs.isFetching) setSelected(newest);
  }, [selected, newest, runs.isFetching]);

  return (
    <Page wide title={t("undo.title")} description={t("undo.description")}>
      {runs.error ? (
        <LoadProblem error={runs.error} title={t("undo.loadFailed")} onRetry={() => void runs.refetch()} />
      ) : runs.isPending ? (
        <Skeleton lines={4} />
      ) : runs.data.length === 0 ? (
        <Panel>
          <EmptyState icon={History} title={t("undo.noRuns")}>
            <p>{t("undo.noRunsBody")}</p>
          </EmptyState>
        </Panel>
      ) : (
        <div className="undo-layout">
          <Panel title={t("undo.recentRuns")} flush>
            <ul className="undo-runs" aria-label={t("undo.recentRuns")}>
              {runs.data.map((r) => (
                <li key={r.run_id}>
                  <button type="button" className={cx("undo-run", r.run_id === current && "is-selected")} aria-current={r.run_id === current ? "true" : undefined} onClick={() => setSelected(r.run_id)}>
                    <span className="undo-run-title">{taskTitle(byRun.get(r.run_id)?.task_title) ?? t("undo.runTitle", { when: formatRelative(r.created_at) })}</span>
                    <span className="undo-run-meta">
                      {byRun.get(r.run_id) && <span>{byRun.get(r.run_id)?.employee_name}</span>}
                      <span title={formatDateTime(r.created_at)}>{formatRelative(r.created_at)}</span>
                      <span>{plural("undo.files", r.files)}</span>
                      {r.kept && <Badge tone="accent">{t("undo.kept")}</Badge>}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </Panel>
          {gone && (
            <Panel>
              <EmptyState icon={History} title={t("undo.goneTitle")}>
                <p>{t("undo.goneBody")}</p>
              </EmptyState>
            </Panel>
          )}
          {current && !gone && <RunChangesPanel key={current} runId={current} summary={byRun.get(current)} />}
        </div>
      )}
      <p className="muted">
        {t("undo.runsHint")} <Link to="/agents">{t("undo.openRuns")}</Link>
      </p>
    </Page>
  );
}
