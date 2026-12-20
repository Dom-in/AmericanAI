import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Cpu } from "lucide-react";
import { useMemo } from "react";
import { Link } from "react-router";
import { HealthDetail, HealthStatusMark } from "@/components/domain";
import { Disclosure } from "@/components/Disclosure";
import { Badge, EmptyState, ErrorState, Metric, Page, Skeleton } from "@/components/ui";
import { api, type AccountPatch, type UsageSummary } from "@/lib/api";
import type { AccountResource, LimitBar } from "@/lib/api-resources";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatClock, formatDateTime, formatInt, formatRelative, formatTokens, formatUntil, formatUsd, humanize } from "@/lib/format";
import { useResourcesOverview } from "@/lib/queries";
import { ACCESS_COPY, LIMIT_SOURCE_LABEL, aheadOfPace, limitTone, remainingShare } from "@/lib/resources";
import { rich } from "@/components/RichText";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { FallbackEditor } from "./FallbackEditor";
import "@/styles/resources.css";

/** The caller's offset east of UTC, so "today" is the owner's day. */
const OFFSET_MINUTES = -new Date().getTimezoneOffset();

export function ResourcesPage() {
  const overview = useResourcesOverview(OFFSET_MINUTES);
  const data = overview.data;

  const totals = useMemo(() => {
    const list = data?.accounts ?? [];
    const now = Date.now();
    return {
      accounts: list.length,
      usable: list.filter((a) => a.account.enabled && !a.cooldown && !a.limits.some((l) => l.reached)).length,
      cooling: list.filter((a) => a.cooldown && new Date(a.cooldown.until).getTime() > now).length,
      runs: list.reduce((n, a) => n + a.in_use.length, 0),
      cost: list.reduce((n, a) => n + a.today.known_cost_usd, 0),
      unknown: list.reduce((n, a) => n + a.today.requests_with_unknown_cost, 0),
    };
  }, [data]);

  return (
    <Page
      title={t("resources.title")}
      wide
      description={t("aiResources.description")}
    >
      {overview.error && <ErrorState error={overview.error} title={t("resources.loadFailed")} onRetry={() => void overview.refetch()} />}
      {overview.isPending ? (
        <section className="panel">
          <Skeleton lines={6} />
        </section>
      ) : data && data.accounts.length === 0 ? (
        <section className="panel">
          <EmptyState
            icon={Cpu}
            title={t("aiResources.emptyTitle")}
            actions={
              <Link to="/accounts?add=1" className="btn btn-primary">
                <span>{t("aiResources.connect")}</span>
              </Link>
            }
          >
            <p>{t("aiResources.emptyBody")}</p>
          </EmptyState>
        </section>
      ) : data ? (
        <>
          <div className="metric-strip">
            <Metric label={t("resources.accounts")} value={formatInt(totals.accounts)} note={t("resources.usableNow", { count: totals.usable })} />
            <Metric label={t("resources.coolingDown")} value={formatInt(totals.cooling)} tone={totals.cooling > 0 ? "warn" : undefined} />
            <Metric label={t("resources.runsOnModel")} value={formatInt(totals.runs)} />
            <Metric label={t("resources.knownCostToday")} value={formatUsd(totals.cost)} note={totals.unknown > 0 ? t("resources.plusUnknown", { count: totals.unknown }) : t("resources.noUnknown")} />
          </div>

          <div className="resources-list">
            {data.accounts.map((a) => (
              <AccountCard key={a.account.id} resource={a} />
            ))}
          </div>

          <FallbackEditor accounts={data.accounts} saved={data.fallback_order} />

          <Disclosure inline title={t("aiResources.howCounted")}>
            <div className="resources-foot">
              <p>{t("aiResources.limitNote")}</p>
              <p>{t("resources.foot", { dayStart: formatDateTime(data.day_start), monthStart: formatDateTime(data.month_start) })}</p>
            </div>
          </Disclosure>
        </>
      ) : null}
    </Page>
  );
}

function AccountCard({ resource: r }: { resource: AccountResource }) {
  const client = useQueryClient();
  const access = ACCESS_COPY[r.access];
  const update = useMutation({
    mutationFn: (patch: AccountPatch) => api.accountUpdate(r.account.id, patch),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.resources });
      void client.invalidateQueries({ queryKey: queryKeys.accounts });
    },
    onError: (e) => toast("error", t("resources.defaultModelFailed"), e.message),
  });
  const usable = r.models.filter((m) => m.available || m.model_id === r.account.default_model);

  return (
    <article className="panel resource-card" aria-label={r.account.display_name}>
      <header className="resource-head">
        <div className="resource-title">
          <strong className="truncate">{r.account.display_name}</strong>
          <span className="muted">{r.provider_name}</span>
          <Badge tone={r.access === "demo" ? "warn" : r.access === "local_server" ? "accent" : "neutral"} title={access.note}>
            {access.label}
          </Badge>
        </div>
        <HealthStatusMark account={r.account} />
      </header>

      <div className="resource-health">
        {r.cooldown ? (
          <p className="resource-cooldown">
            <Badge tone="warn">{t("resources.coolingDown")}</Badge>
            <span>
              {t("resources.notUsedUntil", { clock: formatClock(r.cooldown.until), until: formatUntil(r.cooldown.until) })} <strong>{failureCopy(r.cooldown.reason_kind).title}</strong>
              {r.cooldown.reason && <span className="muted selectable"> · {r.cooldown.reason}</span>}
            </span>
          </p>
        ) : (
          <HealthDetail health={r.account.health} />
        )}
        <p className="muted">
          {r.today.requests === 0 ? t("aiResources.notUsedToday") : [plural("aiResources.requestsToday", r.today.requests) + (r.today.failures > 0 ? ` ${t("resources.failedCount", { count: formatInt(r.today.failures) })}` : ""), t("resources.known", { amount: formatUsd(r.today.known_cost_usd) })].join(" · ")}
          {r.today.requests_with_unknown_cost > 0 && ` ${t("resources.plusUnknownShort", { count: r.today.requests_with_unknown_cost })}`}
        </p>
      </div>

      {r.limits.length > 0 && (
        <section className="resource-section" aria-label={t("resources.limits")}>
          <h3>{t("resources.limits")}</h3>
          {r.limits.map((l) => (
            <LimitRow key={l.source} bar={l} />
          ))}
        </section>
      )}

      {r.in_use.length > 0 && (
        <section className="resource-section" aria-label={t("resources.inUseNow")}>
          <h3>{t("resources.inUseNow")}</h3>
          <ul className="resource-uses">
            {r.in_use.map((u) => (
              <li key={u.run_id}>
                <Link to={`/agents/${u.run_id}`}>{u.employee_name}</Link>
                <span className="muted truncate">{u.task_title ?? t("resources.noTask")}</span>
                <span className="mono faint">{u.model_id}</span>
                <span className="faint">{u.executing ? t("resources.working") : humanize(u.status).toLowerCase()}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="resource-section resource-default" aria-label={t("resources.defaultModel")}>
        <label className="field-label" htmlFor={`default-${r.account.id}`}>
          {t("resources.defaultModel")}
        </label>
        <select
          id={`default-${r.account.id}`}
          className="select"
          value={r.account.default_model ?? ""}
          disabled={update.isPending || usable.length === 0}
          onChange={(e) => {
            const value = e.target.value;
            update.mutate({ default_model: value === "" ? null : value });
          }}
        >
          <option value="">{t("resources.auto")}</option>
          {usable.map((m) => (
            <option key={m.model_id} value={m.model_id}>
              {m.display_name && m.display_name !== m.model_id ? `${m.display_name} (${m.model_id})` : m.model_id}
              {!m.available ? ` ${t("resources.noLongerListed")}` : m.disabled ? ` ${t("resources.excluded")}` : ""}
            </option>
          ))}
        </select>
        {usable.length === 0 && <p className="faint">{t("resources.noModel")}</p>}
      </section>

      <Disclosure inline title={t("aiResources.details")}>
        <p className="faint">{access.note}</p>
        {r.limits.length === 0 && (
          <p className="muted">
            {t("resources.noLimit")}{" "}
            {r.access === "api_key" ? rich(t("resources.apiKeyLimits"), { link: <Link to="/accounts">{t("resources.aiAccounts")}</Link> }) : t("resources.localLimits")}
          </p>
        )}
        <section className="resource-section" aria-label={t("resources.recentFailures")}>
          <h3>{t("resources.failures24h")}</h3>
          {r.failures.length === 0 ? (
            <p className="muted">{t("resources.noneRecorded")}</p>
          ) : (
            <ul className="resource-failures">
              {r.failures.map((f) => (
                <li key={f.kind} title={f.last_message ?? undefined}>
                  <span>{failureCopy(f.kind).title}</span>
                  <span className="num">× {formatInt(f.count)}</span>
                  <span className="faint">{t("resources.last", { time: formatRelative(f.last_at) })}</span>
                </li>
              ))}
            </ul>
          )}
        </section>
        <section className="resource-section resource-usage" aria-label={t("resources.usage")}>
          <UsageBlock label={t("resources.today")} usage={r.today} />
          <UsageBlock label={t("resources.thisMonth")} usage={r.month} />
        </section>
      </Disclosure>
    </article>
  );
}

function UsageBlock({ label, usage }: { label: string; usage: UsageSummary }) {
  return (
    <div className="resource-usage-block">
      <h3>{label}</h3>
      {usage.requests === 0 ? (
        <p className="muted">{t("resources.noRequests")}</p>
      ) : (
        <dl>
          <dt>{t("resources.requests")}</dt>
          <dd className="num">
            {formatInt(usage.requests)}
            {usage.failures > 0 && <span className="faint"> {t("resources.failedCount", { count: formatInt(usage.failures) })}</span>}
          </dd>
          <dt>{t("resources.tokens")}</dt>
          <dd className="num">{t("resources.tokensValue", { input: formatTokens(usage.input_tokens), output: formatTokens(usage.output_tokens) })}</dd>
          <dt>{t("resources.cost")}</dt>
          <dd className="num">
            {t("resources.known", { amount: formatUsd(usage.known_cost_usd) })}
            {usage.requests_with_unknown_cost > 0 && <span className="faint"> {t("resources.plusUnknownShort", { count: usage.requests_with_unknown_cost })}</span>}
          </dd>
        </dl>
      )}
    </div>
  );
}

function LimitRow({ bar }: { bar: LimitBar }) {
  const tone = limitTone(bar);
  const left = Math.max(0, bar.limit_usd - bar.used_usd);
  const usedShare = 1 - remainingShare(bar);
  const state = bar.reached ? t("resources.reached") : tone === "danger" ? t("resources.almostUsed") : tone === "warn" ? t("resources.runningLow") : t("resources.withinBudget");
  return (
    <div className="limit">
      <div className="limit-line">
        <span>{LIMIT_SOURCE_LABEL[bar.source]}</span>
        <span className="num">
          {t("resources.leftOf", { left: formatUsd(left), limit: formatUsd(bar.limit_usd) })}
        </span>
      </div>
      <div className={`limit-bar limit-${tone}`} role="img" aria-label={t("resources.spentLabel", { used: formatUsd(bar.used_usd), limit: formatUsd(bar.limit_usd), state })}>
        <span className="limit-fill" style={{ inlineSize: `${usedShare * 100}%` }} />
        <span className="limit-pace" style={{ insetInlineStart: `${bar.window_elapsed * 100}%` }} title={t("resources.paceTitle")} />
      </div>
      <div className="limit-line faint">
        <span>
          <span className={`tone-${tone}`}>{state}</span>
          {!bar.reached && aheadOfPace(bar) && ` · ${t("resources.aheadOfPace")}`}
        </span>
        <span>{t("resources.resets", { time: formatDateTime(bar.resets_at) })}</span>
      </div>
      {bar.requests_with_unknown_cost > 0 && (
        <p className="faint">
          {t("resources.unknownMonth", { count: bar.requests_with_unknown_cost })}
        </p>
      )}
    </div>
  );
}
