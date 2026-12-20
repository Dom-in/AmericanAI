/** One repository: Branches & PRs, Settings, Project setup, Sync history. */
import { useId, useState, type KeyboardEvent } from "react";
import { Panel, cx } from "@/components/ui";
import { ApprovalsPanel } from "./ApprovalsPanel";
import { BranchesTab } from "./BranchesTab";
import { ProjectSetupTab } from "./ProjectSetupTab";
import { SettingsTab } from "./SettingsTab";
import { SyncTab } from "./SyncTab";
import type { PrereqStatus, RepoSyncSettings, RepoSyncView, RepositoriesApi } from "./types";
import { useT, localizeFields } from "@/lib/i18n";

export type DetailTab = "branches" | "settings" | "setup" | "sync";

export const DETAIL_TABS: readonly { id: DetailTab; label: string }[] = [
  { id: "branches", label: "Branches & PRs" },
  { id: "settings", label: "Settings" },
  { id: "setup", label: "Project setup" },
  { id: "sync", label: "Sync history" },
];
for (const tab of DETAIL_TABS) localizeFields(tab, `repositories.tab.${tab.id}`, ["label"]);

export interface RepoDetailProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  onChanged: (after: RepoSyncSettings) => void;
  onSynced: () => void;
  onInstallPrereq: (prereq: PrereqStatus, view: RepoSyncView) => void;
  onOpenTask?: ((taskId: string) => void) | undefined;
  initialTab?: DetailTab;
}

export function RepoDetail({ api, view, employees, onChanged, onSynced, onInstallPrereq, onOpenTask, initialTab = "branches" }: RepoDetailProps) {
  const t = useT();
  const [tab, setTab] = useState<DetailTab>(initialTab);
  const base = useId();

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
        {tab === "branches" && <BranchesTab api={api} view={view} employees={employees} onOpenTask={onOpenTask} />}
        {tab === "settings" && <SettingsTab key={view.repository_id} api={api} view={view} employees={employees} onChanged={onChanged} />}
        {tab === "setup" && <ProjectSetupTab api={api} view={view} onInstallPrereq={onInstallPrereq} />}
        {tab === "sync" && <SyncTab api={api} view={view} employees={employees} onSynced={onSynced} />}
      </div>
    </Panel>
  );
}
