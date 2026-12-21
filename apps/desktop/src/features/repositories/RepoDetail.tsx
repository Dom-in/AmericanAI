/** One repository: the work in it, its settings, its checks and its updates. */
import { useId, useState, type KeyboardEvent } from "react";
import { Panel, cx } from "@/components/ui";
import { ActionsPanel } from "@/features/repo-actions/ActionsPanel";
import { ApprovalsPanel } from "./ApprovalsPanel";
import { BranchesTab } from "./BranchesTab";
import { ProjectSetupTab } from "./ProjectSetupTab";
import { PullRequests } from "./PullRequests";
import { RepoCompany } from "./RepoCompany";
import { SettingsTab } from "./SettingsTab";
import { SyncTab } from "./SyncTab";
import type { FinishChoice, PrereqStatus, RepoSyncSettings, RepoSyncView, RepositoriesApi } from "./types";
import { useT, localizeFields } from "@/lib/i18n";

export type DetailTab = "branches" | "actions" | "settings" | "setup" | "sync";

export const DETAIL_TABS: readonly { id: DetailTab; label: string }[] = [
  { id: "branches", label: "Work" },
  { id: "actions", label: "Actions" },
  { id: "settings", label: "Settings" },
  { id: "setup", label: "Checks" },
  { id: "sync", label: "Updates" },
];
for (const tab of DETAIL_TABS) localizeFields(tab, tab.id === "actions" ? "repoActions.tab" : `repositories.tab.${tab.id}`, ["label"]);

export interface RepoDetailProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  onChanged: (after: RepoSyncSettings) => void;
  choice?: FinishChoice | undefined;
  onChoice?: ((choice: FinishChoice) => void) | undefined;
  onSynced: () => void;
  onForgotten?: (() => void) | undefined;
  onInstallPrereq: (prereq: PrereqStatus, view: RepoSyncView) => void;
  onOpenTask?: ((taskId: string) => void) | undefined;
  initialTab?: DetailTab;
}

export function RepoDetail({ api, view, employees, onChanged, choice, onChoice, onSynced, onForgotten, onInstallPrereq, onOpenTask, initialTab = "branches" }: RepoDetailProps) {
  const t = useT();
  const [tab, setTab] = useState<DetailTab>(initialTab);
  const base = useId();
  const [opened, setOpened] = useState(0);

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = DETAIL_TABS.findIndex((d) => d.id === tab);
    const next = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : e.key === "Home" ? 0 : e.key === "End" ? DETAIL_TABS.length - 1 : null;
    if (next === null) return;
    e.preventDefault();
    const d = DETAIL_TABS[(next + DETAIL_TABS.length) % DETAIL_TABS.length]!;
    setTab(d.id);
    document.getElementById(`${base}-tab-${d.id}`)?.focus();
  };

  return (
    <Panel title={view.full_name} className="rp-detail-panel">
      {/* Nobody can work in it until this is answered, so it comes before everything else. */}
      {!view.company_id && <RepoCompany api={api} view={view} onSaved={onSynced} />}
      <ApprovalsPanel api={api} view={view} onChanged={onSynced} />
      <div className="rp-tabs" role="tablist" aria-label={t("repositories.tab.sections", { name: view.full_name })} onKeyDown={onKey}>
        {DETAIL_TABS.map((d) => (
          <button
            key={d.id}
            id={`${base}-tab-${d.id}`}
            type="button"
            role="tab"
            aria-selected={tab === d.id}
            aria-controls={`${base}-panel`}
            tabIndex={tab === d.id ? 0 : -1}
            className={cx("rp-tab", tab === d.id && "is-selected")}
            onClick={() => setTab(d.id)}
          >
            {d.label}
          </button>
        ))}
      </div>
      <div className="rp-tabpanel" id={`${base}-panel`} role="tabpanel" aria-labelledby={`${base}-tab-${tab}`}>
        {tab === "branches" && (
          <div className="rp-stack">
            <PullRequests api={api} load={() => api.pullRequests(view.repository_id)} loadKey={view.repository_id} onOpened={() => setOpened((n) => n + 1)} onOpenTask={onOpenTask} />
            <BranchesTab key={opened} api={api} view={view} employees={employees} onOpenTask={onOpenTask} />
          </div>
        )}
        {tab === "actions" && <ActionsPanel repositoryId={view.repository_id} repositoryName={view.full_name} />}
        {tab === "settings" && <SettingsTab key={view.repository_id} api={api} view={view} employees={employees} onChanged={onChanged} choice={choice} onChoice={onChoice} onCompany={onSynced} onForgotten={onForgotten} />}
        {tab === "setup" && <ProjectSetupTab api={api} view={view} onInstallPrereq={onInstallPrereq} />}
        {tab === "sync" && <SyncTab api={api} view={view} employees={employees} onSynced={onSynced} />}
      </div>
    </Panel>
  );
}
