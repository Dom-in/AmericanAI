import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { useAppActions } from "@/app/actions";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, ErrorState, Page, Section, Skeleton } from "@/components/ui";
import { ChatGptSignIn } from "@/features/chatgpt-sign-in";
import { atLimit, isLocked, isUsable } from "@/features/chatgpt-sign-in/planAccount";
import { useChatGptAccounts } from "@/features/chatgpt-sign-in/useChatGptAccounts";
import { isListed, stageOf } from "@/features/external-agents/vendorSignInLogic";
import { api, toAppError, type AccountPatch, type ModelEntry, type ProviderAccount } from "@/lib/api";
import { connectionApi, needsPaidConsent, testBillingText } from "@/lib/api-connection";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { useAccounts, useCatalog, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { GitHubMoved } from "@/features/github-account/GitHubMoved";
import { AccountDialog } from "./AccountDialog";
import { AccountItem } from "./AccountItem";
import { ConnectWays } from "./ConnectWays";
import { FreeKeyDialog } from "./FreeKeyDialog";
import { testThenList } from "./testFlow";
import { ConnectedSignIns, useClaudeAccounts } from "./SignInCards";
import { t as tt } from "@/lib/i18n";
import "./accounts.css";

/** Bring the ways to connect into view, and the keyboard with them. */
function showWays(el: HTMLElement | null) {
  el?.scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
  el?.focus({ preventScroll: true });
}

/** "Connect an AI": what is connected and whether it works, then the ways to connect another. */
export function AccountsPage() {
  const catalog = useCatalog();
  const accounts = useAccounts();
  const models = useModels();
  const actions = useAppActions();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const [adding, setAdding] = useState(false);
  const [freeKey, setFreeKey] = useState(false);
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
      const copy = failureCopy(err.providerKind, err.message);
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
      const report = await testThenList({
        test: () => connectionApi.test(account.id, { allow_paid_chat: allowPaidChat }),
        list: () => api.modelsDiscover(account.id),
        refresh: () => client.invalidateQueries({ queryKey: queryKeys.models }),
      });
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

  // Catalogue order, so accounts of one service stay together.
  const rows = useMemo(() => {
    const list = accounts.data ?? [];
    return (catalog.data ?? []).flatMap((descriptor) => list.filter((a) => a.provider === descriptor.kind).map((account) => ({ account, descriptor })));
  }, [catalog.data, accounts.data]);

  // The owner's own Claude accounts count as connected, like keys do. ChatGPT accounts are among the rows.
  const claude = useClaudeAccounts();
  const claudeListed = (claude.data ?? []).filter(isListed);
  const plans = useChatGptAccounts();
  const chatgpt = (plans.data?.length ?? 0) > 0;
  const listed = rows.length > 0 || claudeListed.length > 0 || chatgpt;
  // An account that waits for its sign-in, that OpenAI does not let us use, or whose state is not known is listed but not counted.
  const usablePlans = new Set((plans.data ?? []).filter(isUsable).map((a) => a.account_id));
  const isPlan = (a: ProviderAccount) => a.provider === "chat_gpt_plan";
  const planLimited = atLimit(plans.data ?? []);
  const connected = rows.filter((r) => !isPlan(r.account) || usablePlans.has(r.account.id)).length + claudeListed.filter((v) => stageOf(v) === "connected").length;
  const ways = useRef<HTMLDivElement>(null);

  const loading = accounts.isPending || catalog.isPending;
  const error = accounts.error ?? catalog.error;

  return (
    <Page
      title={tt("connectAi.title")}
      description={tt("connectAi.description")}
      actions={
        listed && (
          <Button variant="primary" icon={Plus} onClick={() => showWays(ways.current)}>
            {tt("accounts.addAccount")}
          </Button>
        )
      }
    >
      {error && (
        <ErrorState
          error={error}
          title={tt("accounts.loadFailed")}
          onRetry={() => {
            void accounts.refetch();
            void catalog.refetch();
          }}
        />
      )}
      {loading && !error && <Skeleton lines={4} />}

      {!loading && !error && listed && (
        <Section title={tt("connectAi.connected")} count={connected}>
          <ConnectedSignIns claude={claudeListed} chatgpt={chatgpt} otherWays={{ onFreeKey: () => setFreeKey(true), onLocal: () => navigate("/local") }} />
          {rows.length > 0 && (
            <ul className="account-list">
              {rows.map(({ account: a, descriptor }) => (
                <AccountItem
                  key={a.id}
                  account={a}
                  descriptor={descriptor}
                  modelCount={modelCounts.get(a.id) ?? 0}
                  testing={testing.has(a.id)}
                  onTest={() => void test(a)}
                  onEdit={() => setEditing(a)}
                  onRemove={() => setRemoving(a)}
                  onReset={() => resetHealth.mutate(a.id)}
                  // Switching one ChatGPT account on switches the other off: not a way around a limit.
                  locked={(plans.data ?? []).some((p) => p.account_id === a.id && isLocked(p, plans.data ?? []))}
                  onToggle={(enabled) => update.mutate({ id: a.id, patch: { enabled } })}
                />
              ))}
            </ul>
          )}
        </Section>
      )}

      {!loading && !error && (
        <div ref={ways} tabIndex={-1} className="connect-ways-anchor">
          <ConnectWays
            connected={connected > 0}
            claude={claudeListed.some((v) => v.account_of === null)}
            anotherClaude={claudeListed.length > 0}
            chatgpt={chatgpt}
            anotherChatgpt={chatgpt && !planLimited}
            onEnterKey={() => setAdding(true)}
            onFreeKey={() => setFreeKey(true)}
            onPractice={() => void actions.addMockAccount()}
          />
        </div>
      )}

      <GitHubMoved />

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
          signIn={<ChatGptSignIn compact onConnected={() => setAdding(false)} />}
        />
      )}

      {freeKey && (
        <FreeKeyDialog
          onClose={() => setFreeKey(false)}
          onAdded={(account) => {
            void client.invalidateQueries({ queryKey: queryKeys.accounts });
            void discover(account);
          }}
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
