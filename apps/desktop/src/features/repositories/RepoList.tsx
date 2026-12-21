/** The list of connected repositories: what agents may work on and how each is kept current. */
import { Badge, Status, cx } from "@/components/ui";
import { formatDateTime, formatRelative } from "@/lib/format";
import { Checkbox } from "./common";
import { FinishLine } from "./FinishChoice";
import { keepUpToDateBlocked, selectionPatch, syncHealth } from "./logic";
import type { FinishChoice, RepoSyncSettings, RepoSyncView, RepositoriesApi, SettingsPatch } from "./types";
import { WorkBranchPicker } from "./WorkBranchPicker";
import { plural, useT } from "@/lib/i18n";

export interface RepoListProps {
  api: RepositoriesApi;
  repos: readonly RepoSyncView[];
  employees: ReadonlyMap<string, string>;
  /** What happens with finished work, by repository. */
  choices: readonly FinishChoice[];
  selectedId: string | null;
  /** Rows with a settings change in flight. */
  busy: ReadonlySet<string>;
  onOpen: (repositoryId: string) => void;
  onPatch: (view: RepoSyncView, patch: SettingsPatch) => void;
  onChanged: (repositoryId: string, after: RepoSyncSettings) => void;
}

export function RepoList({ api, repos, employees, choices, selectedId, busy, onOpen, onPatch, onChanged }: RepoListProps) {
  const t = useT();
  return (
    <div className="table-wrap">
      <table className="table rp-list">
        <thead>
          <tr>
            <th scope="col">{t("repositories.list.repository")}</th>
            <th scope="col">{t("repositories.list.selected")}</th>
            <th scope="col">{t("repositories.list.workBranch")}</th>
            <th scope="col">{t("repositories.list.keep")}</th>
          </tr>
        </thead>
        <tbody>
          {repos.map((r) => {
            const health = syncHealth(r);
            const keepBlocked = keepUpToDateBlocked(r);
            const rowBusy = busy.has(r.repository_id);
            return (
              <tr key={r.repository_id} className={cx(r.repository_id === selectedId && "rp-row-selected", !r.settings.selected_for_agents && "is-dim")}>
                <td>
                  <button type="button" className="link-btn rp-repo-name" aria-current={r.repository_id === selectedId ? "true" : undefined} onClick={() => onOpen(r.repository_id)}>
                    {r.full_name}
                  </button>
                  <div className="rp-sub">
                    {r.company_id ? <Status tone={health.tone}>{health.label}</Status> : <Status tone="warn">{t("repositories.company.question")}</Status>}
                    {r.pending_conflicts > 0 && (
                      <Badge tone="warn" title={t("repositories.list.conflictsTitle")}>
                        {plural("repositories.list.nConflicts", r.pending_conflicts)}
                      </Badge>
                    )}
                  </div>
                  {(r.state.last_checked_at || r.state.last_synced_at) && (
                    <div className="rp-sub faint rp-when">
                      {r.state.last_checked_at && (
                        <span title={formatDateTime(r.state.last_checked_at)}>
                          {t("repositories.list.lastChecked")}: {formatRelative(r.state.last_checked_at)}
                        </span>
                      )}
                      {r.state.last_synced_at && (
                        <span title={formatDateTime(r.state.last_synced_at)}>
                          {t("repositories.list.lastSynced")}: {formatRelative(r.state.last_synced_at)}
                        </span>
                      )}
                    </div>
                  )}
                </td>
                <td>
                  <Checkbox checked={r.settings.selected_for_agents} disabled={rowBusy} label={t("repositories.list.selectedFor", { name: r.full_name })} hideLabel onChange={(on) => onPatch(r, selectionPatch(on, r))} />
                  <FinishLine choice={choices.find((c) => c.repository_id === r.repository_id)} />
                </td>
                <td>
                  <WorkBranchPicker api={api} view={r} employees={employees} disabled={rowBusy} label={t("repositories.list.workBranchOf", { name: r.full_name })} onChanged={(after) => onChanged(r.repository_id, after)} />
                </td>
                <td>
                  <Checkbox
                    checked={r.settings.keep_up_to_date}
                    disabled={rowBusy || (keepBlocked !== null && !r.settings.keep_up_to_date)}
                    reason={keepBlocked !== null && !r.settings.keep_up_to_date ? keepBlocked : null}
                    label={t("repositories.list.keepRepo", { name: r.full_name })}
                    hideLabel
                    onChange={(on) => onPatch(r, { keep_up_to_date: on })}
                  />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
