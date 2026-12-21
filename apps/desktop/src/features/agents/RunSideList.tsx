import { Link } from "react-router";
import { AgentStatusMark } from "@/components/work";
import type { RunSummary } from "@/lib/api";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useAgentRuns } from "@/lib/queries";
import { runFinished } from "@/lib/work";
import { taskTitle } from "@/lib/backendText";

/** Runs beside the open one: Running, Waiting, Finished. Same data as the Runs page. */
export function RunSideList({ current }: { current: string | null }) {
  const runs = useAgentRuns(null);
  const all = runs.data ?? [];
  const groups: [string, RunSummary[]][] = [
    [t("runView.running"), all.filter((r) => r.executing)],
    [t("runView.waiting"), all.filter((r) => !r.executing && !runFinished(r.status))],
    [t("runView.finished"), all.filter((r) => runFinished(r.status))],
  ];
  return (
    <nav className="run-side" aria-label={t("runView.sideLabel")}>
      {runs.error && <p className="muted">{t("runs.loadFailed")}</p>}
      {groups.map(([title, items]) =>
        items.length === 0 ? null : (
          <section key={title} className="run-side-group">
            <h2 className="run-side-title">
              {title} <span className="faint num">{items.length}</span>
            </h2>
            <ul className="plain-list">
              {items.map((r) => (
                <li key={r.id}>
                  <Link to={`/agents/${r.id}`} className={r.id === current ? "run-side-item is-current" : "run-side-item"} aria-current={r.id === current ? "page" : undefined}>
                    <span className="run-side-name truncate">{r.employee_name}</span>
                    <span className="muted truncate">{taskTitle(r.task_title) ?? t("runs.runFallback")}</span>
                    <span className="run-side-line">
                      <AgentStatusMark status={r.status} />
                      <span className="faint">{formatRelative(r.updated_at)}</span>
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ),
      )}
    </nav>
  );
}
