/** The account part of GitHub's Marketplace page: connect, see what a token can do, replace it, disconnect. */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, GitBranch } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Section, Skeleton } from "@/components/ui";
import { gitAccountsKey, githubApi, type GitAccount } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";
import { DisconnectEffects } from "./DisconnectEffects";
import { GitHubDialog, openGithubPage } from "./GitHubDialog";
import { refreshGithub } from "./refresh";
import "./github-account.css";

type Open = { kind: "connect" } | { kind: "check" | "replace" | "disconnect"; account: GitAccount };

export function GitHubAccounts() {
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const [open, setOpen] = useState<Open | null>(null);
  const close = () => setOpen(null);
  return (
    <>
      {accounts.isPending && <Skeleton lines={2} />}
      {accounts.error && <ErrorState compact error={accounts.error} title={t("githubAccount.loadFailed")} onRetry={() => void accounts.refetch()} />}
      {accounts.data && <GitHubAccountList accounts={accounts.data} onOpen={setOpen} />}
      {open?.kind === "connect" && <GitHubDialog onClose={close} />}
      {open?.kind === "check" && <GitHubDialog check={open.account} onClose={close} />}
      {open?.kind === "replace" && <GitHubDialog replace={open.account} onClose={close} />}
      {open?.kind === "disconnect" && <DisconnectDialog account={open.account} onClose={close} />}
    </>
  );
}

/** Exported for tests. */
export function GitHubAccountList({ accounts, onOpen }: { accounts: readonly GitAccount[]; onOpen: (open: Open) => void }) {
  const t = useT();
  const list = accounts.filter((a) => a.provider === "github");
  return (
    <Section
      title={t("githubApp.toolsAccount")}
      description={list.length === 0 ? t("githubApp.optional") : t("githubAccount.about")}
      actions={
        <Button icon={GitBranch} variant={list.length === 0 ? "primary" : "secondary"} onClick={() => onOpen({ kind: "connect" })}>
          {list.length === 0 ? t("githubAccount.connect") : t("githubAccount.connectAnother")}
        </Button>
      }
    >
      {list.length > 0 && (
        <ul className="gh-accounts">
          {list.map((account) => (
            <li key={account.id}>
              <div className="gh-account-name">
                <strong className="truncate">{account.display_name}</strong>
                {account.login !== account.display_name && account.login && <small className="faint truncate">{account.login}</small>}
              </div>
              <Button size="sm" onClick={() => onOpen({ kind: "check", account })}>
                {t("githubAccount.check")}
              </Button>
              <Button size="sm" onClick={() => onOpen({ kind: "replace", account })}>
                {t("githubAccount.replace")}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => onOpen({ kind: "disconnect", account })}>
                {t("githubAccount.disconnect")}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

/** Confirm, then say what is left to do on GitHub. */
function DisconnectDialog({ account, onClose }: { account: GitAccount; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [state, setState] = useState<"ask" | "busy" | "done">("ask");
  const [error, setError] = useState<unknown>(null);

  const disconnect = async () => {
    setState("busy");
    setError(null);
    try {
      await githubApi.disconnect(account.id);
      setState("done");
      refreshGithub(client);
    } catch (e) {
      setError(e);
      setState("ask");
    }
  };

  const done = state === "done";
  return (
    <Dialog
      open
      size="sm"
      onClose={onClose}
      title={done ? t("githubAccount.disconnected") : t("githubAccount.disconnectTitle", { name: account.display_name })}
      footer={
        done ? (
          <Button variant="primary" onClick={onClose}>
            {t("githubAccount.done")}
          </Button>
        ) : (
          <>
            <Button variant="ghost" onClick={onClose} data-autofocus>
              {t("common.cancel")}
            </Button>
            <Button variant="danger" onClick={() => void disconnect()} busy={state === "busy"}>
              {t("githubAccount.disconnect")}
            </Button>
          </>
        )
      }
    >
      <div className="gh-steps" aria-live="polite">
        {!done && <DisconnectEffects accountId={account.id} />}
        <p>{done ? t("githubAccount.revokeNow") : t("githubAccount.revokeLater")}</p>
        {done && (
          <p className="gh-links">
            <Button icon={ExternalLink} onClick={() => openGithubPage("tokens", t("githubAccount.openFailed"))}>
              {t("githubAccount.openTokens")}
            </Button>
            <button type="button" className="link-btn" onClick={() => openGithubPage("classic_tokens", t("githubAccount.openFailed"))}>
              {t("githubAccount.openClassic")}
            </button>
          </p>
        )}
        {error !== null && <ErrorState compact error={error} title={t("githubAccount.disconnectFailed")} />}
      </div>
    </Dialog>
  );
}
