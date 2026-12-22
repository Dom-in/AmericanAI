/** Settings: work branch, branch creation and naming, fork or direct, update strategy, check interval, CI watching. */
import { Save } from "lucide-react";
import { useState } from "react";
import { Button, Field, Panel, Segmented, Switch } from "@/components/ui";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { toast } from "@/lib/toast";
import { BranchName, Loaded, useAdapterLoad } from "./common";
import { FinishChoicePanel } from "./FinishChoice";
import { DEFAULT_BRANCH_PATTERN, INTERVAL_OPTIONS, SAMPLE_VARS, MAX_CI_FIX_ATTEMPTS, MIN_CI_FIX_ATTEMPTS, diffSettings, formatInterval, isEmptyPatch, patternPreview, validateFixAttempts, validateInterval, validateMode, validateUpstreamRemote } from "./logic";
import type { CiWatchSettings, FinishChoice, RemoteMode, RepoSyncSettings, RepoSyncView, RepositoriesApi, UpdateStrategy } from "./types";
import { PrCommentsPanel } from "../pr-comments/PrCommentsPanel";
import { ForgetRepository } from "./ForgetRepository";
import { RepoCompany } from "./RepoCompany";
import { WorkBranchPicker } from "./WorkBranchPicker";
import { useT } from "@/lib/i18n";

export interface SettingsTabProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  onChanged: (after: RepoSyncSettings) => void;
  /** What happens with finished work; undefined until it is known. */
  choice?: FinishChoice | undefined;
  onChoice?: ((choice: FinishChoice) => void) | undefined;
  /** The repository's company or project changed: read the list again. */
  onCompany: () => void;
  /** The repository was removed from the app. */
  onForgotten?: (() => void) | undefined;
}

interface Draft {
  allow_new_branches: boolean;
  branch_pattern: string;
  mode: RemoteMode;
  strategy: UpdateStrategy;
  interval_seconds: number;
}

const draftOf = (s: RepoSyncSettings): Draft => ({
  allow_new_branches: s.allow_new_branches,
  branch_pattern: s.branch_pattern,
  mode: s.mode,
  strategy: s.strategy,
  interval_seconds: s.interval_seconds,
});

export function SettingsTab({ api, view, employees, onChanged, choice, onChoice, onCompany, onForgotten }: SettingsTabProps) {
  const t = useT();
  const [draft, setDraft] = useState<Draft>(() => draftOf(view.settings));
  const [busy, setBusy] = useState(false);
  const set = (change: Partial<Draft>) => setDraft((d) => ({ ...d, ...change }));

  const preview = patternPreview(draft.branch_pattern);
  const patternError = draft.allow_new_branches ? preview.error : null;
  const modeError = validateMode(draft.mode);
  const intervalError = validateInterval(draft.interval_seconds);
  const patch = diffSettings(view.settings, draft);
  const dirty = !isEmptyPatch(patch);
  const invalid = Boolean(patternError || modeError || intervalError);

  const save = async () => {
    setBusy(true);
    try {
      const change = await api.setSettings(view.repository_id, patch);
      toast("success", t("repositories.settings.saved"), change.resumed_polling ? t("repositories.settings.resumed") : undefined);
      setDraft(draftOf(change.after));
      onChanged(change.after);
    } catch (e) {
      toast("error", t("repositories.settings.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const fork = draft.mode.mode === "fork" ? draft.mode : null;
  const intervalOptions = INTERVAL_OPTIONS.some((o) => o.value === draft.interval_seconds) ? INTERVAL_OPTIONS : [...INTERVAL_OPTIONS, { value: draft.interval_seconds, label: formatInterval(draft.interval_seconds) }];

  return (
    <div className="rp-stack">
      {choice && <FinishChoicePanel key={String(choice.opens_itself)} api={api} choice={choice} onChanged={(c) => onChoice?.(c)} />}
      {view.company_id && <RepoCompany api={api} view={view} onSaved={onCompany} />}
      <Panel title={t("repositories.list.workBranch")}>
        <div className="rp-form">
          <div className="field">
            <span className="field-label">{t("repositories.settings.workBranchLabel")}</span>
            <div>
              <WorkBranchPicker api={api} view={view} employees={employees} onChanged={onChanged} />
            </div>
            <p className="field-hint">{t("repositories.settings.workBranchHint")}</p>
          </div>
        </div>
      </Panel>

      <Panel title={t("repositories.settings.newBranchesTitle")}>
        <div className="rp-form">
          <Switch checked={draft.allow_new_branches} onChange={(v) => set({ allow_new_branches: v })} label={t("repositories.settings.mayCreate")} />
          {!draft.allow_new_branches && <p className="muted">{t("repositories.settings.noNewBranches", { branch: view.work_branch })}</p>}
        </div>
      </Panel>

      {/* Closed unless a value inside is wrong or far from the usual. */}
      <MoreOptions startOpen={Boolean(patternError || modeError || intervalError || fork)}>
        {draft.allow_new_branches && (
          <Panel title={t("repositories.settings.pattern")}>
            <div className="rp-form">
              <Field
                label={t("repositories.settings.pattern")}
                error={patternError}
                hint={
                  <>
                    {t("repositories.settings.variables")} <span className="mono">{"{employee}"}</span>, <span className="mono">{"{task-slug}"}</span>, <span className="mono">{"{task-id}"}</span>. {t("repositories.settings.prefixHint", { prefix: "dom/" })}
                  </>
                }
              >
                {(p) => <input {...p} className="input mono" value={draft.branch_pattern} placeholder={DEFAULT_BRANCH_PATTERN} spellCheck={false} onChange={(e) => set({ branch_pattern: e.currentTarget.value })} />}
              </Field>
              {preview.name && (
                <p className="rp-preview" aria-live="polite">
                  <span className="muted">{t("repositories.settings.example", { employee: SAMPLE_VARS.employee, task: SAMPLE_VARS.task_title })} </span>
                  <BranchName name={preview.name} />
                </p>
              )}
            </div>
          </Panel>
        )}
        <Panel title={t("repositories.settings.whereTitle")}>
          <div className="rp-form">
            <Segmented
              label={t("repositories.settings.whereTitle")}
              value={draft.mode.mode}
              options={[
                { value: "direct", label: t("repositories.settings.direct") },
                { value: "fork", label: t("repositories.settings.fork") },
              ]}
              onChange={(m) => set({ mode: m === "direct" ? { mode: "direct" } : { mode: "fork", upstream_remote: fork?.upstream_remote ?? "upstream", upstream_url: fork?.upstream_url ?? null } })}
            />
            {fork ? (
              <>
                <p className="muted">{t("repositories.settings.forkBody", { branch: view.work_branch })}</p>
                <Field label={t("repositories.settings.upstreamName")} error={validateUpstreamRemote(fork.upstream_remote)}>
                  {(p) => <input {...p} className="input mono" value={fork.upstream_remote} spellCheck={false} onChange={(e) => set({ mode: { ...fork, upstream_remote: e.currentTarget.value } })} />}
                </Field>
                <Field label={t("repositories.settings.upstreamUrl")} optional hint={t("repositories.settings.upstreamUrlHint")} error={validateUpstreamRemote(fork.upstream_remote) ? null : modeError}>
                  {(p) => <input {...p} className="input mono" value={fork.upstream_url ?? ""} placeholder="https://github.com/owner/name.git" spellCheck={false} onChange={(e) => set({ mode: { ...fork, upstream_url: e.currentTarget.value || null } })} />}
                </Field>
              </>
            ) : (
              <p className="muted">{t("repositories.settings.directBody", { branch: view.work_branch })}</p>
            )}
          </div>
        </Panel>

        <Panel title={t("repositories.settings.keepTitle")}>
          <div className="rp-form">
            <div className="field">
              <span className="field-label">{t("repositories.settings.whenMoves", { branch: view.work_branch })}</span>
              <Segmented
                label={t("repositories.settings.strategy")}
                value={draft.strategy}
                options={[
                  { value: "rebase", label: t("repositories.outcome.rebased") },
                  { value: "merge", label: t("repositories.outcome.merged") },
                ]}
                onChange={(s) => set({ strategy: s })}
              />
              <p className="field-hint">
                {t(draft.strategy === "rebase" ? "repositories.settings.rebaseHint" : "repositories.settings.mergeHint")}
              </p>
            </div>
            <Field label={t("repositories.settings.checkFor")} error={intervalError}>
              {(p) => (
                <select {...p} className="select" value={draft.interval_seconds} onChange={(e) => set({ interval_seconds: Number(e.currentTarget.value) })}>
                  {intervalOptions.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
        </Panel>
      </MoreOptions>

      <div className="rp-actions">
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setDraft(draftOf(view.settings))}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || invalid} busy={busy} onClick={() => void save()}>
          {t("repositories.settings.save")}
        </Button>
      </div>

      {view.settings.selected_for_agents && (githubOnlyOff(view) ? <GitHubOnlyPanel /> : <CiWatchPanel api={api} view={view} />)}
      {view.settings.selected_for_agents && !githubOnlyOff(view) && <PrCommentsPanel repositoryId={view.repository_id} employees={employees} />}
      {onForgotten && <ForgetRepository api={api} view={view} onForgotten={onForgotten} />}
    </div>
  );
}

// ---- CI watching (aai-ciwatch) ----------------------------------------------------------

/** Test-failure fixes and review-comment tasks read GitHub's own APIs: elsewhere they are switched off, with the reason. */
export function githubOnlyOff(view: Pick<RepoSyncView, "provider">): boolean {
  return view.provider === "forgejo";
}

function GitHubOnlyPanel() {
  const t = useT();
  return (
    <Panel title={t("repositories.ciWatch.title")}>
      <div className="rp-form">
        <Switch checked={false} onChange={() => undefined} label={t("repositories.ciWatch.switch")} disabled />
        <p className="muted">{t("forgejoAccount.why.testFixes")}</p>
      </div>
    </Panel>
  );
}

/**
 * "Watch CI on agent PRs" and the fix-attempt cap. Saved on its own
 * (`ci_watch_settings_set`), separately from the sync settings above. Shown
 * only for repositories selected for agents: deselecting one stops watching
 * without touching this switch.
 */
function CiWatchPanel({ api, view }: { api: RepositoriesApi; view: RepoSyncView }) {
  const t = useT();
  const id = view.repository_id;
  const { load, reload, set } = useAdapterLoad(() => api.ciWatchSettings(id), `ci:${id}`);
  return (
    <Panel title={t("repositories.ciWatch.title")}>
      <Loaded load={load} title={t("repositories.ciWatch.loadFailed")} onRetry={reload} lines={2}>
        {(saved) => <CiWatchForm key={`${saved.enabled}:${saved.max_fix_attempts}`} api={api} repositoryId={id} saved={saved} onSaved={set} />}
      </Loaded>
    </Panel>
  );
}

function CiWatchForm({ api, repositoryId, saved, onSaved }: { api: RepositoriesApi; repositoryId: string; saved: CiWatchSettings; onSaved: (s: CiWatchSettings) => void }) {
  const t = useT();
  const [draft, setDraft] = useState<CiWatchSettings>(saved);
  const [busy, setBusy] = useState(false);
  const attemptsError = validateFixAttempts(draft.max_fix_attempts);
  const dirty = draft.enabled !== saved.enabled || draft.max_fix_attempts !== saved.max_fix_attempts;

  const save = async () => {
    setBusy(true);
    try {
      await api.setCiWatchSettings(repositoryId, draft);
      onSaved(draft);
      toast("success", t(draft.enabled ? "repositories.ciWatch.on" : "repositories.ciWatch.off"));
    } catch (e) {
      toast("error", t("repositories.ciWatch.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div className="rp-form">
        <Switch checked={draft.enabled} onChange={(v) => setDraft({ ...draft, enabled: v })} label={t("repositories.ciWatch.switch")} />
        <p className="muted">{t("repositories.ciWatch.body")}</p>
        {draft.enabled && (
          <Field label={t("repositories.ciWatch.attempts")} error={attemptsError} hint={t("repositories.ciWatch.attemptsHint", { min: MIN_CI_FIX_ATTEMPTS, max: MAX_CI_FIX_ATTEMPTS })}>
            {(p) => <input {...p} className="input rp-num-input" type="number" min={MIN_CI_FIX_ATTEMPTS} max={MAX_CI_FIX_ATTEMPTS} step={1} value={draft.max_fix_attempts} onChange={(e) => setDraft({ ...draft, max_fix_attempts: e.currentTarget.valueAsNumber })} />}
          </Field>
        )}
      </div>
      <div className="rp-actions">
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setDraft(saved)}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || Boolean(attemptsError)} busy={busy} onClick={() => void save()}>
          {t("repositories.ciWatch.save")}
        </Button>
      </div>
    </>
  );
}
