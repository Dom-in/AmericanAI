import { BarChart3, Info } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { EmptyState, ErrorState, Page, Panel, Segmented, Skeleton, StatTile } from "@/components/ui";
import type { UsageBreakdown, UsageSummary } from "@/lib/api";
import { fillBuckets } from "@/lib/chart";
import { formatCompact, formatInt, share } from "@/lib/format";
import { localizeFields, t as tt } from "@/lib/i18n";
import { useAccounts, useUsageBreakdown, useUsageSummary, useUsageTimeseries } from "@/lib/queries";
import { RANGES, bucketLabels, rangeStart, utcOffsetMinutes, type RangeId } from "@/lib/ranges";
import { costView } from "./cost";
import { DeletedCompanies } from "./DeletedCompanies";
import { UsageChart, type ChartMetric } from "./UsageChart";
import "../records/records.css";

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
  const retry = () => {
    for (const q of [summary, series, byAccount, byModel]) if (q.error) void q.refetch();
  };

  return (
    <Page
      title={tt("analytics.title")}
      description={tt("records.usage.description")}
      actions={<Segmented label={tt("analytics.timeRange")} value={rangeId} options={RANGES.map((r) => ({ value: r.id, label: r.label }))} onChange={setRangeId} />}
    >
      {error && <ErrorState error={error} title={tt("analytics.loadFailed")} onRetry={retry} />}

      {s && s.requests === 0 ? (
        <div className="rec-empty">
          <EmptyState
            icon={BarChart3}
            title={tt("analytics.noRequestsRange", { range: range.label.toLowerCase() })}
            actions={
              <Link to="/chat" className="btn btn-primary">
                <span>{tt("records.activity.startChat")}</span>
              </Link>
            }
          >
            <p>{tt("records.usage.emptyBody")}</p>
          </EmptyState>
        </div>
      ) : (
        <>
          <Totals summary={s} pending={summary.isPending} label={tt("analytics.totals", { range: range.label })} />
          <Panel
            className="rec-panel"
            title={tt(range.bucket === "hour" ? "analytics.perHour" : "analytics.perDay", { metric: METRICS.find((m) => m.value === metric)?.label ?? "" })}
            actions={<Segmented label={tt("analytics.chartMetric")} value={metric} options={METRICS} onChange={setMetric} />}
          >
            {series.isPending ? <Skeleton lines={4} /> : series.error ? <p className="muted">{tt("analytics.loadFailed")}</p> : <UsageChart points={points} metric={metric} />}
          </Panel>
          <div className="rec-columns">
            <BreakdownTable
              title={tt("analytics.byAccount")}
              keyLabel={tt("accounts.col.account")}
              rows={byAccount.data}
              loading={byAccount.isPending}
              total={s}
              render={(key) =>
                accountName(key) ?? (
                  <span title={key}>
                    {tt("analytics.removedAccount")} <span className="mono faint">{key.slice(0, 8)}</span>
                  </span>
                )
              }
            />
            <BreakdownTable title={tt("analytics.byModel")} keyLabel={tt("local.model")} rows={byModel.data} loading={byModel.isPending} total={s} render={(key) => key} />
          </div>
        </>
      )}
      <DeletedCompanies />
    </Page>
  );
}

/** Three figures that answer "how much, at what cost". An unknown price is said, never counted as $0. */
function Totals({ summary: s, pending, label }: { summary: UsageSummary | undefined; pending: boolean; label: string }) {
  // Without figures (the error above explains why) the tiles say "not recorded" instead of loading for ever.
  const waiting = pending ? "…" : null;
  const cost = s ? costView(s) : null;
  return (
    <>
      <section className="stat-grid" aria-label={label}>
        <StatTile label={tt("records.usage.requests")} value={s ? formatInt(s.requests) : waiting} note={s ? (s.failures > 0 ? <span className="tone-danger">{tt("analytics.nFailures", { count: s.failures })}</span> : tt("analytics.noFailures")) : undefined} />
        <StatTile label={tt("records.usage.cost")} value={cost ? cost.text : waiting} note={cost?.note ?? (s ? tt("records.usage.costComplete") : undefined)} />
        <StatTile label={tt("records.usage.tokens")} value={s ? tt("records.usage.tokensInOut", { input: formatCompact(s.input_tokens), output: formatCompact(s.output_tokens) }) : waiting} note={tt("records.usage.tokensNote")} />
      </section>
      {s && s.requests_with_unknown_cost > 0 && (
        <p className="note note-warn">
          <Info size={13} aria-hidden />
          <span>
            {tt("records.usage.unknownNote")} <Link to="/models">{tt("records.usage.setPrices")}</Link>
          </span>
        </p>
      )}
    </>
  );
}

interface BreakdownProps {
  title: string;
  keyLabel: string;
  rows: UsageBreakdown[] | undefined;
  loading: boolean;
  total: UsageSummary | undefined;
  render: (key: string) => ReactNode;
}

function BreakdownTable({ title, keyLabel, rows, loading, total, render }: BreakdownProps) {
  if (loading) return <Skeleton />;
  if (!rows || rows.length === 0) return null;
  return (
    <section className="rec-day">
      <h2 className="rec-day-title">{title}</h2>
      <div className="rec-table">
        <table aria-label={title} className="table">
          <thead>
            <tr>
              <th scope="col">{keyLabel}</th>
              <th scope="col" className="col-num">
                {tt("analytics.requests")}
              </th>
              <th scope="col" className="col-num">
                {tt("analytics.tokensInOut")}
              </th>
              <th scope="col" className="col-num">
                {tt("records.usage.cost")}
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => {
              const part = share(r.summary.requests, total?.requests ?? 0) * 100;
              const cost = costView(r.summary);
              return (
                <tr key={r.key}>
                  <td>
                    <div className="cell-stack">
                      <span className="selectable rec-title">{render(r.key)}</span>
                      <span className="share-bar" role="img" aria-label={tt("analytics.shareOfRequests", { pct: Math.round(part) })}>
                        <span style={{ width: `${part}%` }} />
                      </span>
                    </div>
                  </td>
                  <td className="col-num">
                    <div className="cell-stack">
                      <span>{formatInt(r.summary.requests)}</span>
                      {r.summary.failures > 0 && <small className="tone-danger">{tt("analytics.nFailed", { count: r.summary.failures })}</small>}
                    </div>
                  </td>
                  <td className="col-num">
                    {formatCompact(r.summary.input_tokens)} / {formatCompact(r.summary.output_tokens)}
                  </td>
                  <td className="col-num">
                    <div className="cell-stack">
                      <span>{cost.text}</span>
                      {cost.note && <small title={cost.note}>{tt("records.usage.nUnpriced", { count: r.summary.requests_with_unknown_cost })}</small>}
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
