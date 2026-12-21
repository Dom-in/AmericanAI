/**
 * "Describe the job": the owner says in a sentence what they need, reads and
 * changes the draft, and saves it as a job profile. Nobody is hired and
 * nothing is allowed here; see README.md for what comes next.
 */
import { ArrowRight } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useAnnounce } from "@/components/Announcer";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import type { ConnectedPool, ConnectedPoolItem } from "@/features/company-wizard/types";
import { ProfileEditor } from "@/features/hire-from-profile/JobProfilesManager";
import { normalizeTools, specToDraft, toolLabel, validateDraft, type SpecDraft } from "@/features/hire-from-profile/logic";
import { KNOWN_TOOLS, LIMITS, type HireApi, type JobProfile, type MinTier } from "@/features/hire-from-profile/types";
import type { DraftRequest, DraftedJob } from "@/lib/api-jobs";
import { focusProgrammatically } from "@/lib/focusReturn";
import { useT } from "@/lib/i18n";
import { LEVELS, MAX_DESCRIPTION, basisText, canDraft, skipText, writerRef, writers } from "./logic";
import "./hire-by-describing.css";

export interface DescribeApi {
  draftJob(request: DraftRequest): Promise<DraftedJob>;
  listConnectedPool(): Promise<ConnectedPool>;
  /** For saving the accepted draft. */
  hire: HireApi;
}

export interface DescribeJobDialogProps {
  api: DescribeApi;
  companyId: string;
  companyName: string;
  onClose: () => void;
  /** The accepted draft, saved as a job profile. */
  onSaved: (profile: JobProfile) => void;
  /** Offers "pick a ready-made job instead" when given. */
  onPickReady?: () => void;
  initialDescription?: string;
  /** Open on this draft (tests). */
  initialDrafted?: DraftedJob;
  /** AIs already known (tests); otherwise requested. */
  initialPool?: ConnectedPoolItem[];
}

export function DescribeJobDialog({ api, companyId, companyName, onClose, onSaved, onPickReady, initialDescription = "", initialDrafted, initialPool }: DescribeJobDialogProps) {
  const t = useT();
  const announce = useAnnounce();
  const [description, setDescription] = useState(initialDescription);
  const [pool, setPool] = useState<ConnectedPoolItem[]>(initialPool ?? []);
  const [poolError, setPoolError] = useState<unknown>(null);
  const [writer, setWriter] = useState("");
  const [drafted, setDrafted] = useState<DraftedJob | null>(initialDrafted ?? null);
  const [form, setForm] = useState<SpecDraft | null>(initialDrafted ? specToDraft(initialDrafted.draft.spec) : null);
  const [everything, setEverything] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const headingRef = useRef<HTMLParagraphElement>(null);
  const live = useRef(true);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  useEffect(() => {
    if (initialPool) return;
    let current = true;
    api.listConnectedPool().then(
      (p) => current && setPool(p.items),
      (e: unknown) => current && setPoolError(e),
    );
    return () => {
      current = false;
    };
  }, [api, initialPool]);

  // The form that had the focus is gone: go to the note that says where the draft came from.
  useEffect(() => {
    if (drafted && headingRef.current) focusProgrammatically(headingRef.current);
  }, [drafted]);

  const able = useMemo(() => writers(pool), [pool]);
  const picked = able.find((i) => i.id === writer) ?? null;
  const checked = useMemo(() => (form ? validateDraft(form) : null), [form]);

  async function draft(e: FormEvent) {
    e.preventDefault();
    if (busy || !canDraft(description)) return;
    setBusy(true);
    setError(null);
    try {
      const result = await api.draftJob({ description: description.trim(), company_id: companyId, model: writerRef(able, writer) });
      if (!live.current) return;
      setDrafted(result);
      setForm(specToDraft(result.draft.spec));
      announce(basisText(result));
    } catch (err) {
      if (live.current) setError(err);
    } finally {
      if (live.current) setBusy(false);
    }
  }

  async function save() {
    if (busy || !checked?.ok) return;
    setBusy(true);
    setError(null);
    try {
      const profile = await api.hire.createProfile(checked.spec, null);
      if (live.current) onSaved(profile);
    } catch (err) {
      if (live.current) {
        setError(err);
        setBusy(false);
      }
    }
  }

  if (drafted && form && everything) {
    return <ProfileEditor api={api.hire} mode={{ kind: "create" }} profiles={[]} initialDraftOverride={form} onClose={() => setEverything(false)} onSaved={onSaved} />;
  }

  if (!drafted || !form) {
    return (
      <Dialog
        open
        onClose={onClose}
        title={t("hireByDescribing.title")}
        description={companyName}
        footer={
          <>
            {onPickReady && (
              <span className="dialog-foot-spread">
                <Button variant="ghost" disabled={busy} onClick={onPickReady}>
                  {t("hireByDescribing.pickReady")}
                </Button>
              </span>
            )}
            <Button variant="ghost" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" form="describe-job" icon={ArrowRight} busy={busy} why={!canDraft(description) && t("whyOff.write")}>
              {t("hireByDescribing.draft")}
            </Button>
          </>
        }
      >
        <form id="describe-job" className="form" onSubmit={(e) => void draft(e)}>
          <Field label={t("hireByDescribing.what")} hint={t("hireByDescribing.whatHint")}>
            {(p) => (
              <textarea
                {...p}
                className="textarea"
                rows={4}
                maxLength={MAX_DESCRIPTION}
                placeholder={t("hireByDescribing.example")}
                value={description}
                data-autofocus
                onChange={(e) => setDescription(e.target.value)}
              />
            )}
          </Field>
          {able.length > 0 && (
            <details className="hbd-more">
              <summary>{t("hireByDescribing.useAi")}</summary>
              <Field label={t("hireByDescribing.whichAi")} hint={picked ? t(picked.connection === "local" ? "hireByDescribing.aiLocal" : "hireByDescribing.aiMayCost", { source: picked.account_name }) : t("hireByDescribing.noAiHint")}>
                {(p) => (
                  <select {...p} className="select" value={writer} onChange={(e) => setWriter(e.target.value)}>
                    <option value="">{t("hireByDescribing.noAi")}</option>
                    {able.map((i) => (
                      <option key={i.id} value={i.id}>
                        {i.display_name} ({i.account_name})
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            </details>
          )}
          {poolError != null && <ErrorState compact error={poolError} title={t("hireByDescribing.aiListFailed")} />}
          {error != null && <ErrorState compact error={error} title={t("hireByDescribing.draftFailed")} />}
        </form>
      </Dialog>
    );
  }

  const errors = checked && !checked.ok ? checked.errors : {};
  const set = <K extends keyof SpecDraft>(key: K, value: SpecDraft[K]) => setForm({ ...form, [key]: value });
  const toggle = (tool: string, on: boolean) => set("tools", on ? normalizeTools([...form.tools, tool]) : form.tools.filter((x) => x !== tool));
  const skipped = skipText(drafted.ai);
  const proposed = drafted.draft.spec.tools;
  const others = KNOWN_TOOLS.filter((tool) => !proposed.includes(tool));
  // Fields only the full editor shows; a problem there must not be a dead end.
  const hidden = errors.skills ?? errors.instructions ?? errors.deliverable ?? errors.keywords ?? errors.tools ?? null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("hireByDescribing.reviewTitle")}
      description={companyName}
      size="lg"
      footer={
        <>
          <span className="dialog-foot-spread hbd-faint">{t("hireByDescribing.nothingYet")}</span>
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => {
              setDrafted(null);
              setForm(null);
              setError(null);
            }}
          >
            {t("hireByDescribing.back")}
          </Button>
          <Button variant="primary" icon={ArrowRight} busy={busy} why={!checked?.ok && t("whyOff.missing")} onClick={() => void save()}>
            {t("hireByDescribing.save")}
          </Button>
        </>
      }
    >
      <div className="hbd-review">
        <div className="hbd-note">
          <p ref={headingRef} tabIndex={-1}>
            {basisText(drafted)}
          </p>
          {skipped && <p>{skipped}</p>}
          {drafted.ai.status === "not_used" && drafted.ai.detail && <p className="hbd-faint selectable">{drafted.ai.detail}</p>}
          {drafted.draft.unknown_tools.length > 0 && <p>{t("hireByDescribing.unknownTools", { tools: drafted.draft.unknown_tools.join(", ") })}</p>}
        </div>
        <Field label={t("hireByDescribing.jobTitle")} error={errors.title}>
          {(p) => <input {...p} className="input" maxLength={LIMITS.title} value={form.title} onChange={(e) => set("title", e.target.value)} />}
        </Field>
        <Field label={t("hireByDescribing.summary")} error={errors.summary}>
          {(p) => <textarea {...p} className="textarea" rows={2} maxLength={LIMITS.summary} value={form.summary} onChange={(e) => set("summary", e.target.value)} />}
        </Field>
        <Field label={t("hireByDescribing.duties")} hint={t("hireByDescribing.dutiesHint")} error={errors.duties}>
          {(p) => <textarea {...p} className="textarea" rows={5} value={form.duties} onChange={(e) => set("duties", e.target.value)} />}
        </Field>
        <fieldset className="hbd-tools">
          <legend className="field-label">{t("hireByDescribing.mayUse")}</legend>
          {proposed.length === 0 && <p className="hbd-faint">{t("hireByDescribing.noTools")}</p>}
          <ToolChecks tools={proposed} chosen={form.tools} onToggle={toggle} />
          <details className="hbd-more">
            <summary>{t("hireByDescribing.moreTools")}</summary>
            <ToolChecks tools={others} chosen={form.tools} onToggle={toggle} />
          </details>
          <p className="field-hint">{t("hireByDescribing.mayUseHint")}</p>
        </fieldset>
        <Field label={t("hireByDescribing.level")} hint={t("hireByDescribing.levelHint")}>
          {(p) => (
            <select {...p} className="select" value={form.min_tier} onChange={(e) => set("min_tier", e.target.value as MinTier)}>
              {LEVELS.map((level) => (
                <option key={level} value={level}>
                  {t(`hireByDescribing.level.${level}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        {form.requires_authorisation && <p className="hbd-faint">{t("hireByDescribing.needsPurpose")}</p>}
        {hidden && <p className="field-error">{hidden}</p>}
        <div>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => setEverything(true)}>
            {t("hireByDescribing.everything")}
          </Button>
        </div>
        {error != null && <ErrorState compact error={error} title={t("hireByDescribing.saveFailed")} />}
      </div>
    </Dialog>
  );
}

function ToolChecks({ tools, chosen, onToggle }: { tools: readonly string[]; chosen: readonly string[]; onToggle: (tool: string, on: boolean) => void }) {
  return (
    <div className="hbd-tool-grid">
      {tools.map((tool) => (
        <label key={tool} className="hbd-check">
          <input type="checkbox" checked={chosen.includes(tool)} onChange={(e) => onToggle(tool, e.target.checked)} />
          <span>{toolLabel(tool)}</span>
        </label>
      ))}
    </div>
  );
}
