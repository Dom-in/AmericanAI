import { useQueryClient } from "@tanstack/react-query";
import { Activity, KeyRound, MessageSquarePlus, Plus, RefreshCw, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { useAppActions } from "@/app/actions";
import { ActivityLine, HealthDetail, HealthStatusMark } from "@/components/domain";
import { Button, EmptyState, ErrorState, Metric, Page, Panel, Skeleton } from "@/components/ui";
import { formatCompact, formatInt, formatRelative, formatUsd } from "@/lib/format";
import { isSelectable } from "@/lib/models";
import { useAccounts, useActivity, useCatalog, useConversations, useModels, useUsageSummary } from "@/lib/queries";
import { rangeStart } from "@/lib/ranges";
import { GuideLink, HomeGuideCard } from "@/features/onboarding/GuideEntry";
import { TodayPanel } from "./TodayPanel";
import { t } from "@/lib/i18n";

export function HomePage() {
  const client = useQueryClient();
  const actions = useAppActions();
  const accounts = useAccounts();
  const models = useModels();
  const catalog = useCatalog();
  const conversations = useConversations();
  const since = useMemo(() => rangeStart(1), []);
  const usage = useUsageSummary(since);
  const activity = useActivity([], 14);
  const [busy, setBusy] = useState<"mock" | "discover" | null>(null);

  const run = (kind: "mock" | "discover", action: () => Promise<void>) => async () => {
    setBusy(kind);
    try {
      await action();
    } finally {
      setBusy(null);
    }
  };

  const today = new Date().toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric" });
  const list = accounts.data ?? [];
  const enabled = list.filter((a) => a.enabled);
  const healthy = enabled.filter((a) => a.health.status === "healthy").length;
  const trouble = enabled.filter((a) => a.health.status === "degraded" || a.health.status === "unavailable").length;
  const untested = enabled.filter((a) => a.health.status === "unknown").length;
  const usable = (models.data ?? []).filter(isSelectable);
  const mockCount = usable.filter((m) => m.provider === "mock").length;
  const localCount = usable.filter((m) => m.local).length - mockCount;
  const cloudCount = usable.length - localCount - mockCount;
  const events = activity.data?.pages.flatMap((p) => p.events) ?? [];
  const providerName = (kind: string) => catalog.data?.find((d) => d.kind === kind)?.name ?? kind;
  const u = usage.data;
  const noAccounts = accounts.data !== undefined && list.length === 0;

  return (
    <div className="with-today">
      <Page
        title={t("home.title")}
        description={today}
        actions={
          <>
            <Button icon={RefreshCw} onClick={run("discover", actions.discoverAll)} busy={busy === "discover"} disabled={enabled.length === 0}>
              {t("home.discoverModels")}
            </Button>
            <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
              {t("app.newConversation")}
            </Button>
          </>
        }
      >
        {accounts.error && <ErrorState error={accounts.error} title={t("home.accountsLoadFailed")} onRetry={() => void accounts.refetch()} />}
        <HomeGuideCard />

        {noAccounts && (
          <Panel>
            <EmptyState
              icon={KeyRound}
              title={t("home.connectFirst")}
              actions={
                <>
                  <Button variant="primary" icon={Plus} onClick={actions.openAddAccount}>
                    {t("home.addAccount")}
                  </Button>
                  <Button onClick={run("mock", actions.addMockAccount)} busy={busy === "mock"}>
                    {t("home.useMock")}
                  </Button>
                  <GuideLink />
                </>
              }
            >
              <p>{t("home.connectBody1")}</p>
              <p>{t("home.connectBody2")}</p>
            </EmptyState>
          </Panel>
        )}

        <div className="metric-strip" aria-label={t("home.atAGlance")}>
          <Metric
            label={t("home.accounts")}
            value={accounts.data ? formatInt(enabled.length) : "…"}
            note={
              accounts.data
                ? enabled.length === 0
                  ? t("home.noneEnabled")
                  : [healthy > 0 && t("home.nHealthy", { count: healthy }), trouble > 0 && t("app.needAttention", { count: trouble }), untested > 0 && t("home.nNotTested", { count: untested })].filter(Boolean).join(" · ")
                : undefined
            }
            tone={trouble > 0 ? "warn" : undefined}
          />
          <Metric label={t("home.modelsAvailable")} value={models.data ? formatInt(usable.length) : "…"} note={models.data ? (usable.length === 0 ? t("home.runDiscovery") : [cloudCount > 0 && t("home.nCloud", { count: cloudCount }), localCount > 0 && t("home.nLocal", { count: localCount }), mockCount > 0 && t("home.nMock", { count: mockCount })].filter(Boolean).join(" · ")) : undefined} />
          <Metric label={t("home.requestsToday")} value={u ? formatInt(u.requests) : "…"} note={u ? (u.failures > 0 ? t("home.nFailures", { count: u.failures }) : u.requests > 0 ? t("home.noFailures") : t("home.noneYet")) : undefined} tone={u && u.failures > 0 ? "danger" : undefined} />
          <Metric label={t("home.tokensToday")} value={u ? formatCompact(u.input_tokens + u.output_tokens) : "…"} note={u ? t("home.tokensInOut", { input: formatCompact(u.input_tokens), output: formatCompact(u.output_tokens) }) : undefined} />
          <Metric
            label={t("home.knownCostToday")}
            value={u ? formatUsd(u.known_cost_usd) : "…"}
            note={
              u ? (
                u.requests_with_unknown_cost > 0 ? (
                  <span className="tone-warn">
                    {t("home.plusUnknownCost", { count: u.requests_with_unknown_cost })}
                  </span>
                ) : u.requests > 0 ? (
                  t("home.everyRequestPriced")
                ) : (
                  t("home.noRequestsYet")
                )
              ) : undefined
            }
          />
        </div>
        {usage.error && <ErrorState error={usage.error} title={t("home.usageLoadFailed")} onRetry={() => void usage.refetch()} />}

        <div className="home-grid">
          <Panel
            title={t("home.accounts")}
            flush
            actions={
              <Link to="/accounts" className="link-btn">
                {t("home.manage")}
              </Link>
            }
          >
            {accounts.isPending ? (
              <Skeleton />
            ) : list.length === 0 ? (
              <EmptyState compact title={t("home.noAccounts")}>
                <p>{t("home.noAccountsBody")}</p>
              </EmptyState>
            ) : (
              <table aria-label={t("home.accounts")} className="table">
                <thead>
                  <tr>
                    <th scope="col">{t("home.account")}</th>
                    <th scope="col">{t("home.health")}</th>
                    <th scope="col">{t("home.detail")}</th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((a) => (
                    <tr key={a.id} className={a.enabled ? undefined : "is-dim"}>
                      <td>
                        <div className="cell-stack">
                          <span className="truncate">{a.display_name}</span>
                          <small>{providerName(a.provider)}</small>
                        </div>
                      </td>
                      <td>
                        <HealthStatusMark account={a} />
                      </td>
                      <td>
                        <HealthDetail health={a.health} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </Panel>

          <Panel
            title={t("home.recentActivity")}
            flush
            actions={
              <Link to="/activity" className="link-btn">
                {t("home.fullLog")}
              </Link>
            }
          >
            {activity.isPending ? (
              <Skeleton />
            ) : activity.error ? (
              <ErrorState compact error={activity.error} onRetry={() => void client.invalidateQueries({ queryKey: ["activity"] })} />
            ) : events.length === 0 ? (
              <EmptyState compact icon={Activity} title={t("home.nothingYet")}>
                <p>{t("home.nothingYetBody")}</p>
              </EmptyState>
            ) : (
              <ul className="activity-list">
                {events.map((e) => (
                  <ActivityLine key={e.id} event={e} />
                ))}
              </ul>
            )}
          </Panel>

          <Panel
            title={t("home.recentConversations")}
            flush
            actions={
              <Link to="/workspace" className="link-btn">
                {t("home.openWorkspace")}
              </Link>
            }
          >
            {conversations.isPending ? (
              <Skeleton lines={2} />
            ) : (conversations.data ?? []).length === 0 ? (
              <EmptyState compact icon={Sparkles} title={t("home.noConversations")}>
                <p>{t("home.noConversationsBody")}</p>
              </EmptyState>
            ) : (
              <ul className="link-list">
                {(conversations.data ?? []).slice(0, 6).map((c) => (
                  <li key={c.id}>
                    <Link to={`/workspace/${c.id}`} className="link-row">
                      <span className="truncate">{c.title}</span>
                      <span className="faint num">
                        {t("home.nMessages", { count: c.message_count })} · {formatRelative(c.updated_at)}
                      </span>
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </Panel>
        </div>
      </Page>
      <TodayPanel />
    </div>
  );
}
