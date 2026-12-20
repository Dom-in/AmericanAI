import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Info, KeyRound, Pencil, PlugZap, Plus, RotateCcw, Trash2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { useAppActions } from "@/app/actions";
import { ConfirmDialog } from "@/components/Dialog";
import { HealthDetail, HealthStatusMark, ProviderMark } from "@/components/domain";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Skeleton, Switch } from "@/components/ui";
import { api, toAppError, type AccountPatch, type ModelEntry, type ProviderAccount, type ProviderDescriptor } from "@/lib/api";
import { connectionApi, needsPaidConsent, plannedTestBilling, testBillingText } from "@/lib/api-connection";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatUsd } from "@/lib/format";
import { useAccounts, useCatalog, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { GitHubAccounts } from "@/features/github-account/GitHubAccounts";
import { AccountDialog } from "./AccountDialog";
import { t as tt } from "@/lib/i18n";

export function AccountsPage() {
  const catalog = useCatalog();
  const accounts = useAccounts();
  const models = useModels();
  const actions = useAppActions();
  const [params, setParams] = useSearchParams();
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<ProviderAccount | null>(null);
  const [removing, setRemoving] = useState<ProviderAccount | null>(null);
  const [testing, setTesting] = useState<ReadonlySet<string>>(new Set());
  const [paidTest, setPaidTest] = useState<ProviderAccount | null>(null);
  const client = useQueryClient();

  // The command palette and other screens open the add dialog through the URL.
  useEffect(() => {
    if (params.get("add") === "1") {
      setAdding(true);
      setParams({}, { replace: true });
    }
  }, [params, setParams]);

  const busy = async (account: ProviderAccount, work: () => Promise<void>) => {
    setTesting((s) => new Set(s).add(account.id));
    try {
      await work();
    } catch (e) {
      const err = toAppError(e);
      const copy = failureCopy(err.providerKind);
      toast("error", `"${account.display_name}": ${copy.title}`, `${err.message} ${copy.advice}`);
    } finally {
      setTesting((s) => {
        const next = new Set(s);
        next.delete(account.id);
        return next;
      });
      // Health changes either way.
      void client.invalidateQueries({ queryKey: queryKeys.accounts });
    }
  };

  /** After adding: list the account's models (registry and catalogue). */
  const discover = (account: ProviderAccount) =>
    busy(account, async () => {
      const report = await api.modelsDiscover(account.id);
      toast("success", tt("accounts.reachable", { name: account.display_name }), tt("local.modelsListed", { count: report.models_found }));
    });

  /** The gateway's connection test. A billed chat test waits for the owner's confirmation. */
  const runTest = (account: ProviderAccount, allowPaidChat: boolean) =>
    busy(account, async () => {
      const report = await connectionApi.test(account.id, { allow_paid_chat: allowPaidChat });
      toast("success", tt("accounts.reachable", { name: account.display_name }), tt("accounts.testPassedBody", { latency: report.latency_ms, billing: testBillingText(report.billing) }));
    });

  const test = (account: ProviderAccount) =>
    busy(account, async () => {
      const plan = await connectionApi.testPlan(account.id);
      if (needsPaidConsent(plan)) setPaidTest(account);
      else await runTest(account, false);
    });

  const update = useMutation({
    mutationFn: ({ id, patch }: { id: string; patch: AccountPatch }) => api.accountUpdate(id, patch),
    onError: (e) => toast("error", tt("accounts.updateFailed"), e.message),
  });
  const resetHealth = useMutation({
    mutationFn: (id: string) => api.accountResetHealth(id),
    onSuccess: () => toast("info", tt("accounts.healthReset"), tt("accounts.healthResetBody")),
    onError: (e) => toast("error", tt("accounts.healthResetFailed"), e.message),
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.accountRemove(id),
    onSuccess: () => {
      toast("success", tt("accounts.removed"), tt("accounts.removedBody"));
      setRemoving(null);
    },
    onError: (e) => toast("error", tt("accounts.removeFailed"), e.message),
  });

  const modelCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const m of models.data ?? []) if (m.available) counts.set(m.account_id, (counts.get(m.account_id) ?? 0) + 1);
    return counts;
  }, [models.data]);

  const sections = useMemo(() => {
    const list = accounts.data ?? [];
    return (catalog.data ?? []).map((descriptor) => ({ descriptor, accounts: list.filter((a) => a.provider === descriptor.kind) })).filter((s) => s.accounts.length > 0);
  }, [catalog.data, accounts.data]);

  const loading = accounts.isPending || catalog.isPending;
  const error = accounts.error ?? catalog.error;

  return (
    <Page
      title={tt("accounts.title")}
      description={tt("accounts.description")}
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setAdding(true)}>
          {tt("accounts.addAccount")}
        </Button>
      }
    >
      {error && <ErrorState error={error} title={tt("accounts.loadFailed")} onRetry={() => void accounts.refetch()} />}
      {loading && !error && (
        <div className="panel">
          <Skeleton lines={4} />
        </div>
      )}

      {!loading && !error && sections.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={KeyRound}
            title={tt("accounts.noneTitle")}
            actions={
              <>
                <Button variant="primary" icon={Plus} onClick={() => setAdding(true)}>
                  {tt("accounts.addAccount")}
                </Button>
                <Button onClick={() => void actions.addMockAccount()}>{tt("accounts.useMock")}</Button>
              </>
            }
          >
            <p>{tt("accounts.noneBody")}</p>
            <p>{tt("accounts.subscriptionNote")}</p>
          </EmptyState>
        </div>
      )}

      {sections.map(({ descriptor, accounts: list }) => (
        <section className="panel" key={descriptor.kind} aria-label={descriptor.name}>
          <header className="provider-head">
            <div className="provider-title">
              <h2>{descriptor.name}</h2>
              <ProviderMark descriptor={descriptor} />
              <span className="faint">{tt("accounts.nAccounts", { count: list.length })}</span>
            </div>
            <p className="provider-notes">
              <Info size={13} aria-hidden />
              {descriptor.notes}
            </p>
          </header>
          <div className="table-wrap">
            <table aria-label={tt("accounts.tableLabel", { name: descriptor.name })} className="table accounts-table">
              <thead>
                <tr>
                  <th scope="col">{tt("accounts.col.account")}</th>
                  <th scope="col">{tt("accounts.col.connection")}</th>
                  <th scope="col">{tt("accounts.col.health")}</th>
                  <th scope="col" className="col-num">{tt("accounts.col.models")}</th>
                  <th scope="col" className="col-num" title={tt("accounts.lowerPreferred")}>
                    {tt("accounts.priority")}
                  </th>
                  <th scope="col" className="col-num">{tt("accounts.col.monthlyLimit")}</th>
                  <th scope="col">{tt("accounts.col.enabled")}</th>
                  <th scope="col">
                    <span className="sr-only">{tt("backups.col.actions")}</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {list.map((a) => (
                  <AccountRow
                    key={a.id}
                    account={a}
                    descriptor={descriptor}
                    modelCount={modelCounts.get(a.id) ?? 0}
                    testing={testing.has(a.id)}
                    onTest={() => void test(a)}
                    onEdit={() => setEditing(a)}
                    onRemove={() => setRemoving(a)}
                    onReset={() => resetHealth.mutate(a.id)}
                    onToggle={(enabled) => update.mutate({ id: a.id, patch: { enabled } })}
                  />
                ))}
              </tbody>
            </table>
          </div>
        </section>
      ))}

      <GitHubAccounts />

      {(adding || editing) && catalog.data && (
        <AccountDialog
          catalog={catalog.data}
          account={editing}
          models={(models.data ?? []).filter((m: ModelEntry) => m.account_id === editing?.id)}
          onClose={() => {
            setAdding(false);
            setEditing(null);
          }}
          onAdded={(account) => void discover(account)}
        />
      )}

      <ConfirmDialog
        open={paidTest !== null}
        onClose={() => setPaidTest(null)}
        onConfirm={() => {
          const account = paidTest;
          setPaidTest(null);
          if (account) void runTest(account, true);
        }}
        title={tt("accounts.paidTestTitle")}
        confirmLabel={tt("accounts.paidTestConfirm")}
      >
        <p>{tt("accounts.paidTestBody", { name: paidTest?.display_name ?? "" })}</p>
      </ConfirmDialog>

      <ConfirmDialog
        open={removing !== null}
        onClose={() => setRemoving(null)}
        onConfirm={() => removing && remove.mutate(removing.id)}
        title={tt("accounts.removeTitle")}
        confirmLabel={tt("accounts.removeAccount")}
        danger
        busy={remove.isPending}
      >
        <p>
          <strong>{removing?.display_name}</strong> {tt("accounts.removeBody")}
        </p>
        <p>{tt("accounts.removeKept")}</p>
      </ConfirmDialog>
    </Page>
  );
}

interface RowProps {
  account: ProviderAccount;
  descriptor: ProviderDescriptor;
  modelCount: number;
  testing: boolean;
  onTest: () => void;
  onEdit: () => void;
  onRemove: () => void;
  onReset: () => void;
  onToggle: (enabled: boolean) => void;
}

function AccountRow({ account: a, descriptor, modelCount, testing, onTest, onEdit, onRemove, onReset, onToggle }: RowProps) {
  const endpoint = a.base_url ?? descriptor.default_base_url;
  const needsReset = a.health.status === "degraded" || a.health.status === "unavailable";
  return (
    <tr className={a.enabled ? undefined : "is-dim"}>
      <td>
        <div className="cell-stack">
          <span className="account-name">
            <span className="truncate">{a.display_name}</span>
            {a.account_group && <Badge title={tt("accounts.accountGroup")}>{a.account_group}</Badge>}
          </span>
          {a.default_model && <small className="truncate">{tt("accounts.prefers", { model: a.default_model })}</small>}
        </div>
      </td>
      <td>
        <div className="cell-stack">
          <span className="mono truncate selectable" title={endpoint ?? undefined}>
            {endpoint ?? (descriptor.protocol === "mock" ? tt("accounts.inProcess") : tt("accounts.noEndpoint"))}
          </span>
          <small>{keyStatus(a, descriptor)}</small>
        </div>
      </td>
      <td>
        <div className="cell-stack">
          <HealthStatusMark account={a} />
          <small className="selectable" title={a.health.last_error ?? undefined}>
            <HealthDetail health={a.health} />
          </small>
        </div>
      </td>
      <td className="col-num">{modelCount}</td>
      <td className="col-num">{a.priority}</td>
      <td className="col-num">{a.monthly_limit_usd == null ? <span className="faint">{tt("reviews.noneLower")}</span> : formatUsd(a.monthly_limit_usd)}</td>
      <td>
        <Switch compact checked={a.enabled} onChange={onToggle} label={a.enabled ? tt("accounts.disableName", { name: a.display_name }) : tt("accounts.enableName", { name: a.display_name })} />
      </td>
      <td>
        <div className="row-actions">
          <Button size="sm" icon={PlugZap} onClick={onTest} busy={testing} title={tt("accounts.testHint")} aria-describedby={`test-billing-${a.id}`}>
            {tt("accounts.test")}
          </Button>
          {needsReset && <IconButton icon={RotateCcw} label={tt("accounts.clearError")} onClick={onReset} />}
          <IconButton icon={Pencil} label={tt("org.editEmployee", { name: a.display_name })} onClick={onEdit} />
          <IconButton icon={Trash2} label={tt("accounts.removeName", { name: a.display_name })} onClick={onRemove} />
        </div>
        {/* Said before the owner clicks Test, as the gateway's test plan decides it: never "free" for a cloud provider. */}
        <small id={`test-billing-${a.id}`} className="faint">
          {testBillingText(plannedTestBilling(descriptor))}
        </small>
      </td>
    </tr>
  );
}

function keyStatus(a: ProviderAccount, d: ProviderDescriptor): string {
  if (a.has_secret) return tt("accounts.keyStored");
  if (d.requires_api_key) return tt("accounts.keyMissing");
  return tt("accounts.noKeyRequired");
}
