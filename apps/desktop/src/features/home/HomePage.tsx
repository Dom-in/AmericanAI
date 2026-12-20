/**
 * Home: what needs you, who is working now, a few figures that open their
 * lists, then recent activity. Gateway health (accounts and models) is one line.
 * Every figure comes from recorded data; nothing is estimated to fill space.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Activity, Building2, CheckCircle2, CircleDollarSign, KeyRound, MessageSquarePlus, Plus, RefreshCw, ShieldCheck, Sparkles, TriangleAlert, Zap } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { useAppActions } from "@/app/actions";
import { ActivityLine } from "@/components/domain";
import { List, ListRow } from "@/components/ListRow";
import { AgentStatusMark } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Section, Skeleton, StatTile, type Tone } from "@/components/ui";
import { api } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatInt, formatRelative, formatUsd } from "@/lib/format";
import { isSelectable } from "@/lib/models";
import { useAccounts, useActivity, useBriefing, useConversations, useModels, useTasksDoneSince, useUsageSummary } from "@/lib/queries";
import { rangeStart } from "@/lib/ranges";
import { NEED_LABEL, needsYou, startOfToday, type NeedKind } from "@/lib/today";
import { toast } from "@/lib/toast";
import { GuideLink, HomeGuideCard } from "@/features/onboarding/GuideEntry";
import { formatDate, t } from "@/lib/i18n";

const NEED_TONE: Record<NeedKind, Exclude<Tone, "neutral">> = {
  approval: "warn",
  review: "accent",
  error: "danger",
  blocked: "warn",
  failed: "danger",
  waiting: "accent",
  interrupted: "warn",
};

export function HomePage() {
  const client = useQueryClient();
  const actions = useAppActions();
  const accounts = useAccounts();
  const models = useModels();
  const briefing = useBriefing();
  const since = useMemo(() => rangeStart(1), []);
  const usage = useUsageSummary(since);
  const [busy, setBusy] = useState<"mock" | "discover" | null>(null);
  const dismiss = useMutation({
    mutationFn: (taskId: string) => api.workDismissError(taskId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", t("home.dismissFailed"), e.message),
  });

  const run = (kind: "mock" | "discover", action: () => Promise<void>) => async () => {
    setBusy(kind);
    try {
      await action();
    } finally {
      setBusy(null);
    }
  };

  const today = formatDate(new Date(), { weekday: "long", month: "long", day: "numeric" });
  const list = accounts.data ?? [];
  const enabled = list.filter((a) => a.enabled);
  const healthy = enabled.filter((a) => a.health.status === "healthy").length;
  const trouble = enabled.filter((a) => a.health.status === "degraded" || a.health.status === "unavailable").length;
  const usable = (models.data ?? []).filter(isSelectable);
  const noAccounts = accounts.data !== undefined && list.length === 0;
  const b = briefing.data;
  const needs = b ? needsYou(b) : [];
  const u = usage.data;

  return (
    <Page
      title={t("home.title")}
      description={today}
      actions={
        <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
          {t("app.newConversation")}
        </Button>
      }
    >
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

      {briefing.error ? (
        <ErrorState error={briefing.error} title={t("home.todayLoadFailed")} onRetry={() => void briefing.refetch()} />
      ) : !b ? (
        <Skeleton lines={4} />
      ) : b.companies.length === 0 ? (
        <Panel>
          <EmptyState
            icon={Building2}
            title={t("home.noCompanyTitle")}
            actions={
              <Link to="/companies/new" className="btn btn-primary">
                {t("ui.createCompany")}
              </Link>
            }
          >
            <p>{t("home.noCompanyBody")}</p>
          </EmptyState>
        </Panel>
      ) : (
        <>
          <Section title={t("home.needsYou")} count={needs.length}>
            {needs.length === 0 ? (
              <p className="home-clear">
                <CheckCircle2 size={16} aria-hidden /> {t("home.nothingWaiting")}
              </p>
            ) : (
              <List label={t("home.needsYou")} className="home-needs">
                {needs.map((n) => (
                  <ListRow
                    key={n.key}
                    to={n.to}
                    tone={NEED_TONE[n.kind]}
                    leading={<span className={`home-need-kind tone-${NEED_TONE[n.kind]}`}>{NEED_LABEL[n.kind]}</span>}
                    title={n.title}
                    meta={n.detail ?? undefined}
                    actions={
                      n.dismissTask ? (
                        <Button size="sm" variant="ghost" onClick={() => dismiss.mutate(n.dismissTask as string)}>
                          {t("ui.dismiss")}
                        </Button>
                      ) : undefined
                    }
                  />
                ))}
              </List>
            )}
          </Section>

          <Section title={t("home.workingNow")} count={b.working.length}>
            {b.working.length === 0 ? (
              <p className="home-clear home-quiet">
                {t("home.nobodyWorking")} <Link to="/tasks">{t("home.startFromTasks")}</Link>
              </p>
            ) : (
              <ul className="home-working">
                {b.working.map((r) => (
                  <li key={r.id}>
                    <Link to={`/agents/${r.id}`} className="home-run card-link">
                      <span className="home-run-who">
                        <span className="truncate">{r.employee_name}</span>
                        <AgentStatusMark status={r.status} />
                      </span>
                      <span className="home-run-task truncate">{r.task_title ?? t("ui.noTask")}</span>
                      <span className="home-run-meta truncate">
                        {[r.current_model?.model_id, t("home.nSteps", { count: r.steps }), formatRelative(r.updated_at)].filter(Boolean).join(" · ")}
                      </span>
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </Section>
        </>
      )}

      <div className="stat-grid" aria-label={t("home.atAGlance")}>
        <StatTile label={t("home.approvalsWaiting")} icon={ShieldCheck} to="/reviews" value={b ? formatInt(b.pending_approvals.length) : "…"} tone={b && b.pending_approvals.length > 0 ? "warn" : undefined} note={b ? t("home.workToCheck", { count: b.reviewing_tasks.length }) : undefined} />
        <StatTile label={t("home.blockedTasks")} icon={TriangleAlert} to="/tasks" value={b ? formatInt(b.blocked_tasks.length) : "…"} tone={b && b.blocked_tasks.length > 0 ? "warn" : undefined} note={b && b.failed_tasks.length > 0 ? t("home.nFailedTasks", { count: b.failed_tasks.length }) : undefined} />
        <StatTile label={t("home.requestsToday")} icon={Zap} to="/analytics" value={u ? formatInt(u.requests) : "…"} tone={u && u.failures > 0 ? "danger" : undefined} note={u ? (u.failures > 0 ? t("home.nFailures", { count: u.failures }) : u.requests > 0 ? t("home.noFailures") : t("home.noneYet")) : undefined} />
        <StatTile
          label={t("home.knownCostToday")}
          icon={CircleDollarSign}
          to="/analytics"
          value={u ? formatUsd(u.known_cost_usd) : "…"}
          note={u ? (u.requests_with_unknown_cost > 0 ? <span className="tone-warn">{t("home.plusUnknownCost", { count: u.requests_with_unknown_cost })}</span> : u.requests > 0 ? t("home.everyRequestPriced") : t("home.noRequestsYet")) : undefined}
        />
      </div>
      {usage.error && <ErrorState compact error={usage.error} title={t("home.usageLoadFailed")} onRetry={() => void usage.refetch()} />}

      <GatewayLine
        loading={!accounts.data || !models.data}
        error={accounts.error}
        onRetry={() => void accounts.refetch()}
        enabled={enabled.length}
        healthy={healthy}
        trouble={trouble}
        models={usable.length}
        discovering={busy === "discover"}
        onDiscover={run("discover", actions.discoverAll)}
      />

      <div className="home-lower">
        <RecentActivity />
        <div className="home-side">
          <DoneToday />
          <RecentConversations />
        </div>
      </div>
    </Page>
  );
}

/** Accounts and models in one sentence, with the two actions that fix "nothing works". */
function GatewayLine({ loading, error, onRetry, enabled, healthy, trouble, models, discovering, onDiscover }: { loading: boolean; error: Error | null; onRetry: () => void; enabled: number; healthy: number; trouble: number; models: number; discovering: boolean; onDiscover: () => void }) {
  if (error) return <ErrorState compact error={error} title={t("home.accountsLoadFailed")} onRetry={onRetry} />;
  return (
    <div className={`home-gateway${trouble > 0 ? " is-trouble" : ""}`}>
      <KeyRound size={14} aria-hidden />
      <p>
        {loading
          ? "…"
          : [
              t("home.gatewayAccounts", { count: enabled }),
              healthy > 0 && t("home.nHealthy", { count: healthy }),
              trouble > 0 && t("app.needAttention", { count: trouble }),
              t("home.gatewayModels", { count: models }),
            ]
              .filter(Boolean)
              .join(" · ")}
      </p>
      <Button size="sm" variant="ghost" icon={RefreshCw} onClick={onDiscover} busy={discovering} disabled={enabled === 0}>
        {t("home.discoverModels")}
      </Button>
      <Link to="/resources" className="link-btn">
        {t("home.manage")}
      </Link>
    </div>
  );
}

function RecentActivity() {
  const client = useQueryClient();
  const activity = useActivity([], 12);
  const events = activity.data?.pages.flatMap((p) => p.events) ?? [];
  return (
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
  );
}

function DoneToday() {
  const done = useTasksDoneSince(startOfToday());
  return (
    <Panel title={t("home.doneToday")} flush>
      {done.error ? (
        <ErrorState compact error={done.error} title={t("home.doneLoadFailed")} onRetry={() => void done.refetch()} />
      ) : !done.data ? (
        <Skeleton lines={2} />
      ) : done.data.length === 0 ? (
        <p className="home-panel-empty">{t("home.noneDoneToday")}</p>
      ) : (
        <List label={t("home.doneToday")}>
          {done.data.slice(0, 6).map((task) => (
            <ListRow key={task.id} to={`/tasks/${task.id}`} title={task.title} meta={[task.assignee_name, task.company_name, formatRelative(task.updated_at)].filter(Boolean).join(" · ")} />
          ))}
        </List>
      )}
    </Panel>
  );
}

function RecentConversations() {
  const conversations = useConversations();
  return (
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
        <List label={t("home.recentConversations")}>
          {(conversations.data ?? []).slice(0, 5).map((c) => (
            <ListRow key={c.id} to={`/workspace/${c.id}`} title={c.title} trailing={<span className="faint num">{formatRelative(c.updated_at)}</span>} />
          ))}
        </List>
      )}
    </Panel>
  );
}
