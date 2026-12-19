import { BarChart3, Info } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorState, EmptyState, Metric, Page, Panel, Segmented, Skeleton } from "@/components/ui";
import type { UsageBreakdown, UsageSummary } from "@/lib/api";
import { formatCompact, formatInt, formatUsd, share } from "@/lib/format";
import { useAccounts, useUsageBreakdown, useUsageSummary, useUsageTimeseries } from "@/lib/queries";
import { RANGES, bucketLabels, rangeStart, utcOffsetMinutes, type RangeId } from "@/lib/ranges";
import { fillBuckets } from "@/lib/chart";
import { UsageChart, type ChartMetric } from "./UsageChart";
import { t as tt, localizeFields } from "@/lib/i18n";

const METRICS: readonly { value: ChartMetric; label: string }[] = [
  { value: "requests", label: "Requests" },
  { value: "tokens", label: "Tokens" },
  { value: "cost", label: "Known cost" },
];
for (const m of METRICS) localizeFields(m, `analytics.metric.${m.value}`, ["label"]);

export function AnalyticsPage() {
  const [rangeId, setRangeId] = useState<RangeId>("7d");
  const [metric, setMetric] = useState<ChartMetric>("requests");
  const range = RANGES.find((r) => r.id === rangeId) ?? RANGES[1]!;
  const since = useMemo(() => rangeStart(range.days), [range.days]);
  const summary = useUsageSummary(since);
  const series = useUsageTimeseries(since, range.bucket, utcOffsetMinutes());
  const byAccount = useUsageBreakdown(since, "account");
  const byModel = useUsageBreakdown(since, "model");
  const accounts = useAccounts();

  const points = useMemo(() => fillBuckets(bucketLabels(range), series.data ?? []), [range, series.data]);
  const accountName = (id: string) => accounts.data?.find((a) => a.id === id)?.display_name ?? null;
  const s = summary.data;
  const error = summary.error ?? series.error ?? byAccount.error ?? byModel.error;
  const empty = s !== undefined && s.requests === 0;

  return (
    <Page
      title={tt("analytics.title")}
      description={tt("analytics.description")}
      actions={<Segmented label={tt("analytics.timeRange")} value={rangeId} options={RANGES.map((r) => ({ value: r.id, label: r.label }))} onChange={setRangeId} />}
    >
      {error && <ErrorState error={error} title={tt("analytics.loadFailed")} onRetry={() => void summary.refetch()} />}

      <div className="metric-strip" aria-label={tt("analytics.totals", { range: range.label })}>
        <Metric label={tt("analytics.requests")} value={s ? formatInt(s.requests) : "…"} note={s ? (s.failures > 0 ? `${tt("analytics.nFailures", { count: s.failures })} (${Math.round(share(s.failures, s.requests) * 100)}%)` : tt("analytics.noFailures")) : undefined} tone={s && s.failures > 0 ? "danger" : undefined} />
        <Metric label={tt("analytics.inputTokens")} value={s ? formatCompact(s.input_tokens) : "…"} note={tt("analytics.asReported")} />
        <Metric label={tt("analytics.outputTokens")} value={s ? formatCompact(s.output_tokens) : "…"} note={tt("analytics.asReported")} />
        <Metric label={tt("analytics.knownCost")} value={s ? formatUsd(s.known_cost_usd) : "…"} note={s ? tt("analytics.acrossPriced", { count: s.requests - s.failures - s.requests_with_unknown_cost }) : undefined} />
        <Metric label={tt("analytics.unknownCostRequests")} value={s ? formatInt(s.requests_with_unknown_cost) : "…"} note={s ? (s.requests_with_unknown_cost > 0 ? tt("analytics.notIncluded") : tt("analytics.costComplete")) : undefined} tone={s && s.requests_with_unknown_cost > 0 ? "warn" : undefined} />
      </div>

      {s && s.requests_with_unknown_cost > 0 && (
        <p className="note note-warn">
          <Info size={13} aria-hidden />
          <span>
            {tt("analytics.unknownCostNote", { count: s.requests_with_unknown_cost })}
          </span>
        </p>
      )}

      <Panel title={tt(range.bucket === "hour" ? "analytics.perHour" : "analytics.perDay", { metric: METRICS.find((m) => m.value === metric)?.label ?? "" })} actions={<Segmented label={tt("analytics.chartMetric")} value={metric} options={METRICS} onChange={setMetric} />}>
        {series.isPending ? (
          <Skeleton lines={4} />
        ) : empty ? (
          <EmptyState compact icon={BarChart3} title={tt("analytics.noRequestsRange", { range: range.label.toLowerCase() })}>
            <p>{tt("analytics.noRequestsBody")}</p>
          </EmptyState>
        ) : (
          <UsageChart points={points} metric={metric} />
        )}
      </Panel>

      <div className="analytics-grid">
        <BreakdownTable title={tt("analytics.byAccount")} keyLabel={tt("accounts.col.account")} rows={byAccount.data} loading={byAccount.isPending} total={s} render={(key) => accountName(key) ?? <span title={key}>{tt("analytics.removedAccount")} <span className="mono faint">{key.slice(0, 8)}</span></span>} />
        <BreakdownTable title={tt("analytics.byModel")} keyLabel={tt("local.model")} rows={byModel.data} loading={byModel.isPending} total={s} render={(key) => <span className="mono">{key}</span>} />
      </div>
    </Page>
  );
}

interface BreakdownProps {
  title: string;
  keyLabel: string;
  rows: UsageBreakdown[] | undefined;
  loading: boolean;
  total: UsageSummary | undefined;
  render: (key: string) => React.ReactNode;
}

function BreakdownTable({ title, keyLabel, rows, loading, total, render }: BreakdownProps) {
  return (
    <Panel title={title} flush>
      {loading ? (
        <Skeleton />
      ) : !rows || rows.length === 0 ? (
        <EmptyState compact title={tt("analytics.noRequests")} />
      ) : (
        <div className="table-wrap">
          <table aria-label={title} className="table">
            <thead>
              <tr>
                <th scope="col">{keyLabel}</th>
                <th scope="col" className="col-num">{tt("analytics.requests")}</th>
                <th scope="col" className="col-num">{tt("analytics.failed")}</th>
                <th scope="col" className="col-num">{tt("analytics.tokensInOut")}</th>
                <th scope="col" className="col-num">{tt("analytics.knownCost")}</th>
                <th scope="col" className="col-num" title={tt("analytics.unknownCostHint")}>
                  {tt("analytics.unknownCost")}
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.key}>
                  <td>
                    <div className="cell-stack">
                      <span className="truncate selectable">{render(r.key)}</span>
                      <span className="share-bar" role="img" aria-label={tt("analytics.shareOfRequests", { pct: Math.round(share(r.summary.requests, total?.requests ?? 0) * 100) })}>
                        <span style={{ width: `${share(r.summary.requests, total?.requests ?? 0) * 100}%` }} />
                      </span>
                    </div>
                  </td>
                  <td className="col-num">{formatInt(r.summary.requests)}</td>
                  <td className={`col-num${r.summary.failures > 0 ? " tone-danger" : ""}`}>{formatInt(r.summary.failures)}</td>
                  <td className="col-num">
                    {formatCompact(r.summary.input_tokens)} / {formatCompact(r.summary.output_tokens)}
                  </td>
                  <td className="col-num">{formatUsd(r.summary.known_cost_usd)}</td>
                  <td className={`col-num${r.summary.requests_with_unknown_cost > 0 ? " tone-warn" : ""}`}>{r.summary.requests_with_unknown_cost > 0 ? tt("analytics.nRequests", { count: r.summary.requests_with_unknown_cost }) : tt("reviews.noneLower")}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}
