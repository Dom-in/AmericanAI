import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Cpu, Info } from "lucide-react";
import { useMemo } from "react";
import { Link } from "react-router";
import { HealthDetail, HealthStatusMark } from "@/components/domain";
import { Badge, EmptyState, ErrorState, Metric, Page, Skeleton } from "@/components/ui";
import { api, type AccountPatch, type UsageSummary } from "@/lib/api";
import type { AccountResource, LimitBar } from "@/lib/api-resources";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatClock, formatDateTime, formatInt, formatRelative, formatTokens, formatUntil, formatUsd, humanize, plural } from "@/lib/format";
import { useResourcesOverview } from "@/lib/queries";
import { ACCESS_COPY, LIMIT_SOURCE_LABEL, aheadOfPace, limitTone, remainingShare } from "@/lib/resources";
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
      title="AI Resources"
      wide
      description="Every account and local model server your employees can use: health, cooldowns, recent failures, recorded usage and cost, the limits that are actually known, who is using each one right now, and the order they are tried in."
    >
      {overview.error && <ErrorState error={overview.error} title="AI resources could not be loaded" onRetry={() => void overview.refetch()} />}
      {overview.isPending ? (
        <section className="panel">
          <Skeleton lines={6} />
        </section>
      ) : data && data.accounts.length === 0 ? (
        <section className="panel">
          <EmptyState
            icon={Cpu}
            title="No AI account is connected"
            actions={
              <Link to="/accounts?add=1" className="btn btn-primary">
                <span>Add an AI account</span>
              </Link>
            }
          >
            <p>Employees need at least one account or local model server to work. Add one in AI Accounts, or connect a server on this computer in Local AI.</p>
          </EmptyState>
        </section>
      ) : data ? (
        <>
          <div className="metric-strip">
            <Metric label="Accounts" value={formatInt(totals.accounts)} note={`${totals.usable} usable now`} />
            <Metric label="Cooling down" value={formatInt(totals.cooling)} tone={totals.cooling > 0 ? "warn" : undefined} />
            <Metric label="Runs on a model now" value={formatInt(totals.runs)} />
            <Metric label="Known cost today" value={formatUsd(totals.cost)} note={totals.unknown > 0 ? `plus ${plural(totals.unknown, "request")} of unknown cost` : "no request of unknown cost"} />
          </div>

          <p className="resources-notice" role="note">
            <Info size={14} aria-hidden />
            <span>
              Limit bars appear only where a limit is actually known: today that is a monthly budget you set on an account. Providers do not report their rate limits or remaining quota to AmericanAI
              {data.rate_limit_headers_recorded ? "" : " (their rate-limit headers are not recorded)"}, so none is shown or guessed. Cloud accounts are connected with API keys, which the provider bills per request; signing in with a subscription is not supported.
            </span>
          </p>

          <div className="resources-list">
            {data.accounts.map((a) => (
              <AccountCard key={a.account.id} resource={a} />
            ))}
          </div>

          <FallbackEditor accounts={data.accounts} saved={data.fallback_order} />

          <p className="faint resources-foot">
            Today counts from {formatDateTime(data.day_start)}. This month is the calendar month in UTC (from {formatDateTime(data.month_start)}), the window monthly budgets use. Failures cover the last 24 hours.
          </p>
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
    onError: (e) => toast("error", "Default model could not be changed", e.message),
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
            <Badge tone="warn">Cooling down</Badge>
            <span>
              Not used until {formatClock(r.cooldown.until)} ({formatUntil(r.cooldown.until)}). Reason: <strong>{failureCopy(r.cooldown.reason_kind).title}</strong>
              {r.cooldown.reason && <span className="muted selectable"> · {r.cooldown.reason}</span>}
            </span>
          </p>
        ) : (
          <HealthDetail health={r.account.health} />
        )}
        <p className="faint">{access.note}</p>
      </div>

      <section className="resource-section" aria-label="Recent failures">
        <h3>Failures, last 24 hours</h3>
        {r.failures.length === 0 ? (
          <p className="muted">None recorded.</p>
        ) : (
          <ul className="resource-failures">
            {r.failures.map((f) => (
              <li key={f.kind} title={f.last_message ?? undefined}>
                <span>{failureCopy(f.kind).title}</span>
                <span className="num">× {formatInt(f.count)}</span>
                <span className="faint">last {formatRelative(f.last_at)}</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="resource-section resource-usage" aria-label="Usage">
        <UsageBlock label="Today" usage={r.today} />
        <UsageBlock label="This month (UTC)" usage={r.month} />
      </section>

      <section className="resource-section" aria-label="Limits">
        <h3>Limits</h3>
        {r.limits.length === 0 ? (
          <p className="muted">
            No limit is known for this account.{" "}
            {r.access === "api_key" ? (
              <>
                The provider's own limits are not reported. You can set a monthly budget in <Link to="/accounts">AI Accounts</Link>; the router then stops using the account once known spend reaches it.
              </>
            ) : (
              <>Nothing limits it except the hardware or endpoint it runs on.</>
            )}
          </p>
        ) : (
          r.limits.map((l) => <LimitRow key={l.source} bar={l} />)
        )}
      </section>

      <section className="resource-section" aria-label="In use now">
        <h3>In use now</h3>
        {r.in_use.length === 0 ? (
          <p className="muted">No run is on this account.</p>
        ) : (
          <ul className="resource-uses">
            {r.in_use.map((u) => (
              <li key={u.run_id}>
                <Link to={`/agents/${u.run_id}`}>{u.employee_name}</Link>
                <span className="muted truncate">{u.task_title ?? "no task"}</span>
                <span className="mono faint">{u.model_id}</span>
                <span className="faint">{u.executing ? "working" : humanize(u.status).toLowerCase()}</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="resource-section resource-default" aria-label="Default model">
        <label className="field-label" htmlFor={`default-${r.account.id}`}>
          Default model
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
          <option value="">Auto: the router chooses per task</option>
          {usable.map((m) => (
            <option key={m.model_id} value={m.model_id}>
              {m.display_name && m.display_name !== m.model_id ? `${m.display_name} (${m.model_id})` : m.model_id}
              {!m.available ? " (no longer listed)" : m.disabled ? " (excluded from routing)" : ""}
            </option>
          ))}
        </select>
        {usable.length === 0 && <p className="faint">No model is listed yet. Test the connection in AI Accounts to discover its models.</p>}
      </section>
    </article>
  );
}

function UsageBlock({ label, usage }: { label: string; usage: UsageSummary }) {
  return (
    <div className="resource-usage-block">
      <h3>{label}</h3>
      {usage.requests === 0 ? (
        <p className="muted">No requests.</p>
      ) : (
        <dl>
          <dt>Requests</dt>
          <dd className="num">
            {formatInt(usage.requests)}
            {usage.failures > 0 && <span className="faint"> ({formatInt(usage.failures)} failed)</span>}
          </dd>
          <dt>Tokens</dt>
          <dd className="num">
            {formatTokens(usage.input_tokens)} in, {formatTokens(usage.output_tokens)} out
          </dd>
          <dt>Cost</dt>
          <dd className="num">
            {formatUsd(usage.known_cost_usd)} known
            {usage.requests_with_unknown_cost > 0 && <span className="faint"> + {plural(usage.requests_with_unknown_cost, "request")} of unknown cost</span>}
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
  const state = bar.reached ? "Reached: the router no longer uses this account" : tone === "danger" ? "Almost used up" : tone === "warn" ? "Running low" : "Within budget";
  return (
    <div className="limit">
      <div className="limit-line">
        <span>{LIMIT_SOURCE_LABEL[bar.source]}</span>
        <span className="num">
          {formatUsd(left)} left of {formatUsd(bar.limit_usd)}
        </span>
      </div>
      <div className={`limit-bar limit-${tone}`} role="img" aria-label={`${formatUsd(bar.used_usd)} of ${formatUsd(bar.limit_usd)} spent. ${state}.`}>
        <span className="limit-fill" style={{ inlineSize: `${usedShare * 100}%` }} />
        <span className="limit-pace" style={{ insetInlineStart: `${bar.window_elapsed * 100}%` }} title="Where spend would be at an even pace through the month" />
      </div>
      <div className="limit-line faint">
        <span>
          <span className={`tone-${tone}`}>{state}</span>
          {!bar.reached && aheadOfPace(bar) && " · ahead of an even pace"}
        </span>
        <span>resets {formatDateTime(bar.resets_at)}</span>
      </div>
      {bar.requests_with_unknown_cost > 0 && (
        <p className="faint">
          {plural(bar.requests_with_unknown_cost, "request")} this month had no known cost and are not counted, so real spend may be higher.
        </p>
      )}
    </div>
  );
}
