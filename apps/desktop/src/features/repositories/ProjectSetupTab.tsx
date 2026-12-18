/**
 * Project setup: what the repository is made of, how it asks to be
 * contributed to, the check plan that mirrors its CI locally, build limits
 * and missing prerequisites. Everything detected is repository data and is
 * shown as plain text with where it came from.
 */
import { ArrowDown, ArrowUp, Download, Plus, RefreshCw, Save, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Badge, Button, EmptyState, Field, IconButton, Panel, Switch } from "@/components/ui";
import { announce } from "@/lib/announce";
import { formatRelative } from "@/lib/format";
import { toast } from "@/lib/toast";
import { DerivedFrom, Loaded, useAdapterLoad } from "./common";
import {
  canInstall,
  commitStyleLabel,
  diskGuardTripped,
  isConflict,
  languagesOf,
  missingLabel,
  missingPrereqs,
  moveStep,
  newStep,
  prereqLabel,
  removeStep,
  sameBuild,
  stepsKey,
  targetBranch,
  triggerLabel,
  updateStep,
  validateBuild,
  validatePlan,
} from "./logic";
import type { BuildSettings, CheckPlan, CheckStep, PlanRecord, PrereqStatus, ProjectSetupView, RepoSyncView, RepositoriesApi } from "./types";
import { useT, plural, tr } from "@/lib/i18n";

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

      <CheckPlanEditor key={record.revision} api={api} view={view} record={record} onSaved={(plan) => onSetup({ ...setup, plan })} onReload={onReload} />
      <BuildSettingsForm api={api} view={view} setup={setup} onSetup={onSetup} />
    </div>
  );
}

// ---- Check plan ---------------------------------------------------------------------

function CheckPlanEditor({ api, view, record, onSaved, onReload }: { api: RepositoriesApi; view: RepoSyncView; record: PlanRecord; onSaved: (plan: PlanRecord) => void; onReload: () => void }) {
  const current = record.effective;
  const t = useT();
  const [steps, setSteps] = useState<CheckStep[]>(current.steps);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  const dirty = stepsKey(steps) !== stepsKey(current.steps);
  const plan: CheckPlan = { ...current, steps };
  const errors = validatePlan(plan);
  const errorCount = Object.keys(errors).length;

  const listRef = useRef<HTMLOListElement>(null);
  /** The Move button pressed last: it keeps focus after the list re-renders in the new order. */
  const refocus = useRef<string | null>(null);
  useEffect(() => {
    const key = refocus.current;
    if (!key) return;
    refocus.current = null;
    const button = listRef.current?.querySelector<HTMLElement>(`[data-move="${CSS.escape(key)}"]`);
    if (button && document.activeElement !== button) button.focus();
  }, [steps]);

  const move = (from: number, to: number, focusKey: string) => {
    if (to < 0 || to >= steps.length) return;
    refocus.current = focusKey;
    setSteps(moveStep(steps, from, to));
    announce(t("repositories.plan.moved", { position: to + 1, total: steps.length }));
  };

  const save = async () => {
    setBusy(true);
    try {
      onSaved(await api.saveCheckPlan(view.repository_id, plan, record.revision));
      toast("success", t("repositories.plan.saved"));
    } catch (e) {
      if (isConflict(e)) setConflict(true);
      else toast("error", t("repositories.plan.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const useDetected = async () => {
    setBusy(true);
    try {
      onSaved(await api.resetCheckPlan(view.repository_id));
      toast("success", t("repositories.plan.usingDetected"));
    } catch (e) {
      toast("error", t("repositories.plan.resetFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Panel
      title={t("repositories.plan.title")}
      actions={
        <Button size="sm" icon={Plus} disabled={steps.length >= 60} onClick={() => setSteps((s) => [...s, newStep(s)])}>
          {t("repositories.plan.addStep")}
        </Button>
      }
    >
      <p className="muted rp-intro">{t("repositories.plan.intro")}</p>
      {record.owner_edited && record.detected_differs && (
        <div className="rp-warn" role="status">
          {t("repositories.plan.ciChanged")}{" "}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void useDetected()}>
            {t("repositories.plan.useDetected")}
          </Button>
        </div>
      )}
      {conflict && (
        <div className="rp-warn" role="alert">
          {t("repositories.plan.conflict")}{" "}
          <Button size="sm" variant="ghost" onClick={onReload}>
            {t("repositories.plan.reload")}
          </Button>
        </div>
      )}
      {steps.length === 0 ? (
        <EmptyState compact title={t("repositories.plan.noChecks")}>
          {t("repositories.plan.noChecksBody")}
        </EmptyState>
      ) : (
        <ol className="rp-steps" ref={listRef}>
          {steps.map((s, i) => (
            <li key={s.id} className={s.enabled ? "rp-step" : "rp-step is-off"}>
              <div className="rp-step-head">
                <span className="rp-step-n num">{i + 1}</span>
                <input className="input rp-step-title" aria-label={t("repositories.plan.stepTitle", { n: i + 1 })} value={s.title} onChange={(e) => setSteps(updateStep(steps, s.id, { title: e.currentTarget.value }))} />
                <Badge>{tr(`repositories.stepKind.${s.kind}`, s.kind)}</Badge>
                <Switch compact checked={s.enabled} label={t("repositories.plan.runStep", { n: i + 1 })} onChange={(v) => setSteps(updateStep(steps, s.id, { enabled: v, needs_review: v ? null : s.needs_review }))} />
                {/* aria-disabled, not disabled: a button disabled by its own move would drop focus to the page. */}
                <IconButton icon={ArrowUp} label={t("repositories.plan.moveUp", { n: i + 1 })} aria-disabled={i === 0 || undefined} data-move={`${s.id}:up`} onClick={() => move(i, i - 1, `${s.id}:up`)} />
                <IconButton icon={ArrowDown} label={t("repositories.plan.moveDown", { n: i + 1 })} aria-disabled={i === steps.length - 1 || undefined} data-move={`${s.id}:down`} onClick={() => move(i, i + 1, `${s.id}:down`)} />
                <IconButton icon={Trash2} label={t("repositories.plan.remove", { n: i + 1 })} onClick={() => setSteps(removeStep(steps, s.id))} />
              </div>
              <textarea
                className="textarea mono rp-step-cmd"
                aria-label={t("repositories.plan.command", { n: i + 1 })}
                aria-invalid={errors[s.id] ? true : undefined}
                aria-describedby={errors[s.id] ? `rp-step-${s.id}-err` : undefined}
                rows={Math.min(6, Math.max(1, s.command.split("\n").length))}
                spellCheck={false}
                value={s.command}
                onChange={(e) => setSteps(updateStep(steps, s.id, { command: e.currentTarget.value }))}
              />
              <div className="rp-step-meta">
                <span>{triggerLabel(s.trigger)}</span>
                {s.working_directory && <span className="mono">{t("repositories.plan.inFolder", { folder: s.working_directory })}</span>}
                {s.shell !== "direct" && <span>{s.shell}</span>}
                <DerivedFrom sources={s.sources} />
              </div>
              {s.needs_review && <p className="rp-warn">{t("repositories.plan.needsReview", { reason: s.needs_review })}</p>}
              {/* Linked to the command, not an alert: it changes as the owner types. */}
              {errors[s.id] && (
                <p className="field-error" id={`rp-step-${s.id}-err`}>
                  {errors[s.id]}
                </p>
              )}
            </li>
          ))}
        </ol>
      )}
      {current.skipped.length > 0 && (
        <details className="rp-details">
          <summary>{t("repositories.plan.leftOut", { count: current.skipped.length })}</summary>
          <ul className="rp-plain">
            {current.skipped.map((sk, i) => (
              <li key={i}>
                {sk.what}: {sk.reason} <DerivedFrom sources={[sk.source]} />
              </li>
            ))}
          </ul>
        </details>
      )}
      <div className="rp-actions">
        {errors[""] && <span className="field-error">{errors[""]}</span>}
        {errorCount > 0 && !errors[""] && <span className="field-error">{plural("repositories.plan.fixSteps", errorCount)}</span>}
        {record.owner_edited && !record.detected_differs && (
          <Button variant="ghost" disabled={busy} onClick={() => void useDetected()}>
            {t("repositories.plan.useDetected")}
          </Button>
        )}
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setSteps(current.steps)}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || errorCount > 0 || conflict} busy={busy} onClick={() => void save()}>
          {t("repositories.plan.save")}
        </Button>
      </div>
    </Panel>
  );
}

// ---- Build settings ------------------------------------------------------------------

function BuildSettingsForm({ api, view, setup, onSetup }: { api: RepositoriesApi; view: RepoSyncView; setup: ProjectSetupView; onSetup: (s: ProjectSetupView) => void }) {
  const t = useT();
  const [draft, setDraft] = useState<BuildSettings>(setup.build);
  const [busy, setBusy] = useState(false);
  const errors = validateBuild(draft);
  const dirty = !sameBuild(draft, setup.build);
  const free = setup.free_disk_gb;

  const save = async () => {
    setBusy(true);
    try {
      const saved = await api.saveBuildSettings(view.repository_id, { ...draft, target_dir: draft.target_dir?.trim() || null });
      onSetup({ ...setup, build: saved });
      setDraft(saved);
      toast("success", t("repositories.build.saved"));
    } catch (e) {
      toast("error", t("repositories.build.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Panel title={t("repositories.build.title")}>
      <div className="rp-form">
        <Field label={t("repositories.build.folder")} optional error={errors.target_dir ?? null} hint={t("repositories.build.folderHint")}>
          {(p) => <input {...p} className="input mono" value={draft.target_dir ?? ""} placeholder={t("repositories.build.folderPlaceholder")} spellCheck={false} onChange={(e) => setDraft({ ...draft, target_dir: e.currentTarget.value || null })} />}
        </Field>
        <Field label={t("repositories.build.parallel")} error={errors.max_parallel_builds ?? null} hint={t("repositories.build.parallelHint")}>
          {(p) => <input {...p} className="input rp-num-input" type="number" min={1} max={16} step={1} value={draft.max_parallel_builds} onChange={(e) => setDraft({ ...draft, max_parallel_builds: e.currentTarget.valueAsNumber })} />}
        </Field>
        <Field
          label={t("repositories.build.disk")}
          error={errors.min_free_disk_gb ?? null}
          hint={free !== null ? t("repositories.build.freeNow", { free }) : t("repositories.build.diskHint")}
        >
          {(p) => <input {...p} className="input rp-num-input" type="number" min={0} step={1} value={draft.min_free_disk_gb} onChange={(e) => setDraft({ ...draft, min_free_disk_gb: e.currentTarget.valueAsNumber })} />}
        </Field>
        {diskGuardTripped(draft, free) && <p className="rp-warn" role="alert">{t("repositories.build.refused", { free: free ?? 0 })}</p>}
      </div>
      <div className="rp-actions">
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setDraft(setup.build)}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || Object.keys(errors).length > 0} busy={busy} onClick={() => void save()}>
          {t("repositories.build.save")}
        </Button>
      </div>
    </Panel>
  );
}
