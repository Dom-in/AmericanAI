/**
 * Hire from a job profile: pick a profile, preview it, choose name,
 * department, manager and model, confirm. Nothing is hired until the owner
 * confirms, and then only through the adapter.
 *
 * All data comes through the `api` prop (see types.ts and README.md).
 */
import { ArrowRight, Search, Settings2, UserPlus } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { useAnnounce } from "@/components/Announcer";
import { Dialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Field, Skeleton, Status, cx } from "@/components/ui";
import { rich } from "@/components/RichText";
import { formatDate } from "@/lib/format";
import { t as tt, useT } from "@/lib/i18n";
import { offeredModel } from "@/lib/modelName";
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
  checkCostText,
  notCheckedText,
  refOf,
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
  toolLabel,
} from "./logic";
import { JobProfilesDialog } from "./JobProfilesManager";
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
  // A job added or changed in the manager shows at once, without starting the hire over. If the list
  // cannot be read again, the one on screen stays: the manager shows its own error.
  const refresh = () => void api.listProfiles().then((profiles) => setLoad({ status: "ready", profiles: orderProfiles(profiles) }), () => {});
  return <HireFlow api={api} org={org} profiles={load.profiles} initial={initial} onClose={onClose} onHired={onHired} onProfilesChanged={refresh} />;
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
  /** A job was added, changed or deleted in "Manage jobs": load the list again. */
  onProfilesChanged?: () => void;
}

/** The dialog once profiles have arrived. Exported for tests. */
export function HireFlow({ api, org, profiles, initial, initialModels, onClose, onHired, onProfilesChanged }: HireFlowProps) {
  const t = useT();
  const startProfile = profiles.find((p) => p.id === initial?.profileId) ?? null;
  const [step, setStep] = useState<HireStep>(startProfile ? (initial?.step ?? "details") : "profile");
  const [query, setQuery] = useState("");
  const [managing, setManaging] = useState(false);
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

  // "Check it now": one request per click, for one model at a time, never on its own.
  const [checking, setChecking] = useState<string | null>(null);
  const [checkNote, setCheckNote] = useState<CheckNote | null>(null);
  const latestKey = useRef(wantKey);
  latestKey.current = wantKey;
  async function checkTools(model: EligibleModel) {
    if (checking || !profile) return;
    const key = modelKey(model);
    const askedFor = wantKey;
    setChecking(key);
    setCheckNote(null);
    try {
      const run = await api.checkTools(org.company_id, refOf(model));
      if (run.status === "not_checked") {
        const text = notCheckedText(run);
        setCheckNote({ key, text, detail: run.detail });
        announce(text);
        return;
      }
      const list = await api.listEligibleModels(profile.id, org.company_id, draft.department_id);
      if (latestKey.current === askedFor) setModels({ status: "ready", key: askedFor, models: list });
      else {
        setModels({ status: "idle" });
        setModelsAttempt((n) => n + 1);
      }
      if (run.tested.passed) {
        setDraft((d) => ({ ...d, model: refOf(model) }));
        // The button that was pressed is gone.
        if (headingRef.current) focusProgrammatically(headingRef.current);
        announce(t("hireFromProfile.toolsPassed", { name: offeredModel(model).name }));
      } else announce(`${t("hireFromProfile.toolsFailed", { date: formatDate(run.tested.at) })} ${t("hireFromProfile.toolsConnectOther")}`);
    } catch (error) {
      setCheckNote({ key, error });
    } finally {
      setChecking(null);
    }
  }

  const choices: ModelChoice[] = useMemo(() => (profile && models.status === "ready" && models.key === wantKey ? modelChoices(models.models, profile.spec) : []), [profile, models, wantKey]);

  // Pre-choose once: a preferred model (suggested hires carry one), or the only one there is.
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
    const request = buildHireRequest(draft, profile, org, chosen);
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
      <div className="hfp-step-head">
        <h3 ref={headingRef} className="hfp-step-title">
          {stepInfo.title}
        </h3>
        {step === "profile" && (
          <Button size="sm" variant="ghost" icon={Settings2} onClick={() => setManaging(true)}>
            {t("hireFromProfile.manageJobs")}
          </Button>
        )}
      </div>
      {managing && <JobProfilesDialog api={api} onChanged={onProfilesChanged} onClose={() => setManaging(false)} />}
      {step === "profile" && (
        <div className="hfp-gallery">
          <div className="hfp-gallery-list">
            <div className="hfp-search">
              <Search size={14} aria-hidden />
              <input className="input" type="search" placeholder={t("hireFromProfile.searchPlaceholder")} aria-label={t("hireFromProfile.searchLabel")} value={query} onChange={(e) => setQuery(e.target.value)} autoFocus />
            </div>
            {visible.length === 0 ? (
              <EmptyState
                compact
                title={t("hireFromProfile.noMatch")}
                actions={
                  <Button size="sm" onClick={() => setManaging(true)}>
                    {t("hireFromProfile.manageJobs")}
                  </Button>
                }
              >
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
            {rich(t(profile.spec.needs_vision ? "hireFromProfile.hiringLeadVision" : "hireFromProfile.hiringLead"), leadParts(profile))}
          </p>
          {isReverseEngineer(profile) && <ReverseEngineerRules />}
          <DetailsFields org={org} draft={draft} setDraft={setDraft} />
          <ModelPicker models={models} wantKey={wantKey} choices={choices} chosen={chosenKey} checking={checking} checkNote={checkNote} onCheck={(m) => void checkTools(m)} onChoose={(m) => setDraft({ ...draft, model: m })} onRetry={() => setModelsAttempt((n) => n + 1)} />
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
            <dd>{chosen ? modelSummary(chosen.model) : t("hireFromProfile.notChosen")}</dd>
            <dt>{t("hireFromProfile.approvalTitle")}</dt>
            <dd>{APPROVAL_LABEL[profile.spec.approval_policy]}</dd>
            <dt>{t("hireFromProfile.tools")}</dt>
            <dd>{profile.spec.tools.map(toolLabel).join(", ")}</dd>
          </dl>
          {(chosen?.unrated || chosen?.warned) && (
            <p className="hfp-model-reason">
              <strong>{offeredModel(chosen.model).name}</strong>: {chosen.reason} {t("hireFromProfile.changeAiLater")}
            </p>
          )}
          <p className="hfp-faint">{t("hireFromProfile.toolsWithheldNote")}</p>
          {profile.spec.requires_authorisation && <PurposeForm value={draft.purpose} onChange={(purpose) => setDraft({ ...draft, purpose })} showProblems={triedConfirm} />}
          {otherProblems.length > 0 && (
            <ul className="hfp-problems" id={problemsId} aria-label={t("hireFromProfile.beforeHire")}>
              {otherProblems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
          {!chosen?.selectable && models.status === "ready" && !canPick(choices) ? (
            <NoModels connected={models.models.length > 0} />
          ) : !chosen?.selectable && (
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

/** What came of a check that told us nothing. */
type CheckNote = { key: string } & ({ text: string; detail: string | null } | { error: unknown });

interface ModelPickerProps {
  models: Models;
  wantKey: string;
  choices: ModelChoice[];
  chosen: string | null;
  /** The model being checked now. */
  checking: string | null;
  checkNote: CheckNote | null;
  onCheck: (m: EligibleModel) => void;
  onChoose: (m: ModelRef) => void;
  onRetry: () => void;
}

/** Something the person can choose here, or have checked here and then choose. */
const canPick = (choices: readonly ModelChoice[]) => choices.some((c) => c.selectable || c.check !== null);

/** Without an AI that can take the job nobody can be hired here: the ways to one, and that this dialog does not wait. */
export function NoModels({ connected = false }: { connected?: boolean }) {
  const t = useT();
  return (
    <div className="stack">
      <p>{t(connected ? "hireFromProfile.noModelFits" : "hireFromProfile.noModels")}</p>
      <div className="row-actions">
        {connected && (
          <Link to="/models" className="btn btn-secondary btn-sm">
            <span>{t("nav.area.models.label")}</span>
          </Link>
        )}
        <Link to="/accounts?add=1" className="btn btn-secondary btn-sm">
          <span>{t("aiResources.connect")}</span>
        </Link>
      </div>
    </div>
  );
}

function ModelPicker({ models, wantKey, choices, chosen, checking, checkNote, onCheck, onChoose, onRetry }: ModelPickerProps) {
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
        <NoModels />
      ) : (
        <div role="radiogroup" aria-label={t("hireFromProfile.model")} className="hfp-model-list">
          {choices.map((c, i) => {
            const key = modelKey(c.model);
            // Practice mode has no "where"; its model's own name tells the practice models apart.
            const shown = offeredModel(c.model);
            const source = shown.source ?? (c.model.display_name.trim() || null);
            // The reason is visible text under the option and part of its description (no tooltip).
            const reasonId = c.reason ? `${id}-reason-${i}` : undefined;
            return (
              <div key={key} className="hfp-model-item">
                <label className={cx("hfp-model", !c.selectable && "is-disabled", chosen === key && "is-selected")}>
                  <input
                    type="radio"
                    name="hfp-model"
                    value={key}
                    checked={chosen === key}
                    disabled={!c.selectable}
                    aria-describedby={reasonId}
                    onChange={() => onChoose(refOf(c.model))}
                  />
                  <span className="hfp-model-text">
                    <span className="hfp-model-name">
                      {shown.name} <TierBadge tier={c.model.tier} />
                      {c.model.local && <span className="hfp-faint"> {t("hireFromProfile.onThisComputer")}</span>}
                    </span>
                    {source && <span className="hfp-faint">{source}</span>}
                    {c.model.tools_tested?.passed && <span className="hfp-faint">{t("hireFromProfile.toolsTested", { date: formatDate(c.model.tools_tested.at) })}</span>}
                    {c.reason && (
                      <span className="hfp-model-reason" id={reasonId}>
                        {!c.selectable && !c.check && <span className="hfp-model-reason-label">{t("hireFromProfile.notAvailable")} </span>}
                        {c.warned && <span className="hfp-model-reason-label">{t("ownerChoice.warnLabel")} </span>}
                        {c.reason}
                      </span>
                    )}
                  </span>
                </label>
                {c.check && <ToolCheck choice={c} busy={checking === key} disabled={checking !== null} note={checkNote?.key === key ? checkNote : null} onCheck={() => onCheck(c.model)} />}
              </div>
            );
          })}
        </div>
      )}
      {models.status === "ready" && models.key === wantKey && choices.length > 0 && !canPick(choices) && <NoModels connected />}
    </fieldset>
  );
}

/** Says what a check does and costs before the click, and what to do when it failed. */
function ToolCheck({ choice, busy, disabled, note, onCheck }: { choice: ModelChoice; busy: boolean; disabled: boolean; note: CheckNote | null; onCheck: () => void }) {
  const t = useT();
  const id = useId();
  const failed = choice.check === "failed";
  return (
    <div className="hfp-tool-check">
      {failed && <p>{t("hireFromProfile.toolsConnectOther")}</p>}
      <div className="hfp-tool-check-row">
        <Button size="sm" variant={failed ? "ghost" : "secondary"} busy={busy} disabled={disabled} aria-describedby={id} onClick={onCheck}>
          {t(failed ? "hireFromProfile.toolsCheckAgain" : "hireFromProfile.toolsCheckNow")}
        </Button>
        <span className="hfp-faint" id={id}>
          {checkCostText(choice.model.check_cost)}
        </span>
      </div>
      {note && "text" in note && <p>{note.text}</p>}
      {note && "text" in note && note.detail && <p className="hfp-faint selectable">{note.detail}</p>}
      {note && "error" in note && <ErrorState compact error={note.error} title={t("hireFromProfile.toolsCheckError")} />}
    </div>
  );
}

function leadParts(profile: JobProfile): Record<string, ReactNode> {
  const title = <strong>{profile.spec.title}</strong>;
  const tier = <TierBadge tier={profile.spec.min_tier} />;
  return { title, tier };
}

/** The chosen model in the review: name, where it is offered, and its rating. Practice mode has no "where". */
function modelSummary(model: EligibleModel): string {
  const { name, source } = offeredModel(model);
  const tier = TIER_LABEL[model.tier];
  return source ? tt("hireFromProfile.modelSummary", { name, source, tier }) : tt("hireFromProfile.modelSummaryPractice", { name, tier });
}
