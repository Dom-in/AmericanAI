/**
 * Project setup: what the repository is made of, how it asks to be
 * contributed to, the check plan that mirrors its CI locally, build limits
 * and missing prerequisites. Everything detected is repository data and is
 * shown as plain text with where it came from.
 */
import { Download, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Badge, Button, EmptyState, Panel } from "@/components/ui";
import { formatRelative } from "@/lib/format";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { toast } from "@/lib/toast";
import { DerivedFrom, Loaded, useAdapterLoad } from "./common";
import { canInstall, commitStyleLabel, languagesOf, missingLabel, missingPrereqs, prereqLabel, targetBranch } from "./logic";
import type { PrereqStatus, ProjectSetupView, RepoSyncView, RepositoriesApi } from "./types";
import { useT, plural } from "@/lib/i18n";
import { CheckPlanEditor } from "./CheckPlanEditor";
import { BuildSettingsForm } from "./BuildSettingsForm";

export interface ProjectSetupTabProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  /** Another part of the app asks who installs it (the prerequisite popup). Only offered for tools with an install recipe. */
  onInstallPrereq: (prereq: PrereqStatus, view: RepoSyncView) => void;
}

export function ProjectSetupTab({ api, view, onInstallPrereq }: ProjectSetupTabProps) {
  const t = useT();
  const id = view.repository_id;
  const { load, reload, set } = useAdapterLoad(() => api.projectSetup(id), id);
  return (
    <Loaded load={load} title={t("repositories.setup.loadFailed")} onRetry={reload} lines={6}>
      {(setup) => <ProjectSetupBody key={setup.detected_at ?? "not-detected"} api={api} view={view} setup={setup} onInstallPrereq={onInstallPrereq} onSetup={set} onReload={reload} />}
    </Loaded>
  );
}

export interface ProjectSetupBodyProps extends ProjectSetupTabProps {
  setup: ProjectSetupView;
  onSetup: (setup: ProjectSetupView) => void;
  /** Read the setup again (after a save was refused because the plan changed meanwhile). */
  onReload: () => void;
}

export function ProjectSetupBody({ api, view, setup, onInstallPrereq, onSetup, onReload }: ProjectSetupBodyProps) {
  const t = useT();
  const [detecting, setDetecting] = useState(false);
  const detect = async () => {
    setDetecting(true);
    try {
      onSetup(await api.detectProject(view.repository_id));
      toast("success", t("repositories.setup.detected"));
    } catch (e) {
      toast("error", t("repositories.setup.detectFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setDetecting(false);
    }
  };
  const p = setup.profile;
  const record = setup.plan;
  if (!p || !record) {
    return (
      <div className="rp-stack">
        <EmptyState
          compact
          title={t("repositories.setup.notDetected")}
          actions={
            <Button size="sm" icon={RefreshCw} busy={detecting} onClick={() => void detect()}>
              {t("repositories.setup.detectNow")}
            </Button>
          }
        >
          {t("repositories.setup.notDetectedBody")}
        </EmptyState>
        <BuildSettingsForm api={api} view={view} setup={setup} onSetup={onSetup} />
      </div>
    );
  }
  const languages = languagesOf(p.toolchains);
  const target = targetBranch(p);
  const rules = [...p.contribution_rules, ...p.style_rules];
  const missing = missingPrereqs(setup.prereqs);

  return (
    <div className="rp-stack">
      <div className="rp-toolbar">
        <span className="muted">{setup.detected_at ? t("repositories.setup.detectedWhen", { when: formatRelative(setup.detected_at) }) : t("repositories.setup.detectedFrom")}</span>
        <Button size="sm" icon={RefreshCw} busy={detecting} onClick={() => void detect()}>
          {t("repositories.setup.detectAgain")}
        </Button>
      </div>

      {missing.length > 0 && (
        <Panel title={t("repositories.setup.missing")}>
          <ul className="rp-prereqs">
            {missing.map((m) => (
              <li key={m.id}>
                <div>
                  <strong>{missingLabel(m)}</strong>
                  <div className="rp-sub muted">{m.needed_by}</div>
                  {m.message && <div className="rp-sub muted">{m.message}</div>}
                </div>
                {canInstall(m) && (
                  <Button size="sm" icon={Download} onClick={() => onInstallPrereq(m, view)}>
                    {t("repositories.setup.install")}
                  </Button>
                )}
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <CheckPlanEditor key={record.revision} api={api} view={view} record={record} onSaved={(plan) => onSetup({ ...setup, plan })} onReload={onReload} />
      <MoreOptions label={t("repositories.setup.foundTitle")} startOpen={Boolean(target.branch && target.branch !== view.work_branch)}>
        <Panel title={t("repositories.setup.languages")}>
          {languages.length === 0 ? (
            <p className="muted">{t("repositories.setup.noLanguage")}</p>
          ) : (
            <div className="rp-chips">
              {languages.map((l) => (
                <Badge key={l}>{l}</Badge>
              ))}
            </div>
          )}
          <dl className="dl rp-dl">
            {p.toolchains.cargo && (
              <>
                <dt>Rust</dt>
                <dd>
                  <span className="mono">{p.toolchains.cargo.manifest}</span>
                  {p.toolchains.cargo.is_workspace ? plural("repositories.setup.workspaceOf", p.toolchains.cargo.members) : ""}
                  {p.toolchains.cargo.rust_version ? t("repositories.setup.rustOrNewer", { version: p.toolchains.cargo.rust_version }) : ""}
                  {p.toolchains.rust_toolchain && (
                    <>
                      {`${t("repositories.setup.pinnedTo", { version: p.toolchains.rust_toolchain.value })} `}
                      <DerivedFrom sources={[p.toolchains.rust_toolchain.source]} />
                    </>
                  )}
                </dd>
              </>
            )}
            {p.toolchains.dotnet && (
              <>
                <dt>{".NET"}</dt>
                <dd>
                  {plural("repositories.setup.projects", p.toolchains.dotnet.project_count)}
                  {p.toolchains.dotnet.target_frameworks.length > 0 ? `, ${p.toolchains.dotnet.target_frameworks.join(", ")}` : ""}
                  {p.toolchains.dotnet.global_json_sdk ? `, SDK ${p.toolchains.dotnet.global_json_sdk} (global.json)` : ""}
                </dd>
              </>
            )}
            {p.toolchains.node.length > 0 && (
              <>
                <dt>Node</dt>
                <dd>{p.toolchains.node.map((n) => `${n.dir || t("repositories.setup.root")}: ${n.manager}${n.engines_node ? `, node ${n.engines_node}` : ""}`).join("; ")}</dd>
              </>
            )}
            {p.toolchains.lua_files > 0 && (
              <>
                <dt>Lua</dt>
                <dd>{plural(p.toolchains.walk_capped ? "repositories.setup.filesCapped" : "repositories.setup.files", p.toolchains.lua_files)}</dd>
              </>
            )}
            {p.toolchains.powershell_scripts > 0 && (
              <>
                <dt>PowerShell</dt>
                <dd>{plural("repositories.setup.scripts", p.toolchains.powershell_scripts)}</dd>
              </>
            )}
          </dl>
          {record.effective.prerequisites.length > 0 && (
            <>
              <h3 className="rp-h3">{t("repositories.setup.ciSetsUp")}</h3>
              <ul className="rp-plain">
                {record.effective.prerequisites.map((pr, i) => (
                  <li key={i}>
                    {prereqLabel(pr.kind)} <DerivedFrom sources={[pr.source]} />
                  </li>
                ))}
              </ul>
            </>
          )}
        </Panel>

        <Panel title={t("repositories.setup.rules")}>
          <dl className="dl rp-dl">
            <dt>{t("repositories.setup.prTarget")}</dt>
            <dd>
              {target.branch ? <span className="mono">{target.branch}</span> : <span className="muted">{t("repositories.setup.unknown")}</span>}
              {target.source ? (
                <>
                  {" "}
                  <DerivedFrom sources={[target.source]} />
                </>
              ) : (
                <span className="muted"> {t("repositories.setup.defaultBranch")}</span>
              )}
              {target.branch && target.branch !== view.work_branch && <div className="rp-warn">{t("repositories.setup.targetDiffers", { work: view.work_branch, target: target.branch })}</div>}
            </dd>
            <dt>{t("repositories.setup.commitStyle")}</dt>
            <dd>
              {commitStyleLabel(p.commit_convention)}
              {p.commit_convention.template && (
                <>
                  {" "}
                  <DerivedFrom sources={[p.commit_convention.template.source]} />
                </>
              )}
              {p.commit_convention.example && <div className="mono rp-sub">{p.commit_convention.example}</div>}
              {p.commit_convention.history_match_percent !== null && <div className="rp-sub muted">{t("repositories.setup.historyMatch", { percent: p.commit_convention.history_match_percent })}</div>}
            </dd>
          </dl>
          {rules.length > 0 && (
            <ul className="rp-rules">
              {rules.map((r, i) => (
                <li key={i}>
                  <span>{r.value}</span> <DerivedFrom sources={[r.source]} />
                </li>
              ))}
            </ul>
          )}
        </Panel>
      </MoreOptions>
      <BuildSettingsForm api={api} view={view} setup={setup} onSetup={onSetup} />
    </div>
  );
}
