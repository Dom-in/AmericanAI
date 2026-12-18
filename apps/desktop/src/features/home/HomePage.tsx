import { useQueryClient } from "@tanstack/react-query";
import { Activity, KeyRound, MessageSquarePlus, Plus, RefreshCw, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { useAppActions } from "@/app/actions";
import { ActivityLine, HealthDetail, HealthStatusMark } from "@/components/domain";
import { Button, EmptyState, ErrorState, Metric, Page, Panel, Skeleton } from "@/components/ui";
import { formatCompact, formatInt, formatRelative, formatUsd, plural } from "@/lib/format";
import { isSelectable } from "@/lib/models";
import { useAccounts, useActivity, useCatalog, useConversations, useModels, useUsageSummary } from "@/lib/queries";
import { rangeStart } from "@/lib/ranges";
import { Briefing } from "./Briefing";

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
    <Page
      title="Home"
      description={today}
      actions={
        <>
          <Button icon={RefreshCw} onClick={run("discover", actions.discoverAll)} busy={busy === "discover"} disabled={enabled.length === 0}>
            Discover models
          </Button>
          <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
            New conversation
          </Button>
        </>
      }
    >
      {accounts.error && <ErrorState error={accounts.error} title="Accounts could not be loaded" onRetry={() => void accounts.refetch()} />}

      {noAccounts && (
        <Panel>
          <EmptyState
            icon={KeyRound}
            title="Connect an AI account to begin"
            actions={
              <>
                <Button variant="primary" icon={Plus} onClick={actions.openAddAccount}>
                  Add an account
                </Button>
                <Button onClick={run("mock", actions.addMockAccount)} busy={busy === "mock"}>
                  Use the offline mock provider
                </Button>
              </>
            }
          >
            <p>AmericanAI talks to models through accounts you connect: a provider API key, or a model server running on this machine. Nothing is connected yet, so there is nothing to show.</p>
            <p>No key at hand? The mock provider runs inside the app, never touches the network, and lets you try the whole workflow. Its replies are scripted echoes, clearly labelled, not AI output.</p>
          </EmptyState>
        </Panel>
      )}

      {!noAccounts && <Briefing />}

      <div className="metric-strip" aria-label="Today at a glance">
        <Metric
          label="Accounts"
          value={accounts.data ? formatInt(enabled.length) : "…"}
          note={
            accounts.data
              ? enabled.length === 0
                ? "none enabled"
                : [healthy > 0 && `${healthy} healthy`, trouble > 0 && `${trouble} need attention`, untested > 0 && `${untested} not tested`].filter(Boolean).join(" · ")
              : undefined
          }
          tone={trouble > 0 ? "warn" : undefined}
        />
        <Metric label="Models available" value={models.data ? formatInt(usable.length) : "…"} note={models.data ? (usable.length === 0 ? "run discovery on an account" : [cloudCount > 0 && `${cloudCount} cloud`, localCount > 0 && `${localCount} local`, mockCount > 0 && `${mockCount} mock`].filter(Boolean).join(" · ")) : undefined} />
        <Metric label="Requests today" value={u ? formatInt(u.requests) : "…"} note={u ? (u.failures > 0 ? `${plural(u.failures, "failure")}` : u.requests > 0 ? "no failures" : "none yet") : undefined} tone={u && u.failures > 0 ? "danger" : undefined} />
        <Metric label="Tokens today" value={u ? formatCompact(u.input_tokens + u.output_tokens) : "…"} note={u ? `${formatCompact(u.input_tokens)} in · ${formatCompact(u.output_tokens)} out, as reported` : undefined} />
        <Metric
          label="Known cost today"
          value={u ? formatUsd(u.known_cost_usd) : "…"}
          note={
            u ? (
              u.requests_with_unknown_cost > 0 ? (
                <span className="tone-warn">
                  plus {plural(u.requests_with_unknown_cost, "request")} with unknown cost
                </span>
              ) : u.requests > 0 ? (
                "every request priced"
              ) : (
                "no requests yet"
              )
            ) : undefined
          }
        />
      </div>
      {usage.error && <ErrorState error={usage.error} title="Usage could not be loaded" onRetry={() => void usage.refetch()} />}

      <div className="home-grid">
        <Panel
          title="Accounts"
          flush
          actions={
            <Link to="/accounts" className="link-btn">
              Manage
            </Link>
          }
        >
          {accounts.isPending ? (
            <Skeleton />
          ) : list.length === 0 ? (
            <EmptyState compact title="No accounts">
              <p>Accounts you connect appear here with their live health.</p>
            </EmptyState>
          ) : (
            <table className="table">
              <thead>
                <tr>
                  <th>Account</th>
                  <th>Health</th>
                  <th>Detail</th>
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
          title="Recent activity"
          flush
          actions={
            <Link to="/activity" className="link-btn">
              Full log
            </Link>
          }
        >
          {activity.isPending ? (
            <Skeleton />
          ) : activity.error ? (
            <ErrorState compact error={activity.error} onRetry={() => void client.invalidateQueries({ queryKey: ["activity"] })} />
          ) : events.length === 0 ? (
            <EmptyState compact icon={Activity} title="Nothing has happened yet">
              <p>Connections, model requests and setting changes are recorded here the moment they occur.</p>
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
          title="Recent conversations"
          flush
          actions={
            <Link to="/workspace" className="link-btn">
              Open workspace
            </Link>
          }
        >
          {conversations.isPending ? (
            <Skeleton lines={2} />
          ) : (conversations.data ?? []).length === 0 ? (
            <EmptyState compact icon={Sparkles} title="No conversations yet">
              <p>Start one to chat with any connected model. You can change model mid-conversation.</p>
            </EmptyState>
          ) : (
            <ul className="link-list">
              {(conversations.data ?? []).slice(0, 6).map((c) => (
                <li key={c.id}>
                  <Link to={`/workspace/${c.id}`} className="link-row">
                    <span className="truncate">{c.title}</span>
                    <span className="faint num">
                      {plural(c.message_count, "message")} · {formatRelative(c.updated_at)}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </Panel>
      </div>
    </Page>
  );
}
