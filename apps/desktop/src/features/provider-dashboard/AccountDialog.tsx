/**
 * Add or edit one connection of one vendor. Adding starts with the kind:
 * "API key", "Sign in with your account" or "Local model". Each kind shows
 * only the fields it needs: API key, base URL, region or site, Cloudflare
 * account id, monthly spending cap; or, for a sign-in, the vendor app's
 * status with "Sign in" and "Install app".
 *
 * Every field shown is saved. Region and Cloudflare account id are saved as
 * the account's address (`base_url`). Azure deployment names have no field
 * in the gateway yet, so the form says so instead of offering an input that
 * would be dropped.
 *
 * The API key is typed into an uncontrolled password field. It is read once
 * at submit, the field is cleared at the same moment, and the key goes to the
 * adapter. It is never put in React state, never logged and never shown again.
 */
import { AlertTriangle, Download, ExternalLink, KeyRound, Lock, LogIn } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field, Status, cx } from "@/components/ui";
import { localizeFields, t as translate, useT } from "@/lib/i18n";
import { BillingFacts } from "./BillingFacts";
import {
  CONNECTION_LABEL,
  LOGIN_STATE_LABEL,
  LOGIN_STATE_TONE,
  buildNewAccount,
  buildNewSubscription,
  buildPatch,
  connectionOptions,
  emptyForm,
  hasErrors,
  loginReady,
  shows,
  subscriptionBanner,
  validateAccountForm,
  vendorLoginText,
  type AccountForm,
} from "./logic";
import type { ConnectionKind, ProviderAccount, ProviderDashboardApi, ProviderInfo, ProviderKind, VendorLoginStatus } from "./types";

/** How often, and for how long, the sign-in state is asked again after "Sign in" opened the vendor's window. */
const LOGIN_POLL_MS = 3000;
const LOGIN_POLL_LIMIT_MS = 5 * 60 * 1000;

export interface AccountDialogProps {
  api: ProviderDashboardApi;
  provider: ProviderInfo;
  /** The connection being edited, or `null` to add one. */
  account: ProviderAccount | null;
  onClose: () => void;
  onSaved: (account: ProviderAccount, added: boolean) => void;
  /** Installs the vendor's app. "Install app" is hidden without it. */
  onInstallPrereq?: (kind: ProviderKind, appName: string) => void;
  /** Rendering tests: the sign-in status to show without asking the adapter. */
  initialLoginStatus?: VendorLoginStatus;
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

const KIND_HINT: Record<ConnectionKind, string> = {
  api_key: "A key you get on the AI service's website and pay for there.",
  subscription: "Your own subscription, through the company's official app.",
  local: "A model server on this computer or your network.",
};
localizeFields(KIND_HINT, "providerDashboard.kindHint", ["api_key", "subscription", "local"]);

export function AccountDialog({ api, provider, account, onClose, onSaved, onInstallPrereq, initialLoginStatus }: AccountDialogProps) {
  const t = useT();
  const s = provider.setup;
  const [form, setForm] = useState<AccountForm>(() => emptyForm(provider, account));
  const keyRef = useRef<HTMLInputElement>(null);
  /** Whether the key field has text. The key itself is not kept. */
  const [keyEntered, setKeyEntered] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const options = connectionOptions(provider);
  const isLogin = form.connection === "subscription";
  /** Region and Cloudflare id make the address; a typed base URL is offered only otherwise. */
  const showsBaseUrl = shows(s.base_url) && s.regions.length === 0 && !shows(s.cloudflare_account_id);
  const banner = subscriptionBanner(provider);

  const errors = useMemo(() => validateAccountForm(form, provider, { account, keyEntered }), [form, provider, account, keyEntered]);
  const shown = submitted ? errors : {};
  const set = (key: keyof AccountForm) => (e: { target: { value: string } }) => setForm((f) => ({ ...f, [key]: e.target.value }));

  const login = useVendorLogin(api, provider.vendor_login?.agent_id ?? null, isLogin, initialLoginStatus);
  const signedIn = login.status != null && loginReady(login.status.state);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    setFailure(null);
    if (hasErrors(errors)) return;
    if (isLogin && !account && !signedIn) {
      setFailure(t("providerDashboard.signInFirst", { app: provider.vendor_login?.app_name ?? t("providerDashboard.vendorApp") }));
      return;
    }
    // Read the key once and clear the field before anything else happens.
    const field = keyRef.current;
    const key = !isLogin && field?.value ? field.value : null;
    if (field) field.value = "";
    setKeyEntered(false);
    setBusy(true);
    try {
      if (account) onSaved(await api.updateAccount(account.id, buildPatch(form, provider, account, key)), false);
      else if (isLogin) {
        const sub = buildNewSubscription(form, provider);
        if (!sub) throw new Error(`${provider.name} has no app to sign in with.`);
        onSaved(await api.addSubscription(sub), true);
      } else onSaved(await api.addAccount(buildNewAccount(form, provider, key)), true);
    } catch (err) {
      setFailure(errorText(err));
      setBusy(false);
    }
  };

  const keyHint = account
    ? account.has_secret
      ? t("providerDashboard.keySaved")
      : t("providerDashboard.noKeySaved")
    : t("providerDashboard.keySentOnce");

  return (
    <Dialog
      open
      onClose={onClose}
      title={account ? t("providerDashboard.editTitle", { name: account.display_name }) : t("providerDashboard.connectTitle", { name: provider.name })}
      description={account ? CONNECTION_LABEL[account.connection] : t("providerDashboard.connectDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="pd-account-form" busy={busy} disabled={isLogin && !account && !signedIn}>
            {account ? t("providerDashboard.save") : t("providerDashboard.addConnection")}
          </Button>
        </>
      }
    >
      <form id="pd-account-form" className="form pd-form" onSubmit={(e) => void submit(e)} noValidate autoComplete="off">
        {!account && options.length > 1 && (
          <fieldset className="pd-kinds" aria-describedby={shown.connection ? "pd-connection-error" : undefined}>
            <legend className="field-label">{t("providerDashboard.howToConnect")}</legend>
            {options.map((o) => (
              <label key={o.kind} className={cx("pd-kind", form.connection === o.kind && "is-selected", o.disabled && "is-disabled")}>
                <input type="radio" name="pd-connection" value={o.kind} checked={form.connection === o.kind} disabled={o.disabled} aria-invalid={shown.connection ? true : undefined} onChange={() => setForm((f) => ({ ...f, connection: o.kind }))} />
                <span className="pd-kind-text">
                  <span className="pd-kind-label">{o.label}</span>
                  <span className="pd-faint">{o.disabled ? o.reason : KIND_HINT[o.kind]}</span>
                  {o.disabled && provider.vendor_login?.terms_source && <span className="pd-faint selectable">{t("providerDashboard.sourceIs", { source: provider.vendor_login.terms_source })}</span>}
                </span>
              </label>
            ))}
            <p className="field-error" id="pd-connection-error" aria-live="polite">
              {shown.connection ?? ""}
            </p>
          </fieldset>
        )}

        {!isLogin && banner && (
          <div className="pd-warning" role="note">
            <AlertTriangle size={14} aria-hidden />
            <p>
              <strong>{t("providerDashboard.notChatSubscription")}</strong> {banner}
            </p>
          </div>
        )}

        <Field label={t("providerDashboard.connectionName")} error={shown.displayName} hint={t("providerDashboard.connectionNameHint")}>
          {(p) => <input className="input" {...p} value={form.displayName} onChange={set("displayName")} autoFocus />}
        </Field>

        {isLogin && (
          <section className="pd-login" aria-label={t("providerDashboard.connection.subscription")}>
            <p className="pd-login-promise">
              <Lock size={12} aria-hidden /> {vendorLoginText(provider)}
            </p>
            <div className="pd-login-row">
              {login.status ? (
                <Status tone={LOGIN_STATE_TONE[login.status.state]}>{LOGIN_STATE_LABEL[login.status.state]}</Status>
              ) : login.error ? (
                <span className="pd-error">{t("providerDashboard.couldNotCheck", { message: login.error })}</span>
              ) : (
                <span className="pd-muted">{t("providerDashboard.checking")}</span>
              )}
              <span className="pd-spacer" />
              {login.status?.state === "app_not_installed" && onInstallPrereq && provider.vendor_login && (
                <Button size="sm" icon={Download} onClick={() => onInstallPrereq(provider.kind, provider.vendor_login!.app_name)}>
                  {t("providerDashboard.installApp")}
                </Button>
              )}
              <Button
                size="sm"
                variant={signedIn ? "secondary" : "primary"}
                icon={LogIn}
                busy={login.busy}
                disabled={login.status?.state === "app_not_installed" || login.status?.state === "not_allowed"}
                onClick={() => void login.start()}
              >
                {signedIn ? t("providerDashboard.signInAgain") : t("providerDashboard.signIn")}
              </Button>
            </div>
            {login.waiting && <p className="pd-faint">{t("providerDashboard.finishSignIn")}</p>}
            {login.status?.state === "app_not_installed" && (
              <p className="pd-faint">
                {t("providerDashboard.appNotInstalled", { app: provider.vendor_login?.app_name ?? t("providerDashboard.vendorAppCap") })}
              </p>
            )}
            {login.status?.message && <p className="pd-faint selectable">{login.status.message}</p>}
          </section>
        )}

        {!isLogin && shows(s.api_key) && form.connection === "api_key" && (
          <Field
            label={account ? t("providerDashboard.replaceKey") : t("providerDashboard.connection.api_key")}
            optional={s.api_key === "optional" || account != null}
            error={shown.apiKey}
            hint={
              <>
                <Lock size={11} aria-hidden /> {keyHint} {t("providerDashboard.keyNotSubscription")}
                {s.api_key_page_url && (
                  <>
                    {" "}
                    <a className="pd-link" href={s.api_key_page_url} target="_blank" rel="noreferrer noopener">
                      {t("providerDashboard.whereToCreate")}
                      <ExternalLink size={11} aria-hidden />
                    </a>
                  </>
                )}
              </>
            }
          >
            {(p) => (
              <span className="pd-key">
                <KeyRound size={14} aria-hidden />
                <input
                  {...p}
                  ref={keyRef}
                  className="input mono"
                  type="password"
                  name="pd-api-key"
                  autoComplete="new-password"
                  spellCheck={false}
                  autoCapitalize="off"
                  autoCorrect="off"
                  onInput={(e) => setKeyEntered(e.currentTarget.value.length > 0)}
                />
              </span>
            )}
          </Field>
        )}

        {!isLogin && showsBaseUrl && (
          <Field label={t("providerDashboard.baseUrl")} optional={s.base_url === "optional"} error={shown.baseUrl} hint={provider.default_base_url ? t("providerDashboard.baseUrlDefault", { url: provider.default_base_url }) : t("providerDashboard.baseUrlHint")}>
            {(p) => <input className="input mono" {...p} value={form.baseUrl} onChange={set("baseUrl")} placeholder={provider.default_base_url ?? "https://"} spellCheck={false} />}
          </Field>
        )}

        {!isLogin && s.regions.length > 0 && (
          <Field label={s.region_label ?? t("providerDashboard.regionLabel")} error={shown.region}>
            {(p) => (
              <select className="select" {...p} value={form.region} onChange={set("region")}>
                {s.regions.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}

        {!isLogin && shows(s.azure_deployments) && (
          <div className="pd-warning" role="note">
            <AlertTriangle size={14} aria-hidden />
            <p>
              <strong>{t("providerDashboard.azureTitle")}</strong> {t("providerDashboard.azureBody")}
            </p>
          </div>
        )}

        {!isLogin && shows(s.cloudflare_account_id) && (
          <Field label={t("providerDashboard.cfLabel")} optional={s.cloudflare_account_id === "optional"} error={shown.cloudflareAccountId} hint={t("providerDashboard.cfHint")}>
            {(p) => <input className="input mono" {...p} value={form.cloudflareAccountId} onChange={set("cloudflareAccountId")} spellCheck={false} />}
          </Field>
        )}

        {form.connection === "api_key" && !provider.local && (
          <Field label={t("providerDashboard.capFieldLabel")} optional error={shown.monthlyLimit} hint={t("providerDashboard.capFieldHint")}>
            {(p) => <input className="input" inputMode="decimal" {...p} value={form.monthlyLimit} onChange={set("monthlyLimit")} placeholder={t("providerDashboard.cap.none")} />}
          </Field>
        )}

        {!account && !isLogin && provider.billing.length > 0 && (
          <div className="pd-form-billing">
            <span className="field-label">{t("providerDashboard.whatDocumented")}</span>
            <BillingFacts claims={provider.billing} />
          </div>
        )}

        {failure && (
          <p className="field-error selectable" role="alert">
            {failure} {!isLogin && form.connection === "api_key" && shows(s.api_key) && t("providerDashboard.keyCleared")}
          </p>
        )}
      </form>
    </Dialog>
  );
}

/**
 * The vendor app's sign-in status, asked when the sign-in option is chosen.
 * "Sign in" only opens the vendor's window; the state is then asked again
 * every few seconds until the app reports a sign-in (or five minutes pass).
 */
function useVendorLogin(api: ProviderDashboardApi, agentId: string | null, active: boolean, initial?: VendorLoginStatus) {
  const [status, setStatus] = useState<VendorLoginStatus | null>(initial ?? null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [waitingSince, setWaitingSince] = useState<number | null>(null);

  useEffect(() => {
    if (!active || initial) return;
    if (!agentId) {
      setError(translate("providerDashboard.noApp"));
      return;
    }
    let live = true;
    setError(null);
    api.vendorLoginStatus(agentId).then(
      (s) => live && setStatus(s),
      (e: unknown) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [api, agentId, active, initial]);

  useEffect(() => {
    if (waitingSince == null || !agentId || !active) return;
    let live = true;
    const timer = setInterval(() => {
      if (Date.now() - waitingSince > LOGIN_POLL_LIMIT_MS) {
        setWaitingSince(null);
        return;
      }
      api.vendorLoginStatus(agentId).then(
        (s) => {
          if (!live) return;
          setStatus(s);
          if (loginReady(s.state)) setWaitingSince(null);
        },
        (e: unknown) => live && setError(errorText(e)),
      );
    }, LOGIN_POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [api, agentId, active, waitingSince]);

  const start = async () => {
    if (!agentId) return;
    setBusy(true);
    setError(null);
    try {
      await api.startVendorLogin(agentId);
      setWaitingSince(Date.now());
    } catch (e) {
      setError(errorText(e));
    }
    setBusy(false);
  };

  return { status, error, busy, waiting: waitingSince != null, start };
}
