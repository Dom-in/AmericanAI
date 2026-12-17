import { BarChart3, Info } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorState, EmptyState, Metric, Page, Panel, Segmented, Skeleton } from "@/components/ui";
import type { UsageBreakdown, UsageSummary } from "@/lib/api";
import { formatCompact, formatInt, formatUsd, plural, share } from "@/lib/format";
import { useAccounts, useUsageBreakdown, useUsageSummary, useUsageTimeseries } from "@/lib/queries";
import { RANGES, bucketLabels, rangeStart, utcOffsetMinutes, type RangeId } from "@/lib/ranges";
import { fillBuckets } from "@/lib/chart";
import { UsageChart, type ChartMetric } from "./UsageChart";

const METRICS: readonly { value: ChartMetric; label: string }[] = [
  { value: "requests", label: "Requests" },
  { value: "tokens", label: "Tokens" },
  { value: "cost", label: "Known cost" },
];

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
      title="Analytics"
      description="Computed from the request log: one row per model request actually made. Costs are never estimated."
      actions={<Segmented label="Time range" value={rangeId} options={RANGES.map((r) => ({ value: r.id, label: r.label }))} onChange={setRangeId} />}
    >
      {error && <ErrorState error={error} title="Usage could not be loaded" onRetry={() => void summary.refetch()} />}

      <div className="metric-strip" aria-label={`Totals, ${range.label}`}>
        <Metric label="Requests" value={s ? formatInt(s.requests) : "…"} note={s ? (s.failures > 0 ? `${plural(s.failures, "failure")} (${Math.round(share(s.failures, s.requests) * 100)}%)` : "no failures") : undefined} tone={s && s.failures > 0 ? "danger" : undefined} />
        <Metric label="Input tokens" value={s ? formatCompact(s.input_tokens) : "…"} note="as reported by providers" />
        <Metric label="Output tokens" value={s ? formatCompact(s.output_tokens) : "…"} note="as reported by providers" />
        <Metric label="Known cost" value={s ? formatUsd(s.known_cost_usd) : "…"} note={s ? `across ${plural(s.requests - s.failures - s.requests_with_unknown_cost, "priced request")}` : undefined} />
        <Metric label="Requests with unknown cost" value={s ? formatInt(s.requests_with_unknown_cost) : "…"} note={s ? (s.requests_with_unknown_cost > 0 ? "not included in known cost" : "none: the known cost is complete") : undefined} tone={s && s.requests_with_unknown_cost > 0 ? "warn" : undefined} />
      </div>

      {s && s.requests_with_unknown_cost > 0 && (
        <p className="note note-warn">
          <Info size={13} aria-hidden />
          <span>
            {plural(s.requests_with_unknown_cost, "successful request")} used a model with no pricing on record, or the provider reported no token counts. Their cost is unknown, so the true total is higher than the known cost. Set prices on the model in AI Models to price future requests.
          </span>
        </p>
      )}

      <Panel title={`${METRICS.find((m) => m.value === metric)?.label} per ${range.bucket}`} actions={<Segmented label="Chart metric" value={metric} options={METRICS} onChange={setMetric} />}>
        {series.isPending ? (
          <Skeleton lines={4} />
        ) : empty ? (
          <EmptyState compact icon={BarChart3} title={`No requests in this range (${range.label.toLowerCase()})`}>
            <p>Usage appears here as soon as a model request is made, for example from the AI Workspace.</p>
          </EmptyState>
        ) : (
          <UsageChart points={points} metric={metric} />
        )}
      </Panel>

      <div className="analytics-grid">
        <BreakdownTable title="By account" keyLabel="Account" rows={byAccount.data} loading={byAccount.isPending} total={s} render={(key) => accountName(key) ?? <span title={key}>Removed account <span className="mono faint">{key.slice(0, 8)}</span></span>} />
        <BreakdownTable title="By model" keyLabel="Model" rows={byModel.data} loading={byModel.isPending} total={s} render={(key) => <span className="mono">{key}</span>} />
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
        <EmptyState compact title="No requests in this range" />
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>{keyLabel}</th>
                <th className="col-num">Requests</th>
                <th className="col-num">Failed</th>
                <th className="col-num">Tokens in / out</th>
                <th className="col-num">Known cost</th>
                <th className="col-num" title="Successful requests whose cost is unknown">
                  Unknown cost
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.key}>
                  <td>
                    <div className="cell-stack">
                      <span className="truncate selectable">{render(r.key)}</span>
                      <span className="share-bar" role="img" aria-label={`${Math.round(share(r.summary.requests, total?.requests ?? 0) * 100)}% of requests`}>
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
                  <td className={`col-num${r.summary.requests_with_unknown_cost > 0 ? " tone-warn" : ""}`}>{r.summary.requests_with_unknown_cost > 0 ? plural(r.summary.requests_with_unknown_cost, "request") : "none"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}
