import { Panel } from "@/components/ui";
import type { EmployeeProfileView } from "@/lib/api";
import { formatRelative, humanize } from "@/lib/format";
import { handoverReasonText } from "@/lib/work";
import { t as tt } from "@/lib/i18n";

/** Model handovers and recent tool calls; each panel only shows when it has entries. */
export function EmployeeHistoryPanels({ view }: { view: EmployeeProfileView }) {
  return (
    <>
      {view.handovers.length > 0 && (
        <Panel title={tt("org.handovers")} flush>
          <ul className="fact-list">
            {view.handovers.map((h) => (
              <li key={`${h.run_id}-${h.at}`}>
                <span>
                  {handoverReasonText(h.reason)}
                  {h.from_model ? (
                    <>
                      {" "}
                      {tt("org.from")} <span className="mono">{h.from_model.model_id}</span>
                    </>
                  ) : null}
                </span>
                <span className="faint num">
                  {tt("ui.step", { n: h.steps_taken })} · {formatRelative(h.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      {view.recent_tool_calls.length > 0 && (
        <Panel title={tt("org.recentToolCalls")} flush>
          <ul className="fact-list">
            {view.recent_tool_calls.map((c) => (
              <li key={c.id}>
                <span className="truncate">
                  <span className="mono">{c.tool}</span> <span className="muted selectable">{c.summary}</span>
                </span>
                <span className="faint">
                  {humanize(c.decision)} · {humanize(c.outcome)} · {formatRelative(c.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </>
  );
}
