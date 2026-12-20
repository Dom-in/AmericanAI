/**
 * "Connect GitHub": open GitHub's own page for making a token, paste the token,
 * see what it can do. With `check` it goes straight to what the last check of a
 * connected account found; with `replace` the new token takes over that account.
 *
 * The token is never in React state, a query or a mutation (those keep their
 * variables): it stays in the password field until Rust has accepted it, and
 * the field goes away with the form.
 *
 * Room for browser sign-in: it would be a second way in `TokenForm`'s place
 * and end in the same `onConnected`.
 */
import { useQueryClient } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { gitAccountsKey, githubApi, type AccountAccess, type GitAccount, type GithubPage, type Refusal } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { AccessReport, needsChange } from "./AccessReport";
import "./github-account.css";

const FORM_ID = "github-token-form";
/** How a token starts; the same in every language. */
const TOKEN_SHAPE = "github_pat_…";

export function openGithubPage(page: GithubPage, failed: string) {
  githubApi.openPage(page).catch((e: unknown) => toast("error", failed, e instanceof Error ? e.message : String(e)));
}

interface Props {
  /** Show what this account can do instead of connecting. */
  check?: GitAccount | undefined;
  /** Give this account a new token. */
  replace?: GitAccount | undefined;
  /** `connected` is true when an account was connected or changed. */
  onClose: (connected: boolean) => void;
}

export function GitHubDialog({ check, replace, onClose }: Props) {
  const t = useT();
  const client = useQueryClient();
  const [account, setAccount] = useState<GitAccount | null>(check ?? null);
  const [access, setAccess] = useState<AccountAccess | null>(null);
  const [checking, setChecking] = useState(check !== undefined);
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const accountId = account?.id;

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

  // Opening shows the saved result; GitHub is asked only on "Check again".
  const checkId = check?.id;
  useEffect(() => {
    if (checkId) void load(githubApi.savedAccess(checkId));
  }, [checkId, load]);

  const connected = (next: GitAccount, reach: AccountAccess | null) => {
    setAccount(next);
    setAccess(reach);
    void client.invalidateQueries({ queryKey: gitAccountsKey });
  };

  const close = () => onClose(account !== null && check === undefined);
  const tokensPage = access?.token_kind === "classic" ? "classic_tokens" : "tokens";

  if (!account) {
    return (
      <Dialog
        open
        onClose={close}
        title={replace ? t("githubAccount.replaceTitle", { name: replace.display_name }) : t("githubAccount.connect")}
        description={t("githubAccount.connectDesc")}
        footer={
          <>
            <Button variant="ghost" onClick={close}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" form={FORM_ID} busy={busy}>
              {t("githubAccount.submit")}
            </Button>
          </>
        }
      >
        <TokenForm replace={replace} busy={busy} onBusy={setBusy} onConnected={connected} />
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onClose={close}
      title={t("githubAccount.connectedAs", { name: account.login ?? account.display_name })}
      footer={
        <>
          {accountId && (check || error !== null || !access || needsChange(access)) && (
            <Button onClick={() => void load(githubApi.access(accountId))} busy={checking}>
              {t("githubAccount.checkAgain")}
            </Button>
          )}
          <Button variant="primary" onClick={close} data-autofocus>
            {t("githubAccount.done")}
          </Button>
        </>
      }
    >
      {checking && !access && <Skeleton lines={4} />}
      {error !== null && <ErrorState compact error={error} title={t("githubAccount.checkFailed")} />}
      {!checking && error === null && !access && <p>{t("githubAccount.notChecked")}</p>}
      {access && <AccessReport access={access} />}
      {access && needsChange(access) && (
        <div className="gh-fix">
          <p>{t("githubAccount.fixHow")}</p>
          <Button icon={ExternalLink} onClick={() => openGithubPage(tokensPage, t("githubAccount.openFailed"))}>
            {t("githubAccount.openTokens")}
          </Button>
        </div>
      )}
    </Dialog>
  );
}

interface TokenFormProps {
  replace?: GitAccount | undefined;
  busy: boolean;
  onBusy: (busy: boolean) => void;
  onConnected: (account: GitAccount, access: AccountAccess | null) => void;
}

/** The two steps: make a token on GitHub, paste it here. Exported for tests. */
export function TokenForm({ replace, busy, onBusy, onConnected }: TokenFormProps) {
  const t = useT();
  const field = useRef<HTMLInputElement>(null);
  const [problem, setProblem] = useState<Refusal | "empty" | null>(null);
  const [error, setError] = useState<unknown>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const input = field.current;
    if (!input || busy) return;
    setError(null);
    if (!input.value.trim()) return setProblem("empty");
    setProblem(null);
    onBusy(true);
    try {
      const result = await githubApi.connect(input.value.trim(), replace?.id ?? null);
      if (result.status === "refused") return setProblem(result.reason);
      input.value = "";
      onConnected(result.account, result.access);
    } catch (e) {
      setError(e);
    } finally {
      onBusy(false);
    }
  };

  return (
    <form id={FORM_ID} className="gh-steps" onSubmit={(e) => void submit(e)} noValidate>
      <section>
        <h3>{t("githubAccount.step1")}</h3>
        <p>{t("githubAccount.step1Body")}</p>
        <Button icon={ExternalLink} data-autofocus onClick={() => openGithubPage("new_token", t("githubAccount.openFailed"))}>
          {t("githubAccount.openNew")}
        </Button>
        <p className="field-hint">{t("githubAccount.orgHint")}</p>
        <details className="gh-why">
          <summary>{t("githubAccount.why")}</summary>
          <ul>
            <li>{t("githubAccount.why.contents")}</li>
            <li>{t("githubAccount.why.pull_requests")}</li>
            <li>{t("githubAccount.why.actions")}</li>
            <li>{t("githubAccount.why.issues")}</li>
            <li>{t("githubAccount.why.statuses")}</li>
            <li>{t("githubAccount.why.metadata")}</li>
          </ul>
          <p>{t("githubAccount.why.not")}</p>
        </details>
      </section>
      <section>
        <h3>{t("githubAccount.step2")}</h3>
        <Field label={t("githubAccount.token")} error={problem ? t(`githubAccount.refused.${problem}`) : null} hint={t("githubAccount.tokenHint")}>
          {(p) => <input {...p} ref={field} className="input mono" type="password" autoComplete="off" spellCheck={false} placeholder={TOKEN_SHAPE} />}
        </Field>
        {error !== null && <ErrorState compact error={error} title={t("githubAccount.failed")} />}
      </section>
    </form>
  );
}
