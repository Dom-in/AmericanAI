/** The account part of Forgejo's Marketplace page: connect, see what a token can do, replace it, disconnect. */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, GitBranch } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Section, Skeleton } from "@/components/ui";
import { forgejoApi } from "@/lib/api-forgejo-account";
import { gitAccountsKey, githubApi, type GitAccount } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";
import { DisconnectEffects } from "../github-account/DisconnectEffects";
import { refreshGithub } from "../github-account/refresh";
import "../github-account/github-account.css";
import { ForgejoDialog, openForgejoTokens } from "./ForgejoDialog";
import { forgejoAccounts, serverName, serverOf } from "./logic";

type Open = { kind: "connect" } | { kind: "check" | "replace" | "disconnect"; account: GitAccount };

export function ForgejoAccounts() {
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const [open, setOpen] = useState<Open | null>(null);
  const close = () => setOpen(null);
  return (
    <>
      {accounts.isPending && <Skeleton lines={2} />}
      {accounts.error && <ErrorState compact error={accounts.error} title={t("forgejoAccount.loadFailed")} onRetry={() => void accounts.refetch()} />}
      {accounts.data && <ForgejoAccountList accounts={accounts.data} onOpen={setOpen} />}
      {open?.kind === "connect" && <ForgejoDialog onClose={close} />}
      {open?.kind === "check" && <ForgejoDialog check={open.account} onClose={close} />}
      {open?.kind === "replace" && <ForgejoDialog replace={open.account} onClose={close} />}
      {open?.kind === "disconnect" && <DisconnectDialog account={open.account} onClose={close} />}
    </>
  );
}

/** Exported for tests. */
export function ForgejoAccountList({ accounts, onOpen }: { accounts: readonly GitAccount[]; onOpen: (open: Open) => void }) {
  const t = useT();
  const list = forgejoAccounts(accounts);
  return (
    <Section
      title={t("forgejoAccount.title")}
      description={list.length === 0 ? t("forgejoAccount.optional") : t("forgejoAccount.about")}
      actions={
        <Button icon={GitBranch} variant={list.length === 0 ? "primary" : "secondary"} onClick={() => onOpen({ kind: "connect" })}>
          {list.length === 0 ? t("forgejoAccount.connect") : t("forgejoAccount.connectAnother")}
        </Button>
      }
    >
      {list.length > 0 && (
        <ul className="gh-accounts">
          {list.map((account) => (
            <li key={account.id}>
              <div className="gh-account-name">
                <strong className="truncate">{account.display_name}</strong>
                <small className="faint truncate">{t("forgejoAccount.onServer", { server: serverName(account.base_url) })}</small>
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

/** Confirm, then say what is left to do on the server. */
function DisconnectDialog({ account, onClose }: { account: GitAccount; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [state, setState] = useState<"ask" | "busy" | "done">("ask");
  const [error, setError] = useState<unknown>(null);
  // Kept before the account is gone: the server's page is opened by its address afterwards.
  const server = serverOf(account.base_url);

  const disconnect = async () => {
    setState("busy");
    setError(null);
    try {
      await forgejoApi.disconnect(account.id);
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
        {!done && <DisconnectEffects accountId={account.id} provider="forgejo" />}
        <p>{done ? t("forgejoAccount.revokeNow") : t("forgejoAccount.revokeLater")}</p>
        {done && server && (
          <p className="gh-links">
            <Button icon={ExternalLink} onClick={() => openForgejoTokens({ for: "address", address: server }, t("githubAccount.openFailed"))}>
              {t("forgejoAccount.openTokens")}
            </Button>
          </p>
        )}
        {error !== null && <ErrorState compact error={error} title={t("githubAccount.disconnectFailed")} />}
      </div>
    </Dialog>
  );
}
