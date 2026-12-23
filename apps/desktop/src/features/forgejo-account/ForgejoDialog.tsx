/**
 * "Connect Forgejo": the server's address, Forgejo's own page for making a token, the token, then
 * what it can do. With `check` it shows what the last check of a connected account found; with
 * `replace` the new token takes over that account on its own server.
 *
 * As for GitHub (GitHubDialog), the token is never in React state, a query or a mutation: it stays
 * in the password field until Rust has accepted it, and the field goes away with the form.
 */
import { useQueryClient } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { forgejoApi, type ForgejoRefusal, type ForgejoTokensFor } from "@/lib/api-forgejo-account";
import type { AccountAccess, GitAccount } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { AccessReport, needsChange } from "../github-account/AccessReport";
import { refreshGithub } from "../github-account/refresh";
import "../github-account/github-account.css";
import { addressProblem } from "./logic";

const FORM_ID = "forgejo-token-form";
/** Shown as an example in every language: a server name. */
const EXAMPLE_SERVER = "https://codeberg.org";

export function openForgejoTokens(of: ForgejoTokensFor, failed: string) {
  forgejoApi.openTokens(of).catch((e: unknown) => toast("error", failed, e instanceof Error ? e.message : String(e)));
}

interface Props {
  check?: GitAccount | undefined;
  replace?: GitAccount | undefined;
  onClose: () => void;
}

export function ForgejoDialog({ check, replace, onClose }: Props) {
  const t = useT();
  const client = useQueryClient();
  const [account, setAccount] = useState<GitAccount | null>(check ?? null);
  const [access, setAccess] = useState<AccountAccess | null>(null);
  const [checking, setChecking] = useState(check !== undefined);
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async (read: Promise<AccountAccess | null>) => {
    setChecking(true);
    setError(null);
    try {
      setAccess(await read);
    } catch (e) {
      setError(e);
    } finally {
      setChecking(false);
    }
  }, []);

  // Opening shows the saved result; the server is asked only on "Check again".
  const checkId = check?.id;
  useEffect(() => {
    if (checkId) void load(forgejoApi.savedAccess(checkId));
  }, [checkId, load]);

  if (!account) {
    return (
      <Dialog
        open
        onClose={onClose}
        title={replace ? t("githubAccount.replaceTitle", { name: replace.display_name }) : t("forgejoAccount.connect")}
        description={t("forgejoAccount.connectDesc")}
        footer={
          <>
            <Button variant="ghost" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" form={FORM_ID} busy={busy}>
              {t("forgejoAccount.submit")}
            </Button>
          </>
        }
      >
        <ForgejoTokenForm
          replace={replace}
          busy={busy}
          onBusy={setBusy}
          onConnected={(next, reach) => {
            setAccount(next);
            setAccess(reach);
            refreshGithub(client);
          }}
        />
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("githubAccount.connectedAs", { name: account.login ?? account.display_name })}
      footer={
        <>
          {(check || error !== null || !access || needsChange(access)) && (
            <Button onClick={() => void load(forgejoApi.access(account.id))} busy={checking}>
              {t("githubAccount.checkAgain")}
            </Button>
          )}
          <Button variant="primary" onClick={onClose} data-autofocus>
            {t("githubAccount.done")}
          </Button>
        </>
      }
    >
      {checking && !access && <Skeleton lines={4} />}
      {error !== null && <ErrorState compact error={error} title={t("githubAccount.checkFailed")} />}
      {!checking && error === null && !access && <p>{t("githubAccount.notChecked")}</p>}
      {access && <AccessReport access={access} provider="forgejo" />}
      {access && needsChange(access) && (
        <div className="gh-fix">
          <p>{t("forgejoAccount.fixHow")}</p>
          <Button icon={ExternalLink} onClick={() => openForgejoTokens({ for: "account", account_id: account.id }, t("githubAccount.openFailed"))}>
            {t("forgejoAccount.openTokens")}
          </Button>
        </div>
      )}
    </Dialog>
  );
}

interface FormProps {
  replace?: GitAccount | undefined;
  busy: boolean;
  onBusy: (busy: boolean) => void;
  onConnected: (account: GitAccount, access: AccountAccess | null) => void;
}

type Problem = ForgejoRefusal | "empty" | "address_empty" | "not_secure";

/** The three steps: the server, a token made there, the token here. Exported for tests. */
export function ForgejoTokenForm({ replace, busy, onBusy, onConnected }: FormProps) {
  const t = useT();
  const field = useRef<HTMLInputElement>(null);
  // The address is not a secret; it may live in state.
  const [address, setAddress] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const [error, setError] = useState<unknown>(null);
  const addressOff = replace ? null : addressProblem(address);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const input = field.current;
    if (!input || busy) return;
    setError(null);
    if (addressOff) return setProblem(addressOff === "empty" ? "address_empty" : "not_secure");
    if (!input.value.trim()) return setProblem("empty");
    setProblem(null);
    onBusy(true);
    try {
      const result = await forgejoApi.connect(replace ? null : address.trim(), input.value.trim(), replace?.id ?? null);
      if (result.status === "refused") return setProblem(result.reason);
      input.value = "";
      onConnected(result.account, result.access);
    } catch (e) {
      setError(e);
    } finally {
      onBusy(false);
    }
  };

  const addressError = problem === "address_empty" || problem === "not_secure" || problem === "bad_address" || problem === "not_forgejo";
  const tokensOf: ForgejoTokensFor = replace ? { for: "account", account_id: replace.id } : { for: "address", address: address.trim() };
  return (
    <form id={FORM_ID} className="gh-steps" onSubmit={(e) => void submit(e)} noValidate>
      {!replace && (
        <section>
          <h3>{t("forgejoAccount.step1")}</h3>
          <Field label={t("forgejoAccount.address")} error={addressError ? t(`forgejoAccount.refused.${problem}`) : null} hint={t("forgejoAccount.addressHint")}>
            {(p) => <input {...p} className="input mono" value={address} autoComplete="url" spellCheck={false} data-autofocus placeholder={EXAMPLE_SERVER} onChange={(e) => setAddress(e.currentTarget.value)} />}
          </Field>
        </section>
      )}
      <section>
        <h3>{t("forgejoAccount.step2")}</h3>
        <p>{t("forgejoAccount.step2Body")}</p>
        <ul>
          <li>{t("forgejoAccount.scope.repository")}</li>
          <li>{t("forgejoAccount.scope.issue")}</li>
          <li>{t("forgejoAccount.scope.user")}</li>
        </ul>
        <p className="field-hint">{t("forgejoAccount.scopesNot")}</p>
        <Button icon={ExternalLink} why={addressOff ? t("forgejoAccount.refused.address_empty") : null} onClick={() => openForgejoTokens(tokensOf, t("githubAccount.openFailed"))}>
          {t("forgejoAccount.openNew")}
        </Button>
      </section>
      <section>
        <h3>{t("forgejoAccount.step3")}</h3>
        <Field label={t("forgejoAccount.token")} error={problem && !addressError ? t(`forgejoAccount.refused.${problem}`) : null} hint={t("forgejoAccount.tokenHint")}>
          {(p) => <input {...p} ref={field} className="input mono" type="password" autoComplete="off" spellCheck={false} />}
        </Field>
        {error !== null && <ErrorState compact error={error} title={t("forgejoAccount.failed")} />}
      </section>
    </form>
  );
}
