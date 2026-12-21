/**
 * Home: what needs you and who is working now, across every company, then what was
 * done today and recent activity. Accounts and models are one line at the end.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Activity, Building2, CheckCircle2, KeyRound, MessageSquarePlus, Plus, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { useAppActions } from "@/app/actions";
import { ActivityLine } from "@/components/domain";
import { List, ListRow } from "@/components/ListRow";
import { AgentStatusMark } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Section, Skeleton, type Tone } from "@/components/ui";
import { api } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { isSelectable } from "@/lib/models";
import { useAccounts, useActivity, useBriefing, useModels, useTasksDoneSince } from "@/lib/queries";
import { NEED_LABEL, needsYou, startOfToday, type NeedKind } from "@/lib/today";
import { splitWork } from "@/lib/work";
import { useSignedInApps } from "@/features/external-agents/signedInApps";
import { toast } from "@/lib/toast";
import { GuideLink, HomeGuideCard } from "@/features/onboarding/GuideEntry";
import { SpendCheckIns, useSpendCheckIns } from "@/features/spend-check-in/SpendCheckIns";
import { AwayRecap } from "./AwayRecap";
import { SpendWarnings } from "@/features/spend-warnings/SpendWarnings";
import { formatDate, t } from "@/lib/i18n";
import { taskTitle } from "@/lib/backendText";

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
  const apps = useSignedInApps(accounts.data !== undefined && list.length === 0);
  const noAccounts = accounts.data !== undefined && list.length === 0 && apps?.length === 0;
  const b = briefing.data;
  const needs = b ? needsYou(b) : [];
  const working = b ? splitWork(b).working : [];
  const checkIns = useSpendCheckIns(b?.companies.map((c) => c.id) ?? []);

  return (
    <Page
      title={t("home.title")}
      description={today}
      actions={
        <Button icon={MessageSquarePlus} onClick={actions.writeToSomeone}>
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

      {noAccounts ? null : briefing.error ? (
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
          <AwayRecap />
          {b.companies.map((c, i) => (
            <SpendWarnings key={c.id} companyId={c.id} showLink quiet={i > 0} />
          ))}
          <Section title={t("home.needsYou")} count={needs.length + checkIns.length}>
            {checkIns.length > 0 && b.companies.map((c) => <SpendCheckIns key={c.id} companyId={c.id} />)}
            {needs.length === 0 ? checkIns.length > 0 ? null : (
              <p className="home-clear">
                <CheckCircle2 size={16} aria-hidden /> {t("home.nothingWaiting")}
              </p>
            ) : (
              <List label={t("home.needsYou")} className="home-needs">
                {needs.map((n) => (
                  <ListRow
                    key={n.key}
                    to={n.to}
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

          <Section title={t("home.workingNow")} count={working.length}>
            {working.length === 0 ? (
              <p className="home-clear home-quiet">
                {t("home.nobodyWorking")} <Link to="/tasks">{t("home.startFromTasks")}</Link>
              </p>
            ) : (
              <ul className="home-working">
                {working.map((r) => (
                  <li key={r.id}>
                    <Link to={`/agents/${r.id}`} className="home-run card-link">
                      <span className="home-run-who">
                        <span className="truncate">{r.employee_name}</span>
                        <AgentStatusMark status={r.status} />
                      </span>
                      <span className="home-run-task truncate">{taskTitle(r.task_title) ?? t("ui.noTask")}</span>
                      <span className="home-run-meta truncate">
                        {t("home.nSteps", { count: r.steps })} · {formatRelative(r.updated_at)}
                      </span>
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </Section>
        </>
      )}

      {b && b.companies.length > 0 && (
        <div className="home-lower">
          <DoneToday />
          <RecentActivity />
        </div>
      )}

      {!noAccounts && list.length > 0 && (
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
      )}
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
      <Button size="sm" variant="ghost" icon={RefreshCw} onClick={onDiscover} busy={discovering} why={enabled === 0 && t("whyOff.noAi")}>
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
            <ListRow key={task.id} to={`/tasks/${task.id}`} title={taskTitle(task.title)} meta={[task.assignee_name, task.company_name, formatRelative(task.updated_at)].filter(Boolean).join(" · ")} />
          ))}
        </List>
      )}
    </Panel>
  );
}
