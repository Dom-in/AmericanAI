/**
 * Job profiles: the built-in profiles (read-only; clone to change) and the
 * owner's custom ones (create, edit, clone, delete). The editor checks the
 * profile the way aai-jobs does, including unknown tool ids; the backend
 * checks again on save.
 */
import { Copy, Pencil, Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useState } from "react";
import { useAnnounce } from "@/components/Announcer";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Field, IconButton, Skeleton, cx } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { APPROVAL_LABEL, TIER_LABEL, canEdit, cloneTitle, emptyDraft, normalizeTools, orderProfiles, problemsAnnouncement, specToDraft, titleTaken, toolLabel, unknownTools, validateDraft, type SpecDraft, type SpecErrors } from "./logic";
import { ProfilePreview, TierBadge } from "./ProfileViews";
import { APPROVAL_POLICIES, LIMITS, MIN_TIERS, RE_TOOLS, RESEARCH_TOOLS, RE_TOOL_IDS, STANDARD_TOOLS, type ApprovalPolicy, type HireApi, type JobProfile, type MinTier } from "./types";
import "./hire-from-profile.css";

export interface JobProfilesManagerProps {
  api: HireApi;
  /** Called after a profile is created, changed or deleted. */
  onChanged?: (() => void) | undefined;
}

type Load = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; profiles: JobProfile[] };

export function JobProfilesManager({ api, onChanged }: JobProfilesManagerProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    setLoad((l) => (l.status === "ready" ? l : { status: "loading" }));
    api.listProfiles().then(
      (profiles) => live && setLoad({ status: "ready", profiles: orderProfiles(profiles) }),
      (error: unknown) => live && setLoad({ status: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [api, attempt]);

  if (load.status === "loading") return <Skeleton lines={5} />;
  if (load.status === "error") return <ErrorState error={load.error} title={t("hireFromProfile.loadProfilesError")} onRetry={reload} />;
  return (
    <ProfilesList
      api={api}
      profiles={load.profiles}
      onChanged={() => {
        reload();
        onChanged?.();
      }}
    />
  );
}

type EditorMode = { kind: "create" } | { kind: "clone"; source: JobProfile } | { kind: "edit"; profile: JobProfile };

export interface ProfilesListProps {
  api: HireApi;
  profiles: JobProfile[];
  onChanged: () => void;
  /** Open with this editor (tests). */
  initialEditor?: EditorMode | null;
}

/** The manager in a dialog of its own, over the hire dialog that opened it. */
export function JobProfilesDialog({ api, onChanged, onClose }: JobProfilesManagerProps & { onClose: () => void }) {
  const t = useT();
  return (
    <Dialog open size="lg" title={t("hireFromProfile.jobProfiles")} description={t("hireFromProfile.manageLead")} onClose={onClose}>
      <JobProfilesManager api={api} {...(onChanged ? { onChanged } : {})} />
    </Dialog>
  );
}

/** The manager once profiles have arrived. Exported for tests. */
export function ProfilesList({ api, profiles, onChanged, initialEditor = null }: ProfilesListProps) {
  const t = useT();
  const [editor, setEditor] = useState<EditorMode | null>(initialEditor);
  const [viewing, setViewing] = useState<JobProfile | null>(null);
  const [deleting, setDeleting] = useState<JobProfile | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState<unknown>(null);

  async function remove(p: JobProfile) {
    setDeleteBusy(true);
    setDeleteError(null);
    try {
      await api.deleteProfile(p.id, p.version);
      setDeleting(null);
      onChanged();
    } catch (e) {
      setDeleteError(e);
    } finally {
      setDeleteBusy(false);
    }
  }

  return (
    <div className="hfp-manager">
      <div>
        <Button variant="primary" icon={Plus} onClick={() => setEditor({ kind: "create" })}>
          {t("hireFromProfile.newProfile")}
        </Button>
      </div>
      <div className="table-wrap">
        <table className="table hfp-table">
          <thead>
            <tr>
              <th>{t("hireFromProfile.job")}</th>
              <th>{t("hireFromProfile.minModel")}</th>
              <th>{t("hireFromProfile.approvalTitle")}</th>
              <th className="col-num">{t("hireFromProfile.tools")}</th>
              <th>
                <span className="sr-only">{t("hireFromProfile.actions")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {profiles.map((p) => (
              <tr key={p.id}>
                <td>
                  <button type="button" className="hfp-link" onClick={() => setViewing(p)}>
                    {p.spec.title}
                  </button>{" "}
                  {p.origin === "built_in" ? <Badge>{t("hireFromProfile.builtIn")}</Badge> : <Badge tone="accent">{t("hireFromProfile.custom")}</Badge>}
                  {p.cloned_from && <span className="hfp-faint"> {t("hireFromProfile.clonedFrom", { title: profiles.find((x) => x.id === p.cloned_from)?.spec.title ?? p.cloned_from })}</span>}
                </td>
                <td>
                  <TierBadge tier={p.spec.min_tier} />
                </td>
                <td>{APPROVAL_LABEL[p.spec.approval_policy]}</td>
                <td className="col-num num">{p.spec.tools.length}</td>
                <td className="hfp-row-actions">
                  {canEdit(p) && <IconButton icon={Pencil} label={t("hireFromProfile.editProfile", { title: p.spec.title })} onClick={() => setEditor({ kind: "edit", profile: p })} />}
                  <IconButton icon={Copy} label={t("hireFromProfile.cloneProfile", { title: p.spec.title })} onClick={() => setEditor({ kind: "clone", source: p })} />
                  {canEdit(p) && <IconButton icon={Trash2} label={t("hireFromProfile.deleteProfile", { title: p.spec.title })} onClick={() => setDeleting(p)} />}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {viewing && (
        <Dialog open size="lg" title={viewing.spec.title} onClose={() => setViewing(null)}>
          <ProfilePreview profile={viewing} />
        </Dialog>
      )}
      {editor && (
        <ProfileEditor
          api={api}
          mode={editor}
          profiles={profiles}
          onClose={() => setEditor(null)}
          onSaved={() => {
            setEditor(null);
            onChanged();
          }}
        />
      )}
      {deleting && (
        <ConfirmDialog open danger busy={deleteBusy} title={t("hireFromProfile.deleteTitle", { title: deleting.spec.title })} confirmLabel={t("hireFromProfile.delete")} onClose={() => setDeleting(null)} onConfirm={() => void remove(deleting)}>
          <p>{t("hireFromProfile.deleteBody")}</p>
          {deleteError != null && <ErrorState compact error={deleteError} title={t("hireFromProfile.deleteError")} />}
        </ConfirmDialog>
      )}
    </div>
  );
}

function initialDraft(mode: EditorMode, profiles: readonly JobProfile[]): SpecDraft {
  if (mode.kind === "create") return emptyDraft();
  if (mode.kind === "edit") return specToDraft(mode.profile.spec);
  return {
    ...specToDraft(mode.source.spec),
    title: cloneTitle(
      mode.source.spec.title,
      profiles.map((p) => p.spec.title),
    ),
  };
}

export interface ProfileEditorProps {
  api: HireApi;
  mode: EditorMode;
  profiles: JobProfile[];
  onClose: () => void;
  onSaved: (profile: JobProfile) => void;
  /** Show validation messages straight away (tests). */
  initialShowErrors?: boolean;
  /** Start from this draft instead of the mode's (tests). */
  initialDraftOverride?: SpecDraft;
}

export function ProfileEditor({ api, mode, profiles, onClose, onSaved, initialShowErrors = false, initialDraftOverride }: ProfileEditorProps) {
  const t = useT();
  const [draft, setDraft] = useState<SpecDraft>(() => initialDraftOverride ?? initialDraft(mode, profiles));
  const [showErrors, setShowErrors] = useState(initialShowErrors);
  const [newTool, setNewTool] = useState("");
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState<unknown>(null);
  const announce = useAnnounce();
  const formId = useId();

  const result = useMemo(() => validateDraft(draft), [draft]);
  const errors: SpecErrors = result.ok ? {} : result.errors;
  const editingId = mode.kind === "edit" ? mode.profile.id : null;
  if (!errors.title && titleTaken(draft.title, profiles, editingId)) errors.title = t("hireFromProfile.titleTaken");
  const shown = showErrors ? errors : {};
  const errorCount = Object.keys(errors).length;
  const unknown = unknownTools(draft.tools);

  const title = mode.kind === "create" ? t("hireFromProfile.newJobProfile") : mode.kind === "clone" ? t("hireFromProfile.cloneProfile", { title: mode.source.spec.title }) : t("hireFromProfile.editProfile", { title: mode.profile.spec.title });
  const set = <K extends keyof SpecDraft>(key: K, value: SpecDraft[K]) => setDraft((d) => ({ ...d, [key]: value }));
  const toggleTool = (tool: string, on: boolean) => set("tools", on ? normalizeTools([...draft.tools, tool]) : draft.tools.filter((x) => x !== tool));

  async function save() {
    setShowErrors(true);
    if (!result.ok || errorCount > 0) {
      // Said once per attempt; each message also sits under its field.
      announce(problemsAnnouncement(Object.values(errors).filter((m): m is string => !!m), "save"));
      return;
    }
    setBusy(true);
    setSaveError(null);
    try {
      const saved =
        mode.kind === "edit" ? await api.updateProfile(mode.profile.id, mode.profile.version, result.spec) : await api.createProfile(result.spec, mode.kind === "clone" ? mode.source.id : null);
      onSaved(saved);
    } catch (e) {
      setSaveError(e);
    } finally {
      setBusy(false);
    }
  }

  // Field (components/ui) ties each label, hint and error to its control.
  const text = (key: "title" | "summary", label: string, max: number) => (
    <Field label={label} error={shown[key]}>
      {(p) => <input {...p} className="input" value={draft[key]} maxLength={max} onChange={(e) => set(key, e.target.value)} />}
    </Field>
  );
  const area = (key: "duties" | "skills" | "instructions" | "deliverable" | "keywords", label: string, hint: string, rows: number, mono = false) => (
    <Field label={label} hint={hint} error={shown[key]}>
      {(p) => <textarea {...p} className={cx("textarea", mono && "mono")} rows={rows} value={draft[key]} onChange={(e) => set(key, e.target.value)} />}
    </Field>
  );
  const toolsErrorId = `${formId}-tools-error`;

  return (
    <Dialog
      open
      size="lg"
      title={title}
      description={mode.kind === "edit" ? t("hireFromProfile.versionNote", { version: mode.profile.version }) : undefined}
      onClose={onClose}
      footer={
        <>
          {showErrors && errorCount > 0 && <span className="dialog-foot-spread hfp-error-text">{plural("hireFromProfile.fixBeforeSaving", errorCount)}</span>}
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={busy} disabled={showErrors && errorCount > 0} onClick={() => void save()}>
            {t("hireFromProfile.saveProfile")}
          </Button>
        </>
      }
    >
      <div className="hfp-form">
        {mode.kind === "clone" && <p className="hfp-faint">{t("hireFromProfile.cloneNote")}</p>}
        {text("title", t("hireFromProfile.field.title"), LIMITS.title)}
        {text("summary", t("hireFromProfile.field.summary"), LIMITS.summary)}
        <div className="hfp-grid">
          <div className="field">
            <label className="field-label" htmlFor="hfp-ed-tier">
              {t("hireFromProfile.minModel")}
            </label>
            <select id="hfp-ed-tier" className="select" value={draft.min_tier} onChange={(e) => set("min_tier", e.target.value as MinTier)}>
              {MIN_TIERS.map((tier) => (
                <option key={tier} value={tier}>
                  {t("hireFromProfile.orBetter", { tier: TIER_LABEL[tier] })}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label className="field-label" htmlFor="hfp-ed-approval">
              {t("hireFromProfile.approvalTitle")}
            </label>
            <select id="hfp-ed-approval" className="select" value={draft.approval_policy} onChange={(e) => set("approval_policy", e.target.value as ApprovalPolicy)}>
              {APPROVAL_POLICIES.map((a) => (
                <option key={a} value={a}>
                  {APPROVAL_LABEL[a]}
                </option>
              ))}
            </select>
          </div>
          <div className="hfp-checks">
            <label className="hfp-check">
              <input type="checkbox" checked={draft.needs_vision} onChange={(e) => set("needs_vision", e.target.checked)} />
              <span>{t("hireFromProfile.needsVisionCheck")}</span>
            </label>
            <label className="hfp-check">
              <input type="checkbox" checked={draft.requires_authorisation} onChange={(e) => set("requires_authorisation", e.target.checked)} />
              <span>{t("hireFromProfile.needsPurposeCheck")}</span>
            </label>
          </div>
        </div>
        {area("duties", t("hireFromProfile.duties"), t("hireFromProfile.dutiesHint", { max: LIMITS.duties }), 4)}
        {area("skills", t("hireFromProfile.skills"), t("hireFromProfile.skillsHint", { max: LIMITS.skills }), 4)}
        <fieldset className="hfp-tools" aria-describedby={shown.tools ? toolsErrorId : undefined}>
          <legend className="field-label">{t("hireFromProfile.tools")}</legend>
          <ToolGroup title={t("hireFromProfile.builtIn")} tools={[...STANDARD_TOOLS, ...RESEARCH_TOOLS]} selected={draft.tools} onToggle={toggleTool} />
          <ToolGroup title={t("hireFromProfile.reGroup")} tools={RE_TOOLS} selected={draft.tools} onToggle={toggleTool} />
          <p className="hfp-faint">{t("hireFromProfile.reUnlocks", { ids: RE_TOOL_IDS.join(", ") })}</p>
          {unknown.length > 0 && (
            <ul className="hfp-chips" aria-label={t("hireFromProfile.unknownTools")}>
              {unknown.map((tool) => (
                <li key={tool} className="hfp-chip hfp-chip-bad">
                  <span className="mono">{tool}</span>
                  <IconButton icon={Trash2} size={12} label={t("hireFromProfile.removeTool", { tool })} onClick={() => toggleTool(tool, false)} />
                </li>
              ))}
            </ul>
          )}
          <div className="hfp-add-tool">
            <input
              className="input mono"
              aria-label={t("hireFromProfile.toolId")}
              placeholder={t("hireFromProfile.addToolId")}
              value={newTool}
              aria-invalid={shown.tools ? true : undefined}
              aria-describedby={shown.tools ? toolsErrorId : undefined}
              onChange={(e) => setNewTool(e.target.value)}
            />
            <Button
              size="sm"
              disabled={!newTool.trim()}
              onClick={() => {
                toggleTool(newTool.trim(), true);
                setNewTool("");
                setShowErrors(true);
              }}
            >
              {t("hireFromProfile.add")}
            </Button>
          </div>
          {/* Always rendered, like Field's error: a polite region that exists before its text. */}
          <p className="field-error" id={toolsErrorId} aria-live="polite">
            {shown.tools ?? ""}
          </p>
        </fieldset>
        {area("instructions", t("hireFromProfile.field.instructions"), t("hireFromProfile.instructionsHint"), 10, true)}
        {area("deliverable", t("hireFromProfile.field.deliverable"), t("hireFromProfile.deliverableHint"), 4)}
        {area("keywords", t("hireFromProfile.keywords"), t("hireFromProfile.keywordsHint"), 2)}
        {saveError != null && <ErrorState compact error={saveError} title={t("hireFromProfile.saveError")} />}
      </div>
    </Dialog>
  );
}

function ToolGroup({ title, tools, selected, onToggle }: { title: string; tools: readonly string[]; selected: readonly string[]; onToggle: (t: string, on: boolean) => void }) {
  return (
    <div className="hfp-tool-group">
      <p className="hfp-faint">{title}</p>
      <div className="hfp-tool-grid">
        {tools.map((t) => (
          <label key={t} className="hfp-check">
            <input type="checkbox" checked={selected.includes(t)} onChange={(e) => onToggle(t, e.target.checked)} />
            <span className="hfp-check-text">
              <span className="mono">{t}</span>
              {toolLabel(t) !== t && <span className="hfp-faint">{toolLabel(t)}</span>}
            </span>
          </label>
        ))}
      </div>
    </div>
  );
}
