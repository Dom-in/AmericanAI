/**
 * Hire from a job profile: pick a profile, preview it, choose name,
 * department, manager and model, confirm. Nothing is hired until the owner
 * confirms, and then only through the adapter.
 *
 * All data comes through the `api` prop (see types.ts and README.md).
 */
import { ArrowRight, Search, UserPlus } from "lucide-react";
import { Fragment, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useAnnounce } from "@/components/Announcer";
import { Dialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Field, Skeleton, Status, cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { focusProgrammatically } from "@/lib/focusReturn";
import { useRoving } from "@/lib/roving";
import {
  APPROVAL_LABEL,
  EMPTY_PURPOSE,
  HIRE_STEPS,
  TIER_LABEL,
  buildHireRequest,
  hireProblems,
  initialModel,
  isReverseEngineer,
  managersFor,
  modelChoices,
  modelKey,
  nameProblem,
  orderProfiles,
  outcomeText,
  problemsAnnouncement,
  purposeProblems,
  searchProfiles,
  stepAnnouncement,
  stepNumber,
  type HireDraft,
  type HireStep,
  type ModelChoice,
} from "./logic";
import { ProfileCard, ProfilePreview, PurposeForm, ReverseEngineerRules, TierBadge } from "./ProfileViews";
import type { EligibleModel, HireApi, HireOrg, HireOutcome, JobProfile, ModelRef } from "./types";
import "./hire-from-profile.css";

export type { HireStep };

/** Pre-filled values, e.g. from a suggested hire. */
export interface HireInitial {
  profileId?: string;
  departmentId?: string | null;
  managerId?: string | null;
  name?: string | null;
  /** Model ids or `provider/model` keys; the first selectable one is pre-chosen. */
  preferredModels?: string[];
  step?: HireStep;
  /** When set, confirming accepts this suggested hire instead of starting a new one. */
  suggestionId?: string;
}

export interface HireDialogProps {
  api: HireApi;
  org: HireOrg;
  open: boolean;
  onClose: () => void;
  initial?: HireInitial;
  /** Called after the backend answers a confirmed hire. */
  onHired?: (outcome: HireOutcome) => void;
}

type Load = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; profiles: JobProfile[] };

export function HireDialog({ api, org, open, onClose, initial, onHired }: HireDialogProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!open) return;
    let live = true;
    setLoad({ status: "loading" });
    api.listProfiles().then(
      (profiles) => live && setLoad({ status: "ready", profiles: orderProfiles(profiles) }),
      (error: unknown) => live && setLoad({ status: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [api, open, attempt]);

  if (!open) return null;
  if (load.status !== "ready") {
    return (
      <Dialog open onClose={onClose} title={t("hireFromProfile.hireTitle")} size="lg">
        {load.status === "loading" ? <Skeleton lines={5} /> : <ErrorState error={load.error} title={t("hireFromProfile.loadProfilesError")} onRetry={() => setAttempt((n) => n + 1)} />}
      </Dialog>
    );
  }
  return <HireFlow api={api} org={org} profiles={load.profiles} initial={initial} onClose={onClose} onHired={onHired} />;
}

type Models = { status: "idle" } | { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; key: string; models: EligibleModel[] };

export interface HireFlowProps {
  api: HireApi;
  org: HireOrg;
  /** Already ordered. */
  profiles: JobProfile[];
  initial?: HireInitial | undefined;
  /** Models already known for the initial profile and department (tests); otherwise requested. */
  initialModels?: EligibleModel[];
  onClose: () => void;
  onHired?: ((outcome: HireOutcome) => void) | undefined;
}

/** The dialog once profiles have arrived. Exported for tests. */
export function HireFlow({ api, org, profiles, initial, initialModels, onClose, onHired }: HireFlowProps) {
  const t = useT();
  const startProfile = profiles.find((p) => p.id === initial?.profileId) ?? null;
  const [step, setStep] = useState<HireStep>(startProfile ? (initial?.step ?? "details") : "profile");
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(startProfile?.id ?? profiles[0]?.id ?? null);
  const [draft, setDraft] = useState<HireDraft>({
    name: initial?.name ?? "",
    department_id: initial?.departmentId ?? null,
    manager_id: initial?.managerId ?? null,
    model: null,
    purpose: EMPTY_PURPOSE,
  });
  const modelsKeyFor = (profileId: string | null, dept: string | null) => `${profileId ?? ""}|${dept ?? ""}`;
  const [models, setModels] = useState<Models>(() =>
    initialModels && startProfile ? { status: "ready", key: modelsKeyFor(startProfile.id, initial?.departmentId ?? null), models: initialModels } : { status: "idle" },
  );
  const [modelsAttempt, setModelsAttempt] = useState(0);
  const [triedConfirm, setTriedConfirm] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<unknown>(null);
  const [outcome, setOutcome] = useState<HireOutcome | null>(null);

  const announce = useAnnounce();
  const headingRef = useRef<HTMLHeadingElement>(null);
  const problemsId = useId();

  // On a step change, move focus to the new step's heading (the button that was pressed may be gone) and say where we are.
  const shownStep = useRef(step);
  useEffect(() => {
    if (shownStep.current === step) return;
    shownStep.current = step;
    if (headingRef.current) focusProgrammatically(headingRef.current);
    announce(stepAnnouncement(step));
  }, [step, announce]);

  useEffect(() => {
    if (!outcome) return;
    const res = outcomeText(outcome);
    announce(res.detail ? t("hireFromProfile.titleDetail", { title: res.title, detail: res.detail }) : res.title);
  }, [outcome, announce]);

  const profile = profiles.find((p) => p.id === selectedId) ?? null;
  const visible = useMemo(() => searchProfiles(profiles, query), [profiles, query]);
  const cardItem = useRoving({
    count: visible.length,
    selectedIndex: visible.findIndex((p) => p.id === selectedId),
    onMove: (i) => setSelectedId(visible[i]?.id ?? null),
  });
  const wantKey = modelsKeyFor(profile?.id ?? null, draft.department_id);

  // Eligible models depend on the profile and the department; ask whenever either changes, once past the gallery.
  useEffect(() => {
    if (step === "profile" || !profile) return;
    if (models.status === "ready" && models.key === wantKey) return;
    let live = true;
    setModels({ status: "loading" });
    api.listEligibleModels(profile.id, org.company_id, draft.department_id).then(
      (list) => live && setModels({ status: "ready", key: wantKey, models: list }),
      (error: unknown) => live && setModels({ status: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [api, org.company_id, step, wantKey, modelsAttempt]);

  const choices: ModelChoice[] = useMemo(() => (profile && models.status === "ready" && models.key === wantKey ? modelChoices(models.models, profile.spec) : []), [profile, models, wantKey]);

  // Pre-choose a preferred model once (suggested hires carry one); never pick one otherwise.
  const [preferApplied, setPreferApplied] = useState(false);
  useEffect(() => {
    if (preferApplied || choices.length === 0) return;
    setPreferApplied(true);
    const m = initialModel(choices, initial?.preferredModels ?? []);
    if (m) setDraft((d) => (d.model ? d : { ...d, model: m }));
  }, [choices, preferApplied, initial?.preferredModels]);

  // A model that is no longer selectable is dropped (e.g. after changing department).
  const chosenKey = draft.model ? modelKey(draft.model) : null;
  const chosen = choices.find((c) => modelKey(c.model) === chosenKey) ?? null;

  const problems = profile ? hireProblems(draft, profile, choices, org) : [t("hireFromProfile.chooseProfile")];
  // Purpose problems are shown inside the purpose form, after the first attempt to confirm.
  const purposeSet = new Set(purposeProblems(draft.purpose));
  const otherProblems = profile?.spec.requires_authorisation ? problems.filter((p) => !purposeSet.has(p)) : problems;
  const title = initial?.suggestionId ? t("hireFromProfile.reviewSuggested") : t("hireFromProfile.hireTitle");

  async function confirm() {
    if (!profile) return;
    setTriedConfirm(true);
    if (problems.length > 0) {
      // Said once per attempt; the lists on screen are not live regions.
      announce(problemsAnnouncement(problems, "hire"));
      return;
    }
    const request = buildHireRequest(draft, profile, org);
    if (!request) return;
    setSubmitting(true);
    setSubmitError(null);
    try {
      const result = initial?.suggestionId ? await api.decideHireProposal(initial.suggestionId, { decision: "accept", hire: request }) : await api.hire(request);
      if (result) {
        setOutcome(result);
        onHired?.(result);
      } else onClose();
    } catch (error) {
      setSubmitError(error);
    } finally {
      setSubmitting(false);
    }
  }

  if (outcome) {
    const res = outcomeText(outcome);
    return (
      <Dialog
        open
        onClose={onClose}
        title={title}
        size="sm"
        footer={
          <Button variant="primary" onClick={onClose} data-autofocus>
            {t("common.close")}
          </Button>
        }
      >
        <div className="hfp-outcome">
          <Status tone={res.tone}>{res.title}</Status>
          {res.detail && <p className="hfp-faint">{res.detail}</p>}
        </div>
      </Dialog>
    );
  }

  const stepIndex = stepNumber(step);
  const stepInfo = HIRE_STEPS[stepIndex - 1] ?? HIRE_STEPS[0]!;
  const showProblems = step === "confirm" && otherProblems.length > 0;
  // One primary button for every step: its label and action change, but it stays the same element.
  const primary =
    step === "profile"
      ? { label: stepInfo.action, disabled: !profile, onClick: () => setStep("details") }
      : step === "details"
        ? { label: stepInfo.action, disabled: !profile || !!nameProblem(draft.name), onClick: () => setStep("confirm") }
        : { label: initial?.suggestionId ? t("hireFromProfile.acceptAndHire") : stepInfo.action, disabled: otherProblems.length > 0 || (triedConfirm && problems.length > 0), onClick: () => void confirm() };
  const footer = (
    <>
      <span className="dialog-foot-spread hfp-faint">
        {t("hireFromProfile.stepFooter", { n: stepIndex, total: HIRE_STEPS.length })}
      </span>
      {step !== "profile" && (
        <Button variant="ghost" onClick={() => setStep(step === "confirm" ? "details" : "profile")} disabled={submitting}>
          {t("hireFromProfile.back")}
        </Button>
      )}
      <Button
        variant="primary"
        icon={step === "confirm" ? UserPlus : ArrowRight}
        busy={step === "confirm" && submitting}
        disabled={primary.disabled}
        aria-describedby={showProblems ? problemsId : undefined}
        onClick={primary.onClick}
      >
        {primary.label}
      </Button>
    </>
  );

  return (
    <Dialog open onClose={onClose} title={title} description={org.company_name} size="lg" footer={footer}>
      <h3 ref={headingRef} className="hfp-step-title">
        {stepInfo.title}
      </h3>
      {step === "profile" && (
        <div className="hfp-gallery">
          <div className="hfp-gallery-list">
            <div className="hfp-search">
              <Search size={14} aria-hidden />
              <input className="input" type="search" placeholder={t("hireFromProfile.searchPlaceholder")} aria-label={t("hireFromProfile.searchLabel")} value={query} onChange={(e) => setQuery(e.target.value)} autoFocus />
            </div>
            {visible.length === 0 ? (
              <EmptyState compact title={t("hireFromProfile.noMatch")}>
                {t("hireFromProfile.noMatchBody")}
              </EmptyState>
            ) : (
              <div role="radiogroup" aria-label={t("hireFromProfile.jobProfiles")} className="hfp-cards">
                {visible.map((p, i) => (
                  <ProfileCard key={p.id} profile={p} selected={p.id === selectedId} onSelect={() => setSelectedId(p.id)} roving={cardItem(i)} />
                ))}
              </div>
            )}
          </div>
          <div className="hfp-gallery-preview">{profile ? <ProfilePreview profile={profile} /> : <p className="hfp-faint">{t("hireFromProfile.chooseToSee")}</p>}</div>
        </div>
      )}

      {step === "details" && profile && (
        <div className="hfp-form">
          <p className="hfp-lead">
            {richText(t(profile.spec.needs_vision ? "hireFromProfile.hiringLeadVision" : "hireFromProfile.hiringLead"), leadParts(profile))}
          </p>
          {isReverseEngineer(profile) && <ReverseEngineerRules />}
          <DetailsFields org={org} draft={draft} setDraft={setDraft} />
          <ModelPicker models={models} wantKey={wantKey} choices={choices} chosen={chosenKey} onChoose={(m) => setDraft({ ...draft, model: m })} onRetry={() => setModelsAttempt((n) => n + 1)} />
        </div>
      )}

      {step === "confirm" && profile && (
        <div className="hfp-form">
          {isReverseEngineer(profile) && <ReverseEngineerRules />}
          <dl className="hfp-facts">
            <dt>{t("hireFromProfile.job")}</dt>
            <dd>{profile.spec.title}</dd>
            <dt>{t("hireFromProfile.name")}</dt>
            <dd>{draft.name.trim() || t("hireFromProfile.generatedName")}</dd>
            <dt>{t("hireFromProfile.department")}</dt>
            <dd>{org.departments.find((d) => d.id === draft.department_id)?.name ?? t("hireFromProfile.companyLevel")}</dd>
            <dt>{t("hireFromProfile.manager")}</dt>
            <dd>{org.managers.find((m) => m.id === draft.manager_id)?.name ?? t("hireFromProfile.departmentHead")}</dd>
            <dt>{t("hireFromProfile.model")}</dt>
            <dd>{chosen ? t("hireFromProfile.modelSummary", { name: chosen.model.display_name, source: chosen.model.source_label, tier: TIER_LABEL[chosen.model.tier] }) : t("hireFromProfile.notChosen")}</dd>
            <dt>{t("hireFromProfile.approvalTitle")}</dt>
            <dd>{APPROVAL_LABEL[profile.spec.approval_policy]}</dd>
            <dt>{t("hireFromProfile.tools")}</dt>
            <dd className="mono">{profile.spec.tools.join(", ")}</dd>
          </dl>
          <p className="hfp-faint">{t("hireFromProfile.toolsWithheldNote")}</p>
          {profile.spec.requires_authorisation && <PurposeForm value={draft.purpose} onChange={(purpose) => setDraft({ ...draft, purpose })} showProblems={triedConfirm} />}
          {otherProblems.length > 0 && (
            <ul className="hfp-problems" id={problemsId} aria-label={t("hireFromProfile.beforeHire")}>
              {otherProblems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
          {!chosen?.selectable && (
            <Button size="sm" variant="ghost" onClick={() => setStep("details")}>
              {t("hireFromProfile.changeDetails")}
            </Button>
          )}
          {submitError != null && <ErrorState compact error={submitError} title={t("hireFromProfile.hireFailed")} />}
        </div>
      )}
    </Dialog>
  );
}

function DetailsFields({ org, draft, setDraft }: { org: HireOrg; draft: HireDraft; setDraft: (d: HireDraft) => void }) {
  const t = useT();
  const managers = managersFor(org, draft.department_id);
  const nameErr = nameProblem(draft.name);
  return (
    <div className="hfp-grid">
      <Field label={t("hireFromProfile.name")} optional hint={t("hireFromProfile.nameHint")} error={nameErr}>
        {(p) => <input {...p} className="input" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />}
      </Field>
      <div className="field">
        <label className="field-label" htmlFor="hfp-dept">
          {t("hireFromProfile.department")}
        </label>
        <select
          id="hfp-dept"
          className="select"
          value={draft.department_id ?? ""}
          onChange={(e) => {
            const department_id = e.target.value || null;
            const keepManager = managersFor(org, department_id).some((m) => m.id === draft.manager_id);
            setDraft({ ...draft, department_id, manager_id: keepManager ? draft.manager_id : null });
          }}
        >
          <option value="">{t("hireFromProfile.companyLevel")}</option>
          {org.departments.map((d) => (
            <option key={d.id} value={d.id}>
              {d.name}
            </option>
          ))}
        </select>
      </div>
      <div className="field">
        <label className="field-label" htmlFor="hfp-manager">
          {t("hireFromProfile.manager")}
        </label>
        <select id="hfp-manager" className="select" value={draft.manager_id ?? ""} onChange={(e) => setDraft({ ...draft, manager_id: e.target.value || null })}>
          <option value="">{t("hireFromProfile.departmentHead")}</option>
          {managers.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}, {m.title}
            </option>
          ))}
        </select>
      </div>
    </div>
  );
}

interface ModelPickerProps {
  models: Models;
  wantKey: string;
  choices: ModelChoice[];
  chosen: string | null;
  onChoose: (m: ModelRef) => void;
  onRetry: () => void;
}

function ModelPicker({ models, wantKey, choices, chosen, onChoose, onRetry }: ModelPickerProps) {
  const t = useT();
  const id = useId();
  return (
    <fieldset className="hfp-models">
      <legend className="field-label">{t("hireFromProfile.model")}</legend>
      {models.status === "error" ? (
        <ErrorState compact error={models.error} title={t("hireFromProfile.loadModelsError")} onRetry={onRetry} />
      ) : models.status !== "ready" || models.key !== wantKey ? (
        <Skeleton lines={3} />
      ) : choices.length === 0 ? (
        <p className="hfp-faint">{t("hireFromProfile.noModels")}</p>
      ) : (
        <div role="radiogroup" aria-label={t("hireFromProfile.model")} className="hfp-model-list">
          {choices.map((c, i) => {
            const key = modelKey(c.model);
            // The reason is visible text under the option and part of its description (no tooltip).
            const reasonId = c.reason ? `${id}-reason-${i}` : undefined;
            return (
              <label key={key} className={cx("hfp-model", !c.selectable && "is-disabled", chosen === key && "is-selected")}>
                <input
                  type="radio"
                  name="hfp-model"
                  value={key}
                  checked={chosen === key}
                  disabled={!c.selectable}
                  aria-describedby={reasonId}
                  onChange={() => onChoose({ provider: c.model.provider, model_id: c.model.model_id, account_id: c.model.account_id })}
                />
                <span className="hfp-model-text">
                  <span className="hfp-model-name">
                    {c.model.display_name} <TierBadge tier={c.model.tier} />
                    {c.model.local && <span className="hfp-faint"> {t("hireFromProfile.onThisComputer")}</span>}
                  </span>
                  <span className="hfp-faint">{c.model.source_label}</span>
                  {c.reason && (
                    <span className="hfp-model-reason" id={reasonId}>
                      {!c.selectable && <span className="hfp-model-reason-label">{t("hireFromProfile.notAvailable")} </span>}
                      {c.reason}
                    </span>
                  )}
                </span>
              </label>
            );
          })}
        </div>
      )}
    </fieldset>
  );
}

/** A translated sentence with `{name}` slots filled by elements (e.g. a bold title or a badge). */
function richText(template: string, parts: Record<string, ReactNode>): ReactNode[] {
  return template.split(/(\{\w+\})/).map((seg, i) => {
    const name = /^\{(\w+)\}$/.exec(seg)?.[1];
    return name !== undefined && name in parts ? <Fragment key={i}>{parts[name]}</Fragment> : seg;
  });
}

function leadParts(profile: JobProfile): Record<string, ReactNode> {
  const title = <strong>{profile.spec.title}</strong>;
  const tier = <TierBadge tier={profile.spec.min_tier} />;
  return { title, tier };
}
