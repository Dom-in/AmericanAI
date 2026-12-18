/**
 * The Agents tab: the one place where the owner connects every AI vendor,
 * aggregator and local runtime they have, by API key, by signing in with
 * their own subscription through the vendor's app, or as a local model.
 * Each connection shows its health, billing facts, limits and models.
 *
 * All data comes through the `api` prop (see types.ts and README.md). Nothing
 * but a loading or error state is shown until it has arrived; there is no
 * sample data.
 */
import { GitBranch, KeyRound, Search } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Page, Skeleton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { AccountDialog } from "./AccountDialog";
import { accountsFor, groupProviders } from "./logic";
import { ProviderCard } from "./ProviderCard";
import { richText } from "./rich";
import type { AccountId, ExternalAgent, PriorityUpdate, ProviderAccount, ProviderDashboardApi, ProviderInfo, ProviderKind } from "./types";
import "./provider-dashboard.css";

export interface ProviderDashboardProps {
  api: ProviderDashboardApi;
  /** Opens the per-employee fallback block editor. The button is hidden without it. */
  onOpenFallback?: () => void;
  /** Called after any change to accounts, for example to refresh other views. */
  onChanged?: () => void;
  /** Installs a vendor's app (for example by asking an employee to install it). The button is hidden without it. */
  onInstallPrereq?: (kind: ProviderKind, appName: string) => void;
}

type Load =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "ready"; providers: ProviderInfo[]; accounts: ProviderAccount[]; externalAgents: ExternalAgent[] | null };

export function ProviderDashboard({ api, onOpenFallback, onChanged, onInstallPrereq }: ProviderDashboardProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let live = true;
    setLoad({ status: "loading" });
    // The app scan is a nice-to-have: if it fails, the page still loads and says so.
    const agents = api.listExternalAgents().catch((): null => null);
    Promise.all([api.listProviders(), api.listAccounts(), agents]).then(
      ([providers, accounts, externalAgents]) => {
        if (live) setLoad({ status: "ready", providers, accounts, externalAgents });
      },
      (error: unknown) => {
        if (live) setLoad({ status: "error", error });
      },
    );
    return () => {
      live = false;
    };
  }, [api, attempt]);

  return (
    <Page title={t("nav.area.connections.label")} description={t("providerDashboard.pageDescription")} wide>
      {load.status === "loading" && <Skeleton lines={6} />}
      {load.status === "error" && <ErrorState error={load.error} title={t("providerDashboard.loadError")} onRetry={() => setAttempt((n) => n + 1)} />}
      {load.status === "ready" && (
        <DashboardBody api={api} providers={load.providers} initialAccounts={load.accounts} externalAgents={load.externalAgents} onOpenFallback={onOpenFallback} onChanged={onChanged} onInstallPrereq={onInstallPrereq} />
      )}
    </Page>
  );
}

export interface DashboardBodyProps {
  api: ProviderDashboardApi;
  providers: ProviderInfo[];
  initialAccounts: ProviderAccount[];
  /** Vendor apps found on this computer; `null` when the scan failed. */
  externalAgents?: ExternalAgent[] | null;
  onOpenFallback?: () => void;
  onChanged?: () => void;
  onInstallPrereq?: (kind: ProviderKind, appName: string) => void;
  /** Account whose details start open (tests and deep links). */
  initialExpanded?: AccountId | null;
  /** Fixed clock for rendering tests. */
  now?: Date;
}

type DialogState = { mode: "add"; provider: ProviderInfo } | { mode: "edit"; provider: ProviderInfo; account: ProviderAccount } | null;

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function DashboardBody({ api, providers, initialAccounts, externalAgents = [], onOpenFallback, onChanged, onInstallPrereq, initialExpanded = null, now }: DashboardBodyProps) {
  const t = useT();
  const [accounts, setAccounts] = useState(initialAccounts);
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<DialogState>(null);
  const [removing, setRemoving] = useState<ProviderAccount | null>(null);
  const [removeBusy, setRemoveBusy] = useState(false);
  const [expanded, setExpanded] = useState<AccountId | null>(initialExpanded);

  const sections = useMemo(() => groupProviders(providers, accounts, query), [providers, accounts, query]);

  const refresh = useCallback(async () => {
    try {
      setAccounts(await api.listAccounts());
    } catch (e) {
      toast("error", t("providerDashboard.refreshError"), errorText(e));
    }
    onChanged?.();
  }, [api, onChanged]);

  /** Runs a change, then reloads accounts. Returns whether it worked. */
  const run = useCallback(
    async (failTitle: string, action: () => Promise<unknown>, done?: string): Promise<boolean> => {
      try {
        await action();
        if (done) toast("success", done);
        await refresh();
        return true;
      } catch (e) {
        toast("error", failTitle, errorText(e));
        return false;
      }
    },
    [refresh],
  );

  const reorder = (updates: PriorityUpdate[]) => {
    if (updates.length === 0) return;
    // Optimistic: move now, the reload puts the backend's answer back.
    setAccounts((list) => list.map((a) => ({ ...a, priority: updates.find((u) => u.account_id === a.id)?.priority ?? a.priority })));
    void run(t("providerDashboard.orderError"), () => api.setPriority(updates));
  };

  const confirmRemove = async () => {
    if (!removing) return;
    setRemoveBusy(true);
    const ok = await run(t("providerDashboard.removeError"), () => api.removeAccount(removing.id), t("providerDashboard.removed", { name: removing.display_name }));
    setRemoveBusy(false);
    if (ok) {
      if (expanded === removing.id) setExpanded(null);
      setRemoving(null);
    }
  };

  const connected = new Set(accounts.map((a) => a.provider)).size;

  return (
    <div className="pd">
      <section className="pd-explainer" aria-labelledby="pd-explainer-title">
        <KeyRound size={16} aria-hidden />
        <div>
          <h2 id="pd-explainer-title">{t("providerDashboard.explainerTitle")}</h2>
          <p>
            {richText(t("providerDashboard.explainerKey"), { term: strong(t("providerDashboard.connection.api_key")) })}
          </p>
          <p>
            {richText(t("providerDashboard.explainerSignIn"), { term: strong(t("providerDashboard.connection.subscription")) })}
          </p>
          <p>{t("providerDashboard.explainerStore")}</p>
        </div>
      </section>

      <div className="pd-toolbar">
        <label className="search pd-search">
          <Search size={14} aria-hidden />
          <input className="input" type="search" placeholder={t("providerDashboard.search")} aria-label={t("providerDashboard.search")} value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <span className="pd-muted">
          {t("providerDashboard.connectedCount", { connected, total: providers.length })}
        </span>
        {externalAgents === null && <span className="pd-error">{t("providerDashboard.scanError")}</span>}
        <span className="pd-spacer" />
        {onOpenFallback && (
          <Button icon={GitBranch} onClick={onOpenFallback}>
            {t("providerDashboard.fallbackOrder")}
          </Button>
        )}
      </div>

      {sections.length === 0 && (
        <EmptyState title={query.trim() ? t("providerDashboard.noMatch") : t("providerDashboard.noVendors")} compact>
          {query.trim() ? t("providerDashboard.noMatchBody") : t("providerDashboard.noVendorsBody")}
        </EmptyState>
      )}

      {sections.map((section) => (
        <section key={section.group} className="pd-section" aria-labelledby={`pd-group-${section.group}`}>
          <header className="pd-section-head">
            <h2 id={`pd-group-${section.group}`}>{section.label}</h2>
            <span className="pd-muted">{section.hint}</span>
          </header>
          <div className="pd-grid">
            {section.providers.map((p) => (
              <ProviderCard
                key={p.kind}
                api={api}
                provider={p}
                accounts={accountsFor(p.kind, accounts)}
                externalAgent={externalAgents?.find((a) => (p.vendor_login ? a.agent_id === p.vendor_login.agent_id : a.provider === p.kind)) ?? null}
                expanded={expanded}
                now={now}
                onToggle={(id) => setExpanded((cur) => (cur === id ? null : id))}
                onAdd={() => setDialog({ mode: "add", provider: p })}
                onEdit={(account) => setDialog({ mode: "edit", provider: p, account })}
                onRemove={setRemoving}
                onReorder={reorder}
                run={run}
              />
            ))}
          </div>
        </section>
      ))}

      {dialog && (
        <AccountDialog
          api={api}
          provider={dialog.provider}
          account={dialog.mode === "edit" ? dialog.account : null}
          onInstallPrereq={onInstallPrereq}
          onClose={() => setDialog(null)}
          onSaved={(saved, added) => {
            setDialog(null);
            toast("success", added ? t("providerDashboard.added", { name: saved.display_name }) : t("providerDashboard.saved", { name: saved.display_name }), added ? t("providerDashboard.health.uncheckedDetail") : undefined);
            if (added) setExpanded(saved.id);
            void refresh();
          }}
        />
      )}

      <ConfirmDialog open={removing != null} onClose={() => setRemoving(null)} onConfirm={() => void confirmRemove()} title={t("providerDashboard.removeTitle")} confirmLabel={t("providerDashboard.removeConfirm")} danger busy={removeBusy}>
        <p>
          {richText(t(removing?.connection === "api_key" ? "providerDashboard.removeBodyKey" : "providerDashboard.removeBody"), { name: strong(removing?.display_name ?? "") })}
        </p>
        <p>
          {removing?.connection === "subscription"
            ? t("providerDashboard.removeNoteSubscription")
            : t("providerDashboard.removeNoteKey")}
        </p>
      </ConfirmDialog>
    </div>
  );
}

function strong(text: string) {
  return <strong>{text}</strong>;
}
