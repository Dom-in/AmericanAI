/**
 * Token use: where tokens go, per company, employee, model and provider.
 * Shows only what the adapter returns; see README.md for wiring.
 */
import { BarChart3, Lightbulb } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Badge, EmptyState, ErrorState, Metric, Page, Panel, Segmented, Skeleton } from "@/components/ui";
import { formatNumber, plural, useT, type TFunction } from "@/lib/i18n";
import { RANGES, rangeStart, type RangeId } from "@/lib/ranges";
import { barWidth, buildSuggestions, formatCompact, formatUsd, cacheHitRate, cacheText, costTotalNote, costView, groupsFor, percent, providersWithoutCacheReports, reportedNote, savingsTotals, thinkingShare, thinkingText, totalTokens } from "./logic";
import type { CompanyRef, GroupBy, SavingsReport, TokenConsumer, TokenCounts, TokenGroup, TokenUsageApi, TokenUsageReport, UsageQuery } from "./types";
import "./token-usage.css";

const GROUP_KEYS: readonly GroupBy[] = ["company", "employee", "model", "provider"];
const groupOptions = (t: TFunction) => GROUP_KEYS.map((value) => ({ value, label: t(`tokenUsage.${value}`) }));
const RANGE_KEY: Record<RangeId, string> = { today: "tokenUsage.rangeToday", "7d": "tokenUsage.range7d", "30d": "tokenUsage.range30d", "90d": "tokenUsage.range90d" };
const formatInt = (n: number) => formatNumber(Math.round(n));

type Load<T> = { state: "loading" } | { state: "error"; error: unknown } | { state: "ready"; data: T };

export interface TokenUsageProps {
  api: TokenUsageApi;
  /** Preselects a company; `null` or absent for all companies. */
  initialCompanyId?: string | null;
  /** For tests; defaults to the current time. */
  now?: Date;
}

/** Loads through the adapter, then renders `TokenUsageBody`. */
export function TokenUsage({ api, initialCompanyId = null, now }: TokenUsageProps) {
  const t = useT();
  const [rangeId, setRangeId] = useState<RangeId>("7d");
  const [companyId, setCompanyId] = useState<string | null>(initialCompanyId);
  const [companies, setCompanies] = useState<CompanyRef[]>([]);
  const [usage, setUsage] = useState<Load<TokenUsageReport>>({ state: "loading" });
  const [savings, setSavings] = useState<Load<SavingsReport | null>>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  const range = RANGES.find((r) => r.id === rangeId) ?? RANGES[1]!;
  // Fixed at mount so the query (and its period start) stays stable between renders.
  const [nowMs] = useState(() => (now ?? new Date()).getTime());

  useEffect(() => {
    let live = true;
    api.listCompanies().then(
      (list) => live && setCompanies(list),
      () => live && setCompanies([]),
    );
    return () => {
      live = false;
    };
  }, [api]);

  useEffect(() => {
    let live = true;
    const query: UsageQuery = { since: rangeStart(range.days, new Date(nowMs)), until: null, company_id: companyId };
    setUsage({ state: "loading" });
    setSavings({ state: "loading" });
    api.getUsage(query).then(
      (data) => live && setUsage({ state: "ready", data }),
      (error: unknown) => live && setUsage({ state: "error", error }),
    );
    api.getSavings(query).then(
      (data) => live && setSavings({ state: "ready", data }),
      (error: unknown) => live && setSavings({ state: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [api, range.days, companyId, attempt, nowMs]);

  const retry = useCallback(() => setAttempt((n) => n + 1), []);

  const actions = (
    <div className="tu-actions">
      <label className="tu-company">
        <span className="tu-muted">{t("tokenUsage.company")}</span>
        <select className="select" value={companyId ?? ""} onChange={(e) => setCompanyId(e.target.value || null)}>
          <option value="">{t("tokenUsage.allCompanies")}</option>
          {companies.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      </label>
      <Segmented label={t("tokenUsage.period")} value={rangeId} options={RANGES.map((r) => ({ value: r.id, label: t(RANGE_KEY[r.id]) }))} onChange={setRangeId} />
    </div>
  );

  return (
    <Page title={t("tokenUsage.title")} description={t("tokenUsage.description")} actions={actions} wide>
      {usage.state === "loading" ? (
        <Skeleton lines={6} />
      ) : usage.state === "error" ? (
        <ErrorState error={usage.error} title={t("tokenUsage.loadError")} onRetry={retry} />
      ) : (
        <TokenUsageBody report={usage.data} savings={savings.state === "ready" ? savings.data : undefined} savingsError={savings.state === "error" ? savings.error : undefined} periodLabel={t(RANGE_KEY[range.id])} allCompanies={companyId == null} onRetrySavings={retry} />
      )}
    </Page>
  );
}

export interface TokenUsageBodyProps {
  report: TokenUsageReport;
  /** `undefined` while loading, `null` when there is no report yet. */
  savings: SavingsReport | null | undefined;
  savingsError?: unknown;
  periodLabel: string;
  /** Whether the company grouping is useful (it is not when one company is chosen). */
  allCompanies?: boolean;
  initialGroupBy?: GroupBy;
  onRetrySavings?: () => void;
}

/** The screen once usage is in. */
export function TokenUsageBody({ report, savings, savingsError, periodLabel, allCompanies = true, initialGroupBy, onRetrySavings }: TokenUsageBodyProps) {
  const t = useT();
  const [groupBy, setGroupBy] = useState<GroupBy>(initialGroupBy ?? (allCompanies ? "company" : "employee"));
  const totals = report.totals;

  if (totals.requests === 0) {
    return (
      <EmptyState icon={BarChart3} title={t("tokenUsage.emptyTitle", { period: periodLabel.toLowerCase() })}>
        <p>{t("tokenUsage.emptyBody")}</p>
      </EmptyState>
    );
  }

  const options = allCompanies ? groupOptions(t) : groupOptions(t).filter((g) => g.value !== "company");
  const effectiveGroup = !allCompanies && groupBy === "company" ? "employee" : groupBy;

  return (
    <div className="tu">
      <Totals totals={totals} periodLabel={periodLabel} />
      <Suggestions report={report} />
      <Panel title={t("tokenUsage.breakdown")} actions={<Segmented label={t("tokenUsage.groupBy")} value={effectiveGroup} options={options} onChange={setGroupBy} />} flush>
        <GroupTable groups={groupsFor(report, effectiveGroup)} by={effectiveGroup} total={totalTokens(totals)} />
      </Panel>
      <Panel title={t("tokenUsage.topConsumers")} flush>
        <ConsumerTable consumers={report.top_consumers} />
      </Panel>
      <Savings savings={savings} error={savingsError} onRetry={onRetrySavings} />
    </div>
  );
}

function Totals({ totals: c, periodLabel }: { totals: TokenCounts; periodLabel: string }) {
  const t = useT();
  const rate = cacheHitRate(c);
  const think = thinkingShare(c);
  const cost = costView(c);
  const costNote = costTotalNote(c);
  const notReported = t("tokenUsage.notReported");
  return (
    <>
      <div className="metric-strip" aria-label={t("tokenUsage.totalsLabel", { period: periodLabel })}>
        <Metric label={t("tokenUsage.inputTokens")} value={formatCompact(c.input_tokens)} note={plural("tokenUsage.requests", c.requests)} />
        <Metric label={t("tokenUsage.cachedInput")} value={c.cache ? formatCompact(c.cache.cached_input_tokens) : notReported} note={rate != null ? [t("tokenUsage.cacheHitRate", { rate: percent(rate) }), reportedNote(c.cache?.requests_reported, c.requests)].filter(Boolean).join(", ") : t("tokenUsage.noCacheReports")} />
        <Metric label={t("tokenUsage.outputTokens")} value={formatCompact(c.output_tokens)} note={t("tokenUsage.thinkingIncluded")} />
        <Metric label={t("tokenUsage.thinkingTokens")} value={c.thinking ? formatCompact(c.thinking.thinking_tokens) : notReported} note={think != null ? [t("tokenUsage.ofOutput", { share: percent(think) }), reportedNote(c.thinking?.requests_reported, c.requests)].filter(Boolean).join(", ") : t("tokenUsage.noThinkingReports")} />
        <Metric label={t("tokenUsage.knownCost")} value={cost.text} note={costNote ? t("tokenUsage.somePricesUnknown") : t("tokenUsage.everyRequestPriced")} tone={costNote ? "warn" : undefined} />
      </div>
      {costNote && <p className="tu-note">{costNote}</p>}
    </>
  );
}

function Suggestions({ report }: { report: TokenUsageReport }) {
  const t = useT();
  const list = buildSuggestions(report);
  const silent = providersWithoutCacheReports(report);
  return (
    <Panel title={t("tokenUsage.suggestions")}>
      {list.length === 0 ? (
        <p className="tu-muted">{t("tokenUsage.noSuggestions")}</p>
      ) : (
        <ul className="tu-suggestions">
          {list.map((s) => (
            <li key={s.id} className="tu-suggestion">
              <Lightbulb size={15} aria-hidden className="tu-suggestion-icon" />
              <div>
                <strong>{s.title}</strong>
                <p>{s.detail}</p>
              </div>
            </li>
          ))}
        </ul>
      )}
      {silent.length > 0 && <p className="tu-note">{t("tokenUsage.cacheNotReportedBy", { names: silent.map((g) => g.label).join(", ") })}</p>}
    </Panel>
  );
}

const TABLE_LABEL: Record<GroupBy, string> = { company: "tokenUsage.tableByCompany", employee: "tokenUsage.tableByEmployee", model: "tokenUsage.tableByModel", provider: "tokenUsage.tableByProvider" };

function GroupTable({ groups, by, total }: { groups: TokenGroup[]; by: GroupBy; total: number }) {
  const t = useT();
  if (groups.length === 0) return <EmptyState compact title={t("tokenUsage.noRequests")} />;
  const max = Math.max(...groups.map((g) => totalTokens(g.counts)), 0);
  return (
    <div className="table-wrap">
      <table aria-label={t(TABLE_LABEL[by])} className="table tu-table">
        <thead>
          <tr>
            <th scope="col">{t(`tokenUsage.${by}`)}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colRequests")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colInput")}</th>
            <th scope="col" className="col-num" title={t("tokenUsage.colCachedInputHint")}>{t("tokenUsage.cachedInput")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colOutput")}</th>
            <th scope="col" className="col-num" title={t("tokenUsage.colThinkingHint")}>{t("tokenUsage.colThinking")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colCost")}</th>
          </tr>
        </thead>
        <tbody>
          {groups.map((g) => {
            const c = g.counts;
            const cost = costView(c);
            const tokens = totalTokens(c);
            return (
              <tr key={g.key || "none"}>
                <td>
                  <div className="cell-stack">
                    <span className={by === "model" ? "truncate selectable mono" : "truncate selectable"}>{g.key === "" && by === "employee" ? t("tokenUsage.noEmployee") : g.label}</span>
                    <span className="share-bar" role="img" aria-label={t("tokenUsage.shareOfAll", { share: percent(total > 0 ? tokens / total : 0) })}>
                      <span style={{ width: barWidth(tokens, max) }} />
                    </span>
                  </div>
                </td>
                <td className="col-num">{formatInt(c.requests)}</td>
                <td className="col-num">{formatCompact(c.input_tokens)}</td>
                <td className={`col-num${c.cache ? "" : " tu-faint"}`}>{cacheText(c)}</td>
                <td className="col-num">{formatCompact(c.output_tokens)}</td>
                <td className={`col-num${c.thinking ? "" : " tu-faint"}`}>{thinkingText(c)}</td>
                <td className={`col-num${cost.unknown ? " tone-warn" : ""}`}>
                  {cost.text}
                  {cost.note && <div className="tu-faint">{cost.note}</div>}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function toolText(t: TFunction, c: TokenConsumer): string {
  if (c.largest_tool_output_tokens == null) return t("tokenUsage.notMeasured");
  return `${formatCompact(c.largest_tool_output_tokens)}${c.largest_tool_name ? ` (${c.largest_tool_name})` : ""}`;
}

function ConsumerTable({ consumers }: { consumers: readonly TokenConsumer[] }) {
  const t = useT();
  if (consumers.length === 0) return <EmptyState compact title={t("tokenUsage.noConsumers")} />;
  const max = Math.max(...consumers.map((c) => totalTokens(c.counts)), 0);
  return (
    <div className="table-wrap">
      <table aria-label={t("tokenUsage.consumersLabel")} className="table tu-table">
        <thead>
          <tr>
            <th scope="col">{t("tokenUsage.colRunOrTask")}</th>
            <th scope="col">{t("tokenUsage.employee")}</th>
            <th scope="col">{t("tokenUsage.model")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colTokens")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.cachedInput")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colThinking")}</th>
            <th scope="col" className="col-num" title={t("tokenUsage.colLargestToolHint")}>{t("tokenUsage.colLargestTool")}</th>
            <th scope="col" className="col-num">{t("tokenUsage.colCost")}</th>
          </tr>
        </thead>
        <tbody>
          {consumers.map((c) => {
            const cost = costView(c.counts);
            const tokens = totalTokens(c.counts);
            return (
              <tr key={`${c.kind}:${c.id}`}>
                <td>
                  <div className="cell-stack">
                    <span className="truncate selectable">
                      <span className="tu-kind">{c.kind === "run" ? t("tokenUsage.kindRun") : t("tokenUsage.kindTask")}</span> {c.label}
                    </span>
                    <span className="share-bar" role="img" aria-label={t("tokenUsage.tokensCount", { tokens: formatCompact(tokens) })}>
                      <span style={{ width: barWidth(tokens, max) }} />
                    </span>
                  </div>
                </td>
                <td className="truncate">{c.employee_label ?? <span className="tu-faint">{t("tokenUsage.none")}</span>}</td>
                <td className="truncate mono">{c.model_id ?? <span className="tu-faint">{t("tokenUsage.mixed")}</span>}</td>
                <td className="col-num">
                  {formatCompact(tokens)}
                  <div className="tu-faint">
                    {t("tokenUsage.inOut", { input: formatCompact(c.counts.input_tokens), output: formatCompact(c.counts.output_tokens) })}
                  </div>
                </td>
                <td className={`col-num${c.counts.cache ? "" : " tu-faint"}`}>{cacheText(c.counts)}</td>
                <td className={`col-num${c.counts.thinking ? "" : " tu-faint"}`}>{thinkingText(c.counts)}</td>
                <td className={`col-num${c.largest_tool_output_tokens == null ? " tu-faint" : ""}`}>{toolText(t, c)}</td>
                <td className={`col-num${cost.unknown ? " tone-warn" : ""}`}>
                  {cost.text}
                  {cost.note && <div className="tu-faint">{cost.note}</div>}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function Savings({ savings, error, onRetry }: { savings: SavingsReport | null | undefined; error?: unknown; onRetry?: () => void }) {
  const t = useT();
  const title = (
    <span className="tu-title">
      {t("tokenUsage.savingsTitle")} <Badge tone="warn">{t("tokenUsage.estimate")}</Badge>
    </span>
  );
  if (error !== undefined) {
    return (
      <Panel title={title}>
        <ErrorState compact error={error} title={t("tokenUsage.savingsError")} onRetry={onRetry} />
      </Panel>
    );
  }
  if (savings === undefined) {
    return (
      <Panel title={title}>
        <Skeleton lines={2} />
      </Panel>
    );
  }
  if (savings === null || savings.techniques.length === 0) {
    return (
      <Panel title={title}>
        <p className="tu-muted">{t("tokenUsage.noSavings")}</p>
      </Panel>
    );
  }
  const totals = savingsTotals(savings);
  const techniques = [...savings.techniques].sort((a, b) => b.estimated_tokens_saved - a.estimated_tokens_saved);
  const max = Math.max(...techniques.map((x) => x.estimated_tokens_saved), 0);
  return (
    <Panel title={title} flush>
      <p className="tu-note tu-pad">
        {totals.usd != null ? t("tokenUsage.savingsSummaryUsd", { tokens: formatCompact(totals.tokens), usd: formatUsd(totals.usd) }) : t("tokenUsage.savingsSummary", { tokens: formatCompact(totals.tokens) })}
        {totals.usdMissing > 0 && ` ${plural("tokenUsage.savingsUsdMissing", totals.usdMissing)}`}
      </p>
      <div className="table-wrap">
        <table aria-label={t("tokenUsage.savingsLabel")} className="table tu-table">
          <thead>
            <tr>
              <th scope="col">{t("tokenUsage.colTechnique")}</th>
              <th scope="col" className="col-num">{t("tokenUsage.colApplied")}</th>
              <th scope="col" className="col-num">{t("tokenUsage.colTokensSaved")}</th>
              <th scope="col" className="col-num">{t("tokenUsage.colSaved")}</th>
              <th scope="col">{t("tokenUsage.colMethod")}</th>
            </tr>
          </thead>
          <tbody>
            {techniques.map((x) => (
              <tr key={x.technique}>
                <td>
                  <div className="cell-stack">
                    <span className="truncate">{x.label}</span>
                    <span className="share-bar" role="img" aria-label={t("tokenUsage.tokensEstimate", { tokens: formatCompact(x.estimated_tokens_saved) })}>
                      <span style={{ width: barWidth(x.estimated_tokens_saved, max) }} />
                    </span>
                  </div>
                </td>
                <td className="col-num">{formatInt(x.applied)}</td>
                <td className="col-num">~{formatCompact(x.estimated_tokens_saved)}</td>
                <td className={`col-num${x.estimated_usd_saved == null ? " tu-faint" : ""}`}>{x.estimated_usd_saved == null ? t("tokenUsage.priceUnknown") : `~${formatUsd(x.estimated_usd_saved)}`}</td>
                <td className="tu-faint">{x.method}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Panel>
  );
}
