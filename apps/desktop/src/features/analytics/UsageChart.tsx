import { useState } from "react";
import type { UsagePoint } from "@/lib/api";
import { axisTicks, labelIndices, niceMax } from "@/lib/chart";
import { formatCompact, formatInt, formatUsd } from "@/lib/format";
import { bucketAxisLabel } from "@/lib/ranges";
import { t as tt } from "@/lib/i18n";
import { useRoving } from "@/lib/roving";

export type ChartMetric = "requests" | "tokens" | "cost";

function valueOf(p: UsagePoint, metric: ChartMetric): number {
  if (metric === "requests") return p.summary.requests;
  if (metric === "tokens") return p.summary.input_tokens + p.summary.output_tokens;
  return p.summary.known_cost_usd;
}

function formatValue(v: number, metric: ChartMetric): string {
  return metric === "cost" ? formatUsd(v) : metric === "tokens" ? formatCompact(v) : formatInt(v);
}

/**
 * Single-series bar chart: one bar per time bucket, one y-axis, values in a
 * hover/focus readout and in the table view. One series, so no legend.
 */
export function UsageChart({ points, metric }: { points: readonly UsagePoint[]; metric: ChartMetric }) {
  const [view, setView] = useState<"chart" | "table">("chart");
  const [active, setActive] = useState<number | null>(null);
  // The bars are one Tab stop (the newest, or the last one visited); the arrow keys, Home and End move along them.
  const [cursor, setCursor] = useState<number | null>(null);
  const bar = useRoving({ count: points.length, selectedIndex: cursor ?? points.length - 1, onMove: setCursor, orientation: "horizontal" });
  const top = niceMax(Math.max(...points.map((p) => valueOf(p, metric)), 0), metric !== "cost");
  const ticks = axisTicks(top);
  const labelled = new Set(labelIndices(points.length, 10));
  const current = active != null ? points[active] : undefined;

  return (
    <figure className="chart">
      <div className="chart-bar">
        <div className="chart-readout num" aria-live="polite">
          {current ? (
            <>
              <strong>{bucketAxisLabel(current.bucket)}</strong>
              <span>{tt("analytics.nRequests", { count: current.summary.requests })}</span>
              <span>{tt("analytics.nFailed", { count: current.summary.failures })}</span>
              <span>{tt("analytics.tokensReadout", { input: formatCompact(current.summary.input_tokens), output: formatCompact(current.summary.output_tokens) })}</span>
              <span>{tt("analytics.knownCostReadout", { cost: formatUsd(current.summary.known_cost_usd) })}</span>
              {current.summary.requests_with_unknown_cost > 0 && <span className="tone-warn">{tt("analytics.nUnknownCost", { count: current.summary.requests_with_unknown_cost })}</span>}
            </>
          ) : (
            <span className="faint">{tt("analytics.pointAtBar")}</span>
          )}
        </div>
        <button type="button" className="link-btn" onClick={() => setView((v) => (v === "chart" ? "table" : "chart"))}>
          {view === "chart" ? tt("analytics.showTable") : tt("analytics.showChart")}
        </button>
      </div>

      {view === "chart" ? (
        <div className="chart-plot">
          <div className="chart-axis-y num" aria-hidden>
            {[...ticks].reverse().map((t) => (
              <span key={t}>{formatValue(t, metric)}</span>
            ))}
          </div>
          <div className="chart-area">
            <div className="chart-grid" aria-hidden>
              {ticks.map((t) => (
                <span key={t} />
              ))}
            </div>
            <div className="chart-bars" role="list" aria-label={tt("analytics.usagePerPeriod")} onMouseLeave={() => setActive(null)}>
              {points.map((p, i) => {
                const v = valueOf(p, metric);
                return (
                  <div
                    key={p.bucket}
                    role="listitem"
                    {...bar(i)}
                    className={`chart-col${active === i ? " is-active" : ""}`}
                    aria-label={`${bucketAxisLabel(p.bucket)}: ${formatValue(v, metric)}`}
                    onMouseEnter={() => setActive(i)}
                    onFocus={() => {
                      setActive(i);
                      setCursor(i);
                    }}
                    onBlur={() => setActive(null)}
                  >
                    {v > 0 && <span className="chart-fill" style={{ height: `${Math.max((v / top) * 100, 1)}%` }} />}
                  </div>
                );
              })}
            </div>
            <div className="chart-axis-x num" aria-hidden>
              {points.map((p, i) => (
                <span key={p.bucket}>{labelled.has(i) ? bucketAxisLabel(p.bucket) : ""}</span>
              ))}
            </div>
          </div>
        </div>
      ) : (
        <div className="table-wrap chart-table">
          <table aria-label={tt("analytics.usagePerPeriod")} className="table">
            <thead>
              <tr>
                <th scope="col">{tt("reports.period")}</th>
                <th scope="col" className="col-num">{tt("analytics.requests")}</th>
                <th scope="col" className="col-num">{tt("analytics.failed")}</th>
                <th scope="col" className="col-num">{tt("analytics.tokensIn")}</th>
                <th scope="col" className="col-num">{tt("analytics.tokensOut")}</th>
                <th scope="col" className="col-num">{tt("analytics.knownCost")}</th>
                <th scope="col" className="col-num">{tt("analytics.unknownCost")}</th>
              </tr>
            </thead>
            <tbody>
              {points.map((p) => (
                <tr key={p.bucket} className={p.summary.requests === 0 ? "is-dim" : undefined}>
                  <td>{bucketAxisLabel(p.bucket)}</td>
                  <td className="col-num">{formatInt(p.summary.requests)}</td>
                  <td className="col-num">{formatInt(p.summary.failures)}</td>
                  <td className="col-num">{formatInt(p.summary.input_tokens)}</td>
                  <td className="col-num">{formatInt(p.summary.output_tokens)}</td>
                  <td className="col-num">{formatUsd(p.summary.known_cost_usd)}</td>
                  <td className="col-num">{p.summary.requests_with_unknown_cost}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </figure>
  );
}
