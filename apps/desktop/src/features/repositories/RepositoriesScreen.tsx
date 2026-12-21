/**
 * Repositories screen: pick which connected repositories agents work on, the
 * work branch, "Keep up to date", and per repository its branches and PRs,
 * settings, project setup and sync history.
 *
 * All data comes through the `api` prop (see types.ts and README.md). Nothing
 * but loading and error states is shown until it has arrived; there is no
 * sample data.
 */
import { GitBranch, Plus } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button, EmptyState, ErrorState, Page, Skeleton } from "@/components/ui";
import { toast } from "@/lib/toast";
import { useAdapterLoad } from "./common";
import { ConnectRepoDialog } from "./ConnectRepoDialog";
import { FinishNotice } from "./FinishChoice";
import { applySettings } from "./logic";
import { RepoDetail, type DetailTab } from "./RepoDetail";
import { RepoList } from "./RepoList";
import type { EmployeeRef, FinishChoice, PrereqStatus, RepoSyncSettings, RepoSyncView, RepositoriesApi, SettingsPatch } from "./types";
import "./repositories.css";
import { useT } from "@/lib/i18n";

export interface RepositoriesScreenProps {
  api: RepositoriesApi;
  /** Opens the prerequisite popup (features/prereq-popup) for this tool. */
  onInstallPrereq: (prereq: PrereqStatus, view: RepoSyncView) => void;
  /** Opens a task, for example a CI fix task. Without it the link is plain text. */
  onOpenTask?: (taskId: string) => void;
  /** The button that adds a git account, shown where connecting stops because there is none; `then` runs once one was added. */
  addAccount?: (then: () => void) => ReactNode;
  /** Repositories an account can reach, offered when connecting one. */
  reachable?: (accountId: string) => Promise<readonly string[]>;
  /** Known to have no git account yet: the empty screen starts with adding one. */
  needsAccount?: boolean;
  /** The way to the checklist up to the first pull request, above the list. */
  guide?: ReactNode;
}

interface ScreenData {
  repos: RepoSyncView[];
  employees: EmployeeRef[];
  choices: FinishChoice[];
}

export function RepositoriesScreen(props: RepositoriesScreenProps) {
  const { api } = props;
  const t = useT();
  const { load, reload, update } = useAdapterLoad<ScreenData>(
    () => Promise.all([api.listRepositories(), api.listEmployees(), api.finishChoices()]).then(([repos, employees, choices]) => ({ repos, employees, choices })),
    "repositories",
  );
  return (
    <Page title={t("repositories.screen.title")} description={t("repositories.screen.description")} wide>
      {load.status === "loading" && <Skeleton lines={5} />}
      {load.status === "error" && <ErrorState error={load.error} title={t("repositories.screen.loadFailed")} onRetry={reload} />}
      {load.status === "ready" && <RepositoriesBody {...props} repos={load.data.repos} employees={load.data.employees} choices={load.data.choices} onChoice={(c) => update((d) => ({ ...d, choices: d.choices.map((x) => (x.repository_id === c.repository_id ? c : x)) }))} onRepos={(fn) => update((d) => ({ ...d, repos: fn(d.repos) }))} onReload={reload} />}
    </Page>
  );
}

export interface RepositoriesBodyProps extends RepositoriesScreenProps {
  repos: RepoSyncView[];
  employees: EmployeeRef[];
  /** What happens with finished work, by repository. */
  choices?: FinishChoice[];
  onChoice?: (choice: FinishChoice) => void;
  /** Change the list shown (applied to the latest list, so answers arriving out of order do not undo each other). */
  onRepos: (update: (repos: RepoSyncView[]) => RepoSyncView[]) => void;
  /** Read the list again (after a sync or a new connection). */
  onReload: () => void;
  initialSelectedId?: string | null;
  initialTab?: DetailTab;
}

/** The screen once data has arrived. Exported for tests. */
export function RepositoriesBody({ api, repos, employees, choices: saved = [], onChoice, onRepos, onReload, onInstallPrereq, onOpenTask, addAccount, needsAccount, reachable, guide, initialSelectedId, initialTab }: RepositoriesBodyProps) {
  const t = useT();
  const [selectedId, setSelectedId] = useState<string | null>(initialSelectedId ?? repos.find((r) => !r.company_id)?.repository_id ?? repos.find((r) => r.settings.selected_for_agents)?.repository_id ?? repos[0]?.repository_id ?? null);
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [connecting, setConnecting] = useState(false);
  const names = new Map(employees.map((e) => [e.id, e.name]));
  const selected = repos.find((r) => r.repository_id === selectedId) ?? null;

  // The list may have changed since the choices were read.
  const choices = saved.map((c) => {
    const repo = repos.find((r) => r.repository_id === c.repository_id);
    return repo ? { ...c, selected: repo.settings.selected_for_agents, work_branch: repo.work_branch } : c;
  });

  const changed = (id: string, after: RepoSyncSettings) => onRepos((list) => list.map((r) => (r.repository_id === id ? applySettings(r, after) : r)));

  const patch = async (view: RepoSyncView, p: SettingsPatch) => {
    const id = view.repository_id;
    setBusy((b) => new Set(b).add(id));
    try {
      const change = await api.setSettings(id, p);
      changed(id, change.after);
      if (change.resumed_polling) toast("info", t("repositories.screen.checksResumed", { name: view.full_name }));
    } catch (e) {
      toast("error", t("repositories.screen.changeFailed", { name: view.full_name }), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy((b) => {
        const n = new Set(b);
        n.delete(id);
        return n;
      });
    }
  };

  const connectButton = (primary: boolean) => (
    <Button variant={primary ? "primary" : "secondary"} icon={Plus} onClick={() => setConnecting(true)}>
      {t("repositories.connect.title")}
    </Button>
  );

  return (
    <div className="rp-screen">
      {guide}
      {repos.length === 0 ? (
        <EmptyState icon={GitBranch} title={t("repositories.screen.emptyTitle")} actions={needsAccount && addAccount ? addAccount(() => setConnecting(true)) : connectButton(true)}>
          {needsAccount && addAccount ? t("githubAccount.needBody") : t("repositories.screen.emptyBody")}
        </EmptyState>
      ) : (
        <>
          <div className="rp-toolbar">
            <span className="muted">
              {t("repositories.screen.selectedCount", { selected: repos.filter((r) => r.settings.selected_for_agents).length, total: repos.length })}
            </span>
            {connectButton(false)}
          </div>
          <FinishNotice api={api} choices={choices} onChanged={(c) => onChoice?.(c)} />
          <RepoList api={api} repos={repos} employees={names} choices={choices} selectedId={selectedId} busy={busy} onOpen={setSelectedId} onPatch={(v, p) => void patch(v, p)} onChanged={changed} />
          {selected && (
            <RepoDetail
              key={selected.repository_id}
              api={api}
              view={selected}
              employees={names}
              onChanged={(after) => changed(selected.repository_id, after)}
              choice={choices.find((c) => c.repository_id === selected.repository_id)}
              onChoice={onChoice}
              onSynced={onReload}
              onForgotten={() => {
                setSelectedId(repos.find((r) => r.repository_id !== selected.repository_id)?.repository_id ?? null);
                onReload();
              }}
              onInstallPrereq={onInstallPrereq}
              onOpenTask={onOpenTask}
              {...(initialTab ? { initialTab } : {})}
            />
          )}
        </>
      )}
      <ConnectRepoDialog
        api={api}
        open={connecting}
        addAccount={addAccount}
        reachable={reachable}
        onClose={() => setConnecting(false)}
        onConnected={(repo) => {
          setConnecting(false);
          setSelectedId(repo.id);
          onReload();
        }}
      />
    </div>
  );
}
