/** "Connect a repository": account, owner/name (or a URL), and where to clone it. */
import { useEffect, useState, type ReactNode } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, EmptyState, Field } from "@/components/ui";
import { toast } from "@/lib/toast";
import { Loaded, useAdapterLoad } from "./common";
import { FinishChoiceField } from "./FinishChoice";
import { parseRepoInput, suggestClonePath, validateClonePath } from "./logic";
import { CompanyFields, nothingToChoose, type CompanyChoice } from "./RepoCompany";
import type { CompanyRef, ConnectedRepo, GitAccount, RepositoriesApi } from "./types";
import { useT } from "@/lib/i18n";

/** Repositories shown to pick from; typing narrows them down. */
const MAX_OFFERED = 6;

export interface ConnectRepoDialogProps {
  api: RepositoriesApi;
  open: boolean;
  onClose: () => void;
  onConnected: (repo: ConnectedRepo) => void;
  /** Folder new clones go under by default, for example C:\Code. */
  cloneBase?: string | undefined;
  /** The button that adds a git account, shown when there is none to use; `then` runs once one was added. */
  addAccount?: ((then: () => void) => ReactNode) | undefined;
  /** Repositories an account can reach ("owner/name"), offered to pick from. Without it, or when it fails, the name is typed. */
  reachable?: ((accountId: string) => Promise<readonly string[]>) | undefined;
}

export function ConnectRepoDialog({ api, open, onClose, onConnected, cloneBase, addAccount, reachable }: ConnectRepoDialogProps) {
  if (!open) return null;
  return <ConnectRepoDialogOpen api={api} onClose={onClose} onConnected={onConnected} cloneBase={cloneBase} addAccount={addAccount} reachable={reachable} />;
}

function ConnectRepoDialogOpen({ api, onClose, onConnected, cloneBase, addAccount, reachable }: Omit<ConnectRepoDialogProps, "open">) {
  const t = useT();
  const { load, reload } = useAdapterLoad(() => Promise.all([api.listAccounts(), api.listCompanies()]), "accounts");
  return (
    <Dialog open onClose={onClose} title={t("repositories.connect.title")} description={t("repositories.connect.description")}>
      <Loaded load={load} title={t("repositories.connect.accountsFailed")} onRetry={reload}>
        {([accounts, companies]) => <ConnectForm api={api} accounts={accounts} companies={companies} onClose={onClose} onConnected={onConnected} cloneBase={cloneBase} addAccount={addAccount?.(reload)} reachable={reachable} />}
      </Loaded>
    </Dialog>
  );
}

export function ConnectForm({ api, accounts, companies = [], onClose, onConnected, cloneBase, addAccount, reachable }: { api: RepositoriesApi; accounts: GitAccount[]; companies?: readonly CompanyRef[]; onClose: () => void; onConnected: (repo: ConnectedRepo) => void; cloneBase?: string | undefined; addAccount?: ReactNode; reachable?: ConnectRepoDialogProps["reachable"] }) {
  const t = useT();
  const usable = accounts.filter((a) => a.enabled && a.has_token);
  const [chosenId, setAccountId] = useState("");
  // Not fixed at first render: the first account may be added while this form is open.
  const accountId = chosenId || (usable[0]?.id ?? "");
  const [repoText, setRepoText] = useState("");
  const [path, setPath] = useState("");
  const [pathTouched, setPathTouched] = useState(false);
  const [opensItself, setOpensItself] = useState(false);
  // The only company is chosen already; with several the owner says which.
  const [home, setHome] = useState<CompanyChoice>({ companyId: companies.length === 1 ? companies[0]!.id : "", projectId: "" });
  const [busy, setBusy] = useState(false);
  const [tried, setTried] = useState(false);
  const [reach, setReach] = useState<{ account: string; names: readonly string[] }>({ account: "", names: [] });

  useEffect(() => {
    if (!reachable || !accountId) return;
    let current = true;
    reachable(accountId).then(
      (names) => current && setReach({ account: accountId, names }),
      () => undefined, // the name can still be typed
    );
    return () => {
      current = false;
    };
  }, [reachable, accountId]);

  if (usable.length === 0) {
    return (
      <EmptyState compact title={t("repositories.connect.noAccountTitle")} actions={addAccount}>
        {addAccount ? t("githubAccount.needBody") : t("repositories.connect.noAccountBody")}
      </EmptyState>
    );
  }

  const typed = repoText.trim().toLowerCase();
  const offered = reach.account === accountId ? reach.names.filter((n) => n.toLowerCase() !== typed && n.toLowerCase().includes(typed)).slice(0, MAX_OFFERED) : [];
  const parsed = parseRepoInput(repoText);
  const shownPath = pathTouched ? path : parsed && cloneBase ? suggestClonePath(cloneBase, parsed.name) : path;
  const repoError = repoText.trim() && !parsed ? t("repositories.connect.repoInvalid") : null;
  const pathError = shownPath ? validateClonePath(shownPath) : null;
  const homeMissing = companies.length > 0 && !home.companyId;
  const ready = Boolean(!homeMissing && accountId && parsed && shownPath && !pathError);

  const connect = async () => {
    setTried(true);
    if (!ready || !parsed) return;
    setBusy(true);
    try {
      const repo = await api.connectRepository({ account_id: accountId, owner: parsed.owner, name: parsed.name, local_path: shownPath.trim(), open_pull_requests: opensItself, ...(home.companyId ? { company_id: home.companyId } : {}), ...(home.projectId ? { project_id: home.projectId } : {}) });
      toast("success", t("repositories.connect.connected", { name: `${repo.owner}/${repo.name}` }), t("repositories.connect.connectedHint"));
      onConnected(repo);
    } catch (e) {
      toast("error", t("repositories.connect.failed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="rp-form"
      onSubmit={(e) => {
        e.preventDefault();
        void connect();
      }}
    >
      <Field label={t("repositories.list.repository")} error={repoError ?? (tried && !parsed ? t("repositories.connect.whichRepo") : null)} hint={t("repositories.connect.repoHint")}>
        {(p) => <input {...p} className="input mono" value={repoText} autoFocus spellCheck={false} placeholder={t("repositories.connect.repoPlaceholder")} onChange={(e) => setRepoText(e.currentTarget.value)} />}
      </Field>
      {offered.length > 0 && (
        <div className="rp-offered" role="group" aria-label={t("githubAccount.pick")}>
          <span className="field-hint">{t("githubAccount.pick")}</span>
          {offered.map((name) => (
            <Button key={name} size="sm" onClick={() => setRepoText(name)}>
              {name}
            </Button>
          ))}
        </div>
      )}
      {!nothingToChoose(companies) && <CompanyFields companies={companies} value={home} error={tried && homeMissing ? t("repositories.company.choose") : null} onChange={setHome} />}
      <Field label={t("repositories.connect.cloneInto")} error={pathError ?? (tried && !shownPath ? t("repositories.connect.chooseFolder") : null)} hint={t("repositories.connect.cloneHint")}>
        {(p) => (
          <input
            {...p}
            className="input mono"
            value={shownPath}
            spellCheck={false}
            placeholder={t("repositories.connect.pathPlaceholder")}
            onChange={(e) => {
              setPathTouched(true);
              setPath(e.currentTarget.value);
            }}
          />
        )}
      </Field>
      <Field label={t("repositories.connect.account")}>
        {(p) => (
          <select {...p} className="select" value={accountId} onChange={(e) => setAccountId(e.currentTarget.value)}>
            {usable.map((a) => (
              <option key={a.id} value={a.id}>
                {a.display_name}
                {a.login ? ` (${a.login})` : ""}
              </option>
            ))}
          </select>
        )}
      </Field>
      <FinishChoiceField value={opensItself} onChange={setOpensItself} disabled={busy} />
      <div className="rp-actions">
        <Button variant="ghost" onClick={onClose}>
          {t("common.cancel")}
        </Button>
        <Button variant="primary" type="submit" busy={busy} disabled={tried && !ready}>
          {t("repositories.connect.submit")}
        </Button>
      </div>
    </form>
  );
}
