/**
 * One account, opened: health, connection test, enable/disable, billing
 * facts, remaining credits, rate limits, spending cap and models.
 */
import { CircleAlert, CircleCheck, Pencil, PlugZap, Trash2 } from "lucide-react";
import { useEffect, useId, useState, type FormEvent } from "react";
import { Button, Status, Switch, cx } from "@/components/ui";
import { announce } from "@/lib/announce";
import { formatRelative } from "@/lib/format";
import { formatNumber, useT } from "@/lib/i18n";
import { BillingFacts } from "./BillingFacts";
import {
  accountHealth,
  balanceText,
  modelLimitText,
  parseMaxTokens,
  parseSpendCap,
  rateLimitRows,
  rateLimitSourceText,
  spendCapView,
  testCostNote,
  testResultText,
} from "./logic";
import type { AccountModel, BalanceReport, ConnectionTestResult, ProviderAccount, ProviderDashboardApi, ProviderInfo, RateLimitReport } from "./types";

/** Runs a change, reports failure in a toast, reloads accounts. Resolves to whether it worked. */
export type RunAction = (failTitle: string, action: () => Promise<unknown>, done?: string) => Promise<boolean>;

type Async<T> = { status: "loading" } | { status: "error"; message: string } | { status: "ready"; value: T };

export interface AccountDetailsProps {
  api: ProviderDashboardApi;
  provider: ProviderInfo;
  account: ProviderAccount;
  now?: Date;
  onEdit: () => void;
  onRemove: () => void;
  run: RunAction;
  /** Rendering tests: skip the fetches and show these. */
  initialBalance?: BalanceReport;
  initialLimits?: RateLimitReport;
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function AccountDetails({ api, provider, account, now, onEdit, onRemove, run, initialBalance, initialLimits }: AccountDetailsProps) {
  const t = useT();
  const health = accountHealth(account, now);
  const cost = testCostNote(provider.test_billing, account.connection, provider.vendor_login?.app_name ?? null);
  const [balance, setBalance] = useState<Async<BalanceReport>>(
    initialBalance ? { status: "ready", value: initialBalance } : provider.balance_api ? { status: "loading" } : { status: "ready", value: { kind: "not_available" } },
  );
  const [limits, setLimits] = useState<Async<RateLimitReport>>(initialLimits ? { status: "ready", value: initialLimits } : { status: "loading" });
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<ConnectionTestResult | null>(null);

  useEffect(() => {
    let live = true;
    if (provider.balance_api && !initialBalance) {
      api.getBalance(account.id).then(
        (value) => live && setBalance({ status: "ready", value }),
        (e: unknown) => live && setBalance({ status: "error", message: errorText(e) }),
      );
    }
    if (!initialLimits) {
      api.getRateLimits(account.id).then(
        (value) => live && setLimits({ status: "ready", value }),
        (e: unknown) => live && setLimits({ status: "error", message: errorText(e) }),
      );
    }
    return () => {
      live = false;
    };
  }, [api, account.id, provider.balance_api, initialBalance, initialLimits]);

  const runTest = async () => {
    setTesting(true);
    setTest(null);
    let result: ConnectionTestResult;
    try {
      result = await api.testConnection(account.id);
    } catch (e) {
      result = { ok: false, billing: null, billing_note: null, sent_chat_request: null, models_found: null, latency_ms: null, failure_kind: null, message: errorText(e) };
    }
    setTest(result);
    setTesting(false);
    // The result appears in the same render as its box, so it is spoken through the app's persistent live region.
    announce(t("providerDashboard.namedResult", { name: account.display_name, result: testResultText(result) }));
    // Health changes after a test.
    void run(t("providerDashboard.refreshAccountError"), async () => {});
  };

  const limitRows = limits.status === "ready" ? rateLimitRows(limits.value, now) : [];

  return (
    <div className="pd-details">
      <div className="pd-health">
        <Status tone={health.tone}>{health.label}</Status>
        {health.detail && <p className="pd-muted selectable">{health.detail}</p>}
        <p className="pd-faint">
          {t("providerDashboard.lastSuccess", { when: formatRelative(account.health.last_success_at, now) })}
          {account.health.last_error_at && <> · {t("providerDashboard.lastProblem", { when: formatRelative(account.health.last_error_at, now) })}</>}
        </p>
      </div>

      <div className="pd-actions">
        <div className="pd-test">
          <Button size="sm" icon={PlugZap} busy={testing} onClick={() => void runTest()} aria-describedby={`pd-cost-${account.id}`}>
            {t("providerDashboard.testConnection")}
          </Button>
          <p id={`pd-cost-${account.id}`} className={cx("pd-cost", cost.costs && "pd-cost-paid")}>
            {cost.text}
          </p>
        </div>
        <Switch
          checked={account.enabled}
          label={t("providerDashboard.useConnection")}
          onChange={(enabled) => void run(enabled ? t("providerDashboard.enableAccountError") : t("providerDashboard.disableAccountError"), () => api.updateAccount(account.id, { enabled }))}
        />
        <span className="pd-spacer" />
        <Button size="sm" variant="ghost" icon={Pencil} onClick={onEdit}>
          {t("providerDashboard.edit")}
        </Button>
        <Button size="sm" variant="danger-quiet" icon={Trash2} onClick={onRemove}>
          {t("providerDashboard.remove")}
        </Button>
      </div>

      {test && (
        <div className={cx("pd-test-result", test.ok ? "pd-test-ok" : "pd-test-fail")}>
          {test.ok ? <CircleCheck size={14} aria-hidden /> : <CircleAlert size={14} aria-hidden />}
          <span className="selectable">{testResultText(test)}</span>
        </div>
      )}

      <dl className="dl pd-facts">
        <dt>{t("providerDashboard.freeOrPaid")}</dt>
        <dd>
          <BillingFacts claims={provider.billing} />
        </dd>

        <dt>{t("providerDashboard.remainingCredits")}</dt>
        <dd>
          {balance.status === "loading" && <span className="pd-muted">{t("providerDashboard.checking")}</span>}
          {balance.status === "error" && <span className="pd-error">{t("providerDashboard.couldNotCheck", { message: balance.message })}</span>}
          {balance.status === "ready" && (
            <span className={cx(balance.value.kind === "not_available" && "pd-muted")}>
              {balanceText(provider, balance.value)}
              {balance.value.kind === "balance" && <span className="pd-faint"> · {t("providerDashboard.checkedOn", { date: formatRelative(balance.value.fetched_at, now) })}</span>}
            </span>
          )}
        </dd>

        <dt>{t("providerDashboard.rateLimits")}</dt>
        <dd>
          {limits.status === "loading" && <span className="pd-muted">{t("providerDashboard.checking")}</span>}
          {limits.status === "error" && <span className="pd-error">{t("providerDashboard.couldNotCheck", { message: limits.message })}</span>}
          {limits.status === "ready" && limitRows.length === 0 && <span className="pd-muted">{t("providerDashboard.notPublished")}</span>}
          {limits.status === "ready" && limitRows.length > 0 && (
            <>
              <ul className="pd-limits">
                {limitRows.map((r) => (
                  <li key={r.label}>
                    <span className="pd-muted">{r.label}</span> <span className="num">{r.value}</span>
                  </li>
                ))}
              </ul>
              <p className="pd-faint">
                {rateLimitSourceText(limits.value)}
                {limits.value.source_url && (
                  <>
                    {" "}
                    <a className="pd-link" href={limits.value.source_url} target="_blank" rel="noreferrer noopener">
                      {t("providerDashboard.source")}
                    </a>
                  </>
                )}
              </p>
            </>
          )}
        </dd>

        <dt>{t("providerDashboard.monthlyCap")}</dt>
        <dd>
          {account.connection === "subscription" ? (
            <span className="pd-muted">{spendCapView(account).text}</span>
          ) : (
          <SpendCap account={account} onSave={(cap) => run(t("providerDashboard.capSaveError"), () => api.setSpendCap(account.id, cap), cap == null ? t("providerDashboard.capRemoved") : t("providerDashboard.capSaved"))} />
          )}
        </dd>
      </dl>

      <ModelList api={api} account={account} run={run} />
    </div>
  );
}

function SpendCap({ account, onSave }: { account: ProviderAccount; onSave: (cap: number | null) => Promise<boolean> }) {
  const t = useT();
  const view = spendCapView(account);
  const [text, setText] = useState(account.monthly_limit_usd != null ? String(account.monthly_limit_usd) : "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = useId();
  const parsed = parseSpendCap(text);
  const changed = parsed !== "invalid" && parsed !== account.monthly_limit_usd;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (parsed === "invalid") {
      setError(t("providerDashboard.form.badCap"));
      return;
    }
    setError(null);
    setBusy(true);
    await onSave(parsed);
    setBusy(false);
  };

  return (
    <div className="pd-cap">
      <span className={cx(view.tone !== "neutral" && `tone-${view.tone}`)}>{view.text}</span>
      {view.used != null && (
        <span className="pd-bar" role="img" aria-label={t("providerDashboard.capUsed", { percent: formatNumber(view.used, { style: "percent", maximumFractionDigits: 0 }) })}>
          <span className={cx("pd-bar-fill", `pd-bar-${view.tone}`)} style={{ width: `${Math.round(view.used * 100)}%` }} />
        </span>
      )}
      <form className="pd-inline-form" onSubmit={(e) => void submit(e)}>
        <span className="pd-prefix" aria-hidden>
          $
        </span>
        <input className="input pd-num-input" inputMode="decimal" aria-label={t("providerDashboard.capInputLabel")} placeholder={t("providerDashboard.cap.none")} value={text} aria-invalid={error ? true : undefined} aria-describedby={error ? `${id}-error ${id}-hint` : `${id}-hint`} onChange={(e) => setText(e.target.value)} />
        <Button size="sm" type="submit" disabled={!changed} busy={busy}>
          {t("providerDashboard.saveCap")}
        </Button>
      </form>
      {/* Always rendered: a polite live region must exist before its text. */}
      <p className="field-error" id={`${id}-error`} aria-live="polite">
        {error ?? ""}
      </p>
      <p className="pd-faint" id={`${id}-hint`}>{t("providerDashboard.capHint")}</p>
    </div>
  );
}

function ModelList({ api, account, run }: { api: ProviderDashboardApi; account: ProviderAccount; run: RunAction }) {
  const t = useT();
  if (account.models.length === 0) {
    return <p className="pd-muted">{t("providerDashboard.noModels")}</p>;
  }
  const enabled = account.models.filter((m) => m.enabled).length;
  return (
    <section className="pd-models" aria-label={t("providerDashboard.modelsOn", { name: account.display_name })}>
      <header className="pd-models-head">
        <h4>{t("providerDashboard.models")}</h4>
        <span className="pd-muted">
          {t("providerDashboard.enabledCount", { enabled, total: account.models.length })}
        </span>
      </header>
      <div className="table-wrap">
        <table className="table pd-model-table">
          <thead>
            <tr>
              <th scope="col">{t("providerDashboard.model")}</th>
              <th scope="col">{t("providerDashboard.use")}</th>
              <th scope="col">{t("providerDashboard.maxTokens")}</th>
            </tr>
          </thead>
          <tbody>
            {account.models.map((m) => (
              <ModelRow key={m.model_id} model={m} onEnabled={(on) => run(on ? t("providerDashboard.enableModelError") : t("providerDashboard.disableModelError"), () => api.setModelEnabled(account.id, m.model_id, on))} onLimit={(max) => run(t("providerDashboard.limitSaveError"), () => api.setModelLimits(account.id, m.model_id, { max_tokens_per_request: max }), t("providerDashboard.limitSaved"))} />
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function ModelRow({ model, onEnabled, onLimit }: { model: AccountModel; onEnabled: (on: boolean) => Promise<boolean>; onLimit: (max: number | null) => Promise<boolean> }) {
  const t = useT();
  const [text, setText] = useState(model.max_tokens_per_request != null ? String(model.max_tokens_per_request) : "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = useId();
  const parsed = parseMaxTokens(text, model.provider_max_output_tokens);
  const changed = "value" in parsed && parsed.value !== model.max_tokens_per_request;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if ("error" in parsed) {
      setError(parsed.error);
      return;
    }
    setError(null);
    setBusy(true);
    await onLimit(parsed.value);
    setBusy(false);
  };

  return (
    <tr className={cx(!model.enabled && "pd-model-off")}>
      <td>
        <div className="cell-stack">
          <span>{model.display_name}</span>
          <span className="mono pd-faint">
            {model.model_id}
            {!model.available && ` · ${t("providerDashboard.notListed")}`}
          </span>
        </div>
      </td>
      <td>
        <Switch compact checked={model.enabled} label={t("providerDashboard.useModel", { name: model.display_name })} onChange={(on) => void onEnabled(on)} />
      </td>
      <td>
        <form className="pd-inline-form" onSubmit={(e) => void submit(e)}>
          <input
            className="input pd-num-input"
            inputMode="numeric"
            aria-label={t("providerDashboard.maxTokensFor", { name: model.display_name })}
            placeholder={model.provider_max_output_tokens != null ? t("providerDashboard.upTo", { max: formatNumber(model.provider_max_output_tokens) }) : t("providerDashboard.providersLimit")}
            value={text}
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${id}-error` : `${id}-hint`}
            onChange={(e) => setText(e.target.value)}
          />
          <Button size="sm" type="submit" disabled={!changed} busy={busy}>
            {t("providerDashboard.save")}
          </Button>
        </form>
        <p className="field-error" id={`${id}-error`} aria-live="polite">
          {error ?? ""}
        </p>
        {!error && (
          <p className="pd-faint" id={`${id}-hint`}>
            {modelLimitText(model)}
          </p>
        )}
      </td>
    </tr>
  );
}
