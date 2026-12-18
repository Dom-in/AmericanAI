import { useQuery } from "@tanstack/react-query";
import { History } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, EmptyState, Page, Panel, Skeleton, cx } from "@/components/ui";
import { undoApi } from "@/lib/api-undo";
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
  const current = selected ?? runs.data?.[0]?.run_id ?? null;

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
                    <span title={formatDateTime(r.created_at)}>{formatRelative(r.created_at)}</span>
                    <span className="faint">{plural("undo.files", r.files)}</span>
                    {r.kept && <Badge tone="accent">{t("undo.kept")}</Badge>}
                  </button>
                </li>
              ))}
            </ul>
          </Panel>
          {current && <RunChangesPanel key={current} runId={current} />}
        </div>
      )}
      <p className="muted">
        {t("undo.runsHint")} <Link to="/agents">{t("undo.openRuns")}</Link>
      </p>
    </Page>
  );
}
