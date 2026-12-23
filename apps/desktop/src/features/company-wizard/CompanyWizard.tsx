/**
 * "New company" wizard: basics, the boss, the boss's fallback agents, how the
 * boss staffs the team, then review and create.
 *
 * All data comes through the `api` prop (see types.ts and README.md). Nothing
 * but loading and error states is shown until it has arrived; there is no
 * sample data. The boss's chain is edited with the shared FallbackChainEditor.
 */
import { ArrowLeft, ArrowRight, Building2, HardDrive, KeyRound, LogIn, Plug, RefreshCw, Terminal, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useAnnounce } from "@/components/Announcer";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Field, Skeleton, Status, cx } from "@/components/ui";
import { TemplateIcon } from "@/features/companies/TemplateIcon";
import { FallbackChainEditor } from "@/features/fallback-blocks/FallbackChainEditor";
import { TIER_LABEL } from "@/features/fallback-blocks/logic";
import { plural, t as translate, useT } from "@/lib/i18n";
import { useLocale } from "@/lib/i18n";
import { localTemplate } from "@/lib/templateText";
import { createBossChainApi } from "./bossChainApi";
import { bossAppOptions, type BossAppOption } from "./bossApps";
import {
  CONNECTION_HINT,
  CONNECTION_LABEL,
  DRAFT_BOSS_ID,
  MISSION_MAX,
  MODE_OPTIONS,
  NAME_MAX,
  STAFFING_RULES,
  STATUS_INFO,
  STEPS,
  applyTemplate,
  bossChoice,
  connectionKindsIn,
  bossMinimumText,
  bossPlaceInChain,
  bossPlaceNote,
  bossCandidates,
  buildCreateRequest,
  chainWarnings,
  chooseBoss,
  chooseBossApp,
  emptyDraft,
  furthestReachable,
  poolProbeChain,
  selectedApp,
  selectedCandidate,
  stepAnnouncement,
  stepProblem,
  summarise,
  validateBasics,
  type BossCandidate,
  type WizardContext,
  type WizardDraft,
} from "./logic";
import type { BossAppChoice, CompanyWizardApi, ConnectedPool, ConnectedPoolItem, ConnectionKind, CreatedCompany, EligibilityReport, Tier, WizardTemplate } from "./types";
import "./company-wizard.css";

export type Load<T> = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; data: T };

export interface PoolData {
  pool: ConnectedPool;
  report: EligibilityReport;
}

export interface CompanyWizardProps {
  api: CompanyWizardApi;
  /** Opens the Agents tab, where the owner connects keys, sign-ins and local models. */
  onOpenAgents: () => void;
  /** Called once the company exists. */
  onCreated?: (company: CreatedCompany) => void;
  /** Shows a Cancel button when given. */
  onCancel?: () => void;
}

/** Rate the whole pool for the CEO seat in one eligibility call. */
export async function loadPool(api: CompanyWizardApi): Promise<PoolData> {
  const pool = await api.listConnectedPool();
  const report: EligibilityReport = pool.items.length > 0 ? await api.checkEligibility("ceo", poolProbeChain(pool.items)) : { minimum_tier: null, steps: {} };
  return { pool, report };
}

function useLoad<T>(load: () => Promise<T>): [Load<T>, () => void] {
  const [state, setState] = useState<Load<T>>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let live = true;
    setState({ status: "loading" });
    load().then(
      (data) => live && setState({ status: "ready", data }),
      (error: unknown) => live && setState({ status: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [load, attempt]);
  return [state, useCallback(() => setAttempt((n) => n + 1), [])];
}

export function CompanyWizard({ api, onOpenAgents, onCreated, onCancel }: CompanyWizardProps) {
  const locale = useLocale();
  const [loaded, retryTemplates] = useLoad(useCallback(() => api.listTemplates(), [api]));
  // In the owner's language, so the name a template fills in is too.
  const templates = useMemo(() => (loaded.status === "ready" ? { ...loaded, data: loaded.data.map(localTemplate) } : loaded), [loaded, locale]);
  const [pool, retryPool] = useLoad(useCallback(() => loadPool(api), [api]));
  const [apps, retryApps] = useLoad(useCallback(() => api.listBossApps(), [api]));
  const retryBoth = useCallback(() => {
    retryPool();
    retryApps();
  }, [retryPool, retryApps]);
  return <WizardBody api={api} templates={templates} pool={pool} apps={apps} onRetryTemplates={retryTemplates} onRetryPool={retryBoth} onOpenAgents={onOpenAgents} onCreated={onCreated} onCancel={onCancel} />;
}

export interface WizardBodyProps {
  api: CompanyWizardApi;
  templates: Load<WizardTemplate[]>;
  pool: Load<PoolData>;
  /** Coding apps with the owner's own sign-in; none when absent. */
  apps?: Load<BossAppChoice[]>;
  onRetryTemplates: () => void;
  onRetryPool: () => void;
  onOpenAgents: () => void;
  onCreated?: ((company: CreatedCompany) => void) | undefined;
  onCancel?: (() => void) | undefined;
  /** Tests start on a later step with a prepared draft. */
  initialDraft?: WizardDraft;
  initialStep?: number;
}

type Creating = { status: "idle" } | { status: "busy" } | { status: "error"; error: unknown } | { status: "done"; company: CreatedCompany };

/** The wizard once its loads are under way. Exported for tests. */
export function WizardBody({ api, templates, pool, apps, onRetryTemplates, onRetryPool, onOpenAgents, onCreated, onCancel, initialDraft, initialStep = 0 }: WizardBodyProps) {
  const t = useT();
  const [draft, setDraft] = useState<WizardDraft>(() => initialDraft ?? emptyDraft());
  const [step, setStep] = useState(initialStep);
  const [creating, setCreating] = useState<Creating>({ status: "idle" });
  const [nameTouched, setNameTouched] = useState(false);
  const [confirmWarned, setConfirmWarned] = useState(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const announce = useAnnounce();

  const candidates = useMemo(() => (pool.status === "ready" ? bossCandidates(pool.data.pool.items, pool.data.report) : null), [pool]);
  const appOptions = useMemo(() => (apps?.status === "ready" ? bossAppOptions(apps.data) : null), [apps]);
  const ctx: WizardContext = { templates: templates.status === "ready" ? templates.data : [], candidates, apps: appOptions };
  const chosenApp = selectedApp(draft, ctx);
  const chosen = selectedCandidate(draft, ctx);
  const current = STEPS[step] ?? STEPS[0]!;
  const problem = stepProblem(current.id, draft, ctx);
  const reachable = furthestReachable(draft, ctx);

  const done = creating.status === "done";
  // Focus the step's heading whenever the step changes (not on first render, so opening the wizard does not jump),
  // and say which step this is: the Next/Back button that was pressed may be gone.
  const view = done ? "done" : String(step);
  const shownView = useRef(view);
  useEffect(() => {
    if (shownView.current === view) return;
    shownView.current = view;
    headingRef.current?.focus();
    if (!done) announce(stepAnnouncement(step));
  }, [view, done, step, announce]);

  // The chain editor reads the draft through this ref, so its adapter keeps one identity.
  const live = useRef({ draft, chosen, items: candidates?.map((c) => c.item) ?? [] });
  live.current = { draft, chosen, items: candidates?.map((c) => c.item) ?? [] };
  const chainApi = useMemo(
    () =>
      createBossChainApi(api, {
        current: () => {
          const { draft: d, chosen: c, items } = live.current;
          return { boss: c ? bossChoice(c.item) : null, bossName: c?.item.display_name ?? translate("companyWizard.theBoss"), chain: d.boss_chain, pool: items };
        },
        save: (steps) => setDraft((d) => ({ ...d, boss_chain: steps })),
      }),
    [api],
  );

  const go = (to: number) => {
    if (to < 0 || to >= STEPS.length || to > reachable) return;
    setStep(to);
  };
  const next = () => {
    if (current.id === "basics") setNameTouched(true);
    if (problem) return;
    go(step + 1);
  };

  // The boss's models only advice is against need the owner's answer, as on the employee page; it goes with the request.
  const warnings = chosenApp ? [] : chainWarnings(draft, ctx);
  const create = async (acceptWarnings = false) => {
    if (warnings.length > 0 && !acceptWarnings) {
      setConfirmWarned(true);
      return;
    }
    setConfirmWarned(false);
    const request = buildCreateRequest(draft, ctx, acceptWarnings);
    if (!request) return;
    setCreating({ status: "busy" });
    try {
      const company = await api.createCompany(request);
      setCreating({ status: "done", company });
      onCreated?.(company);
    } catch (error) {
      setCreating({ status: "error", error });
    }
  };

  if (creating.status === "done") {
    return (
      <div className="cw-wizard">
        <h2 ref={headingRef} tabIndex={-1} className="cw-title">
          {t("companyWizard.readyTitle", { name: creating.company.name })}
        </h2>
        <p className="cw-intro">
          {creating.company.hired > 1 ? plural("companyWizard.readyBodyTeam", creating.company.hired - 1) : t("companyWizard.readyBody")}
        </p>
      </div>
    );
  }

  const problemId = "cw-step-problem";
  const isLast = current.id === "review";

  return (
    <div className="cw-wizard">
      <nav aria-label={t("companyWizard.stepsLabel")}>
        <ol className="cw-steps">
          {STEPS.map((s, i) => (
            <li key={s.id}>
              <button type="button" className={cx("cw-step-btn", i === step && "is-current", i < step && "is-done")} aria-current={i === step ? "step" : undefined} disabled={i > reachable} onClick={() => go(i)}>
                <span className="cw-step-num" aria-hidden>
                  {i + 1}
                </span>
                <span>{s.title}</span>
                <span className="sr-only">{i < step ? t("companyWizard.stepDone") : i > reachable ? t("companyWizard.stepUnavailable") : ""}</span>
              </button>
            </li>
          ))}
        </ol>
      </nav>

      <section className="cw-stage" aria-labelledby="cw-step-title">
        <header className="cw-head">
          <p className="cw-count">
            {t("companyWizard.stepOf", { n: step + 1, total: STEPS.length })}
          </p>
          <h2 id="cw-step-title" ref={headingRef} tabIndex={-1} className="cw-title">
            {current.title}
          </h2>
          <p className="cw-intro">{current.intro}</p>
        </header>

        {current.id === "basics" && <BasicsStep templates={templates} onRetry={onRetryTemplates} draft={draft} setDraft={setDraft} showNameError={nameTouched} onSubmit={next} />}
        {current.id === "boss" && <BossStep pool={pool} candidates={candidates} apps={apps} appOptions={appOptions} draft={draft} onChoose={(c) => setDraft((d) => chooseBoss(d, c.item))} onChooseApp={(a) => setDraft((d) => chooseBossApp(d, a.choice.agent_id))} onRetry={onRetryPool} onRate={(item, tier) => api.rateModel(item.provider, item.model_id, tier)} onOpenAgents={onOpenAgents} />}
        {current.id === "chain" && (
          <div className="cw-chain">
            {chosenApp ? (
              <p className="cw-note">{t("bossApp.noChain", { app: chosenApp.choice.app })}</p>
            ) : chosen && draft.boss_chain ? (
              <>
                <p className="cw-note">{t("companyWizard.chainNote")}</p>
                {(() => {
                  const note = bossPlaceNote(bossPlaceInChain(draft.boss_chain, chosen.item), chosen.item);
                  return note ? <p className="cw-warn">{note}</p> : null;
                })()}
                <FallbackChainEditor key={draft.boss_item_id ?? "none"} api={chainApi} employeeId={DRAFT_BOSS_ID} onChange={(chain) => setDraft((d) => ({ ...d, boss_chain: chain.steps }))} hideApplyToCompany />
              </>
            ) : (
              <p className="cw-note">{t("companyWizard.chooseBossFirst")}</p>
            )}
          </div>
        )}
        {current.id === "team" && <TeamStep draft={draft} setDraft={setDraft} inApp={chosenApp !== null} />}
        {current.id === "review" && <ReviewStep draft={draft} ctx={ctx} onEdit={go} />}

        {creating.status === "error" && <ErrorState compact error={creating.error} title={t("companyWizard.createError")} />}
      </section>

      <footer className="cw-footer">
        <div className="cw-footer-left">
          {onCancel && (
            <Button variant="ghost" onClick={onCancel}>
              {t("common.cancel")}
            </Button>
          )}
        </div>
        <div className="cw-footer-right">
          {problem && (current.id !== "basics" || nameTouched) && (
            <span id={problemId} className="cw-problem">
              {problem}
            </span>
          )}
          {step > 0 && (
            <Button icon={ArrowLeft} onClick={() => go(step - 1)} disabled={creating.status === "busy"}>
              {t("companyWizard.back")}
            </Button>
          )}
          {isLast ? (
            <Button variant="primary" icon={Building2} onClick={() => void create()} disabled={problem !== null} busy={creating.status === "busy"} aria-describedby={problem ? problemId : undefined}>
              {t("companyWizard.createCompany")}
            </Button>
          ) : (
            <Button variant="primary" icon={ArrowRight} onClick={next} disabled={problem !== null && (current.id !== "basics" || nameTouched)} aria-describedby={problem ? problemId : undefined}>
              {t("companyWizard.next")}
            </Button>
          )}
        </div>
      </footer>
      <ConfirmDialog
        open={confirmWarned}
        onClose={() => setConfirmWarned(false)}
        onConfirm={() => void create(true)}
        title={t("ownerChoice.keepTitle")}
        confirmLabel={t("companyWizard.createCompany")}
        busy={creating.status === "busy"}
      >
        <p>{t("ownerChoice.keepBodyBoss")}</p>
        <ul>
          {warnings.map((w) => (
            <li key={w.name}>{t("ownerChoice.warningLine", { name: w.name, warning: w.warning })}</li>
          ))}
        </ul>
      </ConfirmDialog>
    </div>
  );
}

// ---- Step 1: basics -------------------------------------------------------------------

function BasicsStep({ templates, onRetry, draft, setDraft, showNameError, onSubmit }: { templates: Load<WizardTemplate[]>; onRetry: () => void; draft: WizardDraft; setDraft: (f: (d: WizardDraft) => WizardDraft) => void; showNameError: boolean; onSubmit: () => void }) {
  const t = useT();
  if (templates.status === "loading") return <Skeleton lines={5} />;
  if (templates.status === "error") return <ErrorState error={templates.error} title={t("companyWizard.templatesError")} onRetry={onRetry} />;
  const list = templates.data;
  const errors = validateBasics(draft.basics, list);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    onSubmit();
  };
  const pick = (id: string | null) => setDraft((d) => ({ ...d, basics: applyTemplate(d.basics, list, id) }));
  return (
    <form className="cw-basics" onSubmit={submit} noValidate>
      <Field label={t("companyWizard.companyName")} error={showNameError ? errors.name : null}>
        {(p) => <input {...p} className="input" value={draft.basics.name} maxLength={NAME_MAX} autoComplete="off" onChange={(e) => setDraft((d) => ({ ...d, basics: { ...d.basics, name: e.target.value } }))} />}
      </Field>
      <Field label={t("companyWizard.mission")} optional error={errors.mission} hint={t("companyWizard.missionHint")}>
        {(p) => <textarea {...p} className="textarea" rows={3} value={draft.basics.mission} maxLength={MISSION_MAX} onChange={(e) => setDraft((d) => ({ ...d, basics: { ...d.basics, mission: e.target.value } }))} />}
      </Field>
      <fieldset className="cw-fieldset" aria-describedby={errors.template ? "cw-template-warn" : undefined}>
        <legend className="cw-legend">{t("companyWizard.rowStartFrom")}</legend>
        {errors.template && (
          <p className="cw-warn" id="cw-template-warn">
            {errors.template}
          </p>
        )}
        <div className="cw-options cw-options-templates">
          <RadioCard name="cw-template" checked={draft.basics.template_id === null} onChange={() => pick(null)} title={t("companyWizard.blankCompany")} icon={<TemplateIcon size={16} />} meta={t("companyWizard.blankCompanyMeta")} />
          {list.map((tpl) => (
            <RadioCard key={tpl.id} name="cw-template" checked={draft.basics.template_id === tpl.id} onChange={() => pick(tpl.id)} title={tpl.name} icon={<TemplateIcon icon={tpl.icon} size={16} />} meta={tpl.departments.length > 0 ? plural("companyWizard.peopleIn", tpl.headcount, { departments: tpl.departments.join(", ") }) : plural("companyWizard.people", tpl.headcount)} body={tpl.description} />
          ))}
        </div>
      </fieldset>
    </form>
  );
}

// ---- Step 2: the boss -----------------------------------------------------------------

const TIERS: readonly Tier[] = ["frontier", "strong", "standard", "light", "unrated"];
/** Practice mode is not a real AI, so there is nothing to rate. */
const PRACTICE_PROVIDER = "mock";

const CONNECTION_ICON: Record<ConnectionKind, LucideIcon> = { api_key: KeyRound, subscription: LogIn, local: HardDrive };

function BossStep({ pool, candidates, apps, appOptions, draft, onChoose, onChooseApp, onRetry, onRate, onOpenAgents }: { pool: Load<PoolData>; candidates: readonly BossCandidate[] | null; apps: Load<BossAppChoice[]> | undefined; appOptions: readonly BossAppOption[] | null; draft: WizardDraft; onChoose: (c: BossCandidate) => void; onChooseApp: (a: BossAppOption) => void; onRetry: () => void; onRate: (item: ConnectedPoolItem, tier: Tier) => Promise<void>; onOpenAgents: () => void }) {
  const t = useT();
  if (pool.status === "loading") return <Skeleton lines={4} />;
  if (pool.status === "error") return <ErrorState error={pool.error} title={t("companyWizard.poolError")} onRetry={onRetry} />;
  const list = candidates ?? [];
  const openAgents = (
    <Button icon={Plug} onClick={onOpenAgents}>
      {t("companyWizard.openAgents")}
    </Button>
  );
  const appGroup = <BossApps apps={apps} options={appOptions} draft={draft} onChoose={onChooseApp} onRetry={onRetry} />;
  if (list.length === 0 && (appOptions?.length ?? 0) === 0) {
    return (
      <EmptyState icon={Plug} title={t("companyWizard.noAgentsTitle")} actions={<>{openAgents}<Button icon={RefreshCw} variant="ghost" onClick={onRetry}>{t("companyWizard.checkAgain")}</Button></>}>
        <p>{t("companyWizard.noAgentsBody")}</p>
      </EmptyState>
    );
  }
  // Only coding apps are connected: they are the whole choice.
  if (list.length === 0) return <div className="cw-boss">{appGroup}</div>;
  const anySelectable = list.some((c) => c.selectable) || (appOptions ?? []).some((a) => a.selectable);
  const minimum = bossMinimumText(pool.data.report);
  return (
    <div className="cw-boss">
      <div className="cw-toolbar">
        <p className="cw-note">{minimum ?? t("companyWizard.tooWeakNote")}</p>
        <div className="cw-toolbar-actions">
          <Button size="sm" icon={RefreshCw} variant="ghost" onClick={onRetry}>
            {t("companyWizard.checkAgain")}
          </Button>
          <Button size="sm" icon={Plug} variant="ghost" onClick={onOpenAgents}>
            {t("companyWizard.agentsTab")}
          </Button>
        </div>
      </div>
      {!anySelectable && <p className="cw-warn">{t("companyWizard.noneSelectable")}</p>}
      <p className="cw-note">{t("companyWizard.ratingNote")}</p>
      {/* What each connection badge means, as visible text rather than tooltips. */}
      <dl className="cw-kinds-key">
        {connectionKindsIn(list.map((c) => c.item.connection)).map((k) => (
          <div key={k} className="cw-kinds-row">
            <dt>{CONNECTION_LABEL[k]}</dt>
            <dd>{CONNECTION_HINT[k]}</dd>
          </div>
        ))}
      </dl>
      <fieldset className="cw-fieldset">
        <legend className="sr-only">{t("companyWizard.bossLegend")}</legend>
        <div className="cw-options cw-options-pool">
          {list.map((c) => {
            const Icon = CONNECTION_ICON[c.item.connection];
            const status = STATUS_INFO[c.item.status];
            return (
              <div key={c.item.id} className="cw-rated">
                <RadioCard
                  name="cw-boss"
                  checked={draft.boss_item_id === c.item.id}
                  disabled={!c.selectable}
                  onChange={() => onChoose(c)}
                  title={c.item.display_name}
                  meta={`${c.item.provider_name} · ${c.item.account_name}`}
                  badges={
                    <>
                      <span className="cw-kind">
                        <Icon size={12} aria-hidden />
                        {CONNECTION_LABEL[c.item.connection]}
                      </span>
                      <span className={`fb-tier fb-tier-${c.item.tier}`}>{TIER_LABEL[c.item.tier]}</span>
                      <Status tone={status.tone}>{status.label}</Status>
                    </>
                  }
                  reason={c.reason ?? c.warning}
                />
                {status.usable && c.item.provider !== PRACTICE_PROVIDER && <RateModel item={c.item} onRate={onRate} onRated={onRetry} />}
              </div>
            );
          })}
        </div>
      </fieldset>
      {appGroup}
    </div>
  );
}

/** Coding apps signed in with the owner's own account, in their own group under the AI models. */
function BossApps({ apps, options, draft, onChoose, onRetry }: { apps: Load<BossAppChoice[]> | undefined; options: readonly BossAppOption[] | null; draft: WizardDraft; onChoose: (a: BossAppOption) => void; onRetry: () => void }) {
  const t = useT();
  if (!apps) return null;
  if (apps.status === "loading") return <Skeleton lines={2} />;
  if (apps.status === "error") return <ErrorState compact error={apps.error} title={t("bossApp.loadError")} onRetry={onRetry} />;
  if (!options || options.length === 0) return null;
  return (
    <fieldset className="cw-fieldset">
      <legend className="cw-legend">{t("bossApp.groupTitle")}</legend>
      <p className="cw-note">{t("bossApp.groupNote")}</p>
      <div className="cw-options cw-options-pool">
        {options.map((a) => (
          <RadioCard key={a.choice.agent_id} name="cw-boss" checked={draft.boss_app_id === a.choice.agent_id} disabled={!a.selectable} onChange={() => onChoose(a)} title={a.choice.label} icon={<Terminal className="template-icon" size={16} aria-hidden />} meta={a.cost} reason={a.reason} />
        ))}
      </div>
    </fieldset>
  );
}

/** Only the owner can say how good a model is, and an unrated one never leads a company. */
function RateModel({ item, onRate, onRated }: { item: ConnectedPoolItem; onRate: (item: ConnectedPoolItem, tier: Tier) => Promise<void>; onRated: () => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const rate = async (tier: Tier) => {
    setBusy(true);
    setError(null);
    try {
      await onRate(item, tier);
      onRated();
    } catch (e) {
      setError(e);
      setBusy(false);
    }
  };
  return (
    <div className="cw-rate">
      <label>
        <span>{t("companyWizard.yourRating")}</span>
        <select className="select" value={item.tier} disabled={busy} aria-label={t("companyWizard.yourRatingOf", { name: item.display_name })} onChange={(e) => void rate(e.target.value as Tier)}>
          {TIERS.map((tier) => (
            <option key={tier} value={tier}>
              {TIER_LABEL[tier]}
            </option>
          ))}
        </select>
      </label>
      {error !== null && <ErrorState compact error={error} title={t("companyWizard.ratingFailed")} />}
    </div>
  );
}

// ---- Step 4: how the boss runs the team --------------------------------------------------

function TeamStep({ draft, setDraft, inApp }: { draft: WizardDraft; setDraft: (f: (d: WizardDraft) => WizardDraft) => void; inApp: boolean }) {
  const t = useT();
  return (
    <div className="cw-team">
      {inApp && <p className="cw-warn">{t("bossApp.limitsBody")}</p>}
      <fieldset className="cw-fieldset">
        <legend className="cw-legend">{t("companyWizard.rowTeam")}</legend>
        <div className="cw-options cw-options-modes">
          {MODE_OPTIONS.map((m) => (
            <RadioCard key={m.value} name="cw-mode" checked={draft.boss_staffing_mode === m.value} onChange={() => setDraft((d) => ({ ...d, boss_staffing_mode: m.value }))} title={m.title} meta={m.value === "ask_me" ? t("companyWizard.recommended") : null} body={m.explanation} />
          ))}
        </div>
      </fieldset>
      <section className="cw-rules" aria-labelledby="cw-rules-title">
        <h3 id="cw-rules-title">{t("companyWizard.rulesTitle")}</h3>
        <ul>
          {STAFFING_RULES.map((r) => (
            <li key={r}>{r}</li>
          ))}
        </ul>
      </section>
    </div>
  );
}

// ---- Step 5: review ------------------------------------------------------------------------

function ReviewStep({ draft, ctx, onEdit }: { draft: WizardDraft; ctx: WizardContext; onEdit: (step: number) => void }) {
  const t = useT();
  const rows = summarise(draft, ctx);
  return (
    <dl className="cw-summary">
      {rows.map((r) => (
        <div key={r.label} className="cw-summary-row">
          <dt>{r.label}</dt>
          <dd>
            <span className="cw-summary-value">{r.value}</span>
            {r.detail && <span className="cw-summary-detail">{r.detail}</span>}
          </dd>
          <dd className="cw-summary-edit">
            <Button size="sm" variant="ghost" onClick={() => onEdit(STEPS.findIndex((s) => s.id === r.step))} aria-label={t("companyWizard.changeLabel", { what: r.label.toLowerCase() })}>
              {t("companyWizard.change")}
            </Button>
          </dd>
        </div>
      ))}
    </dl>
  );
}

// ---- Shared ------------------------------------------------------------------------------

function RadioCard({ name, checked, disabled, onChange, title, icon, meta, body, badges, reason }: { name: string; checked: boolean; disabled?: boolean; onChange: () => void; title: string; icon?: ReactNode; meta?: string | null; body?: string | null; badges?: ReactNode; reason?: string | null }) {
  const t = useT();
  const id = useId();
  // The label names the radio by its title; the rest of the card describes it, so it is read once, in order.
  const describedBy = [meta && `${id}-meta`, badges && `${id}-badges`, body && `${id}-body`, reason && `${id}-reason`].filter(Boolean).join(" ") || undefined;
  return (
    <label className={cx("cw-option", checked && "is-selected", disabled && "is-disabled")}>
      <input type="radio" className="cw-radio" name={name} checked={checked} disabled={disabled} onChange={onChange} aria-labelledby={`${id}-title`} aria-describedby={describedBy} />
      <span className="cw-option-text">
        <span className="cw-option-title" id={`${id}-title`}>
          {icon}
          {title}
        </span>
        {meta && (
          <span className="cw-option-meta" id={`${id}-meta`}>
            {meta}
          </span>
        )}
        {badges && (
          <span className="cw-badges" id={`${id}-badges`}>
            {badges}
          </span>
        )}
        {body && (
          <span className="cw-option-body" id={`${id}-body`}>
            {body}
          </span>
        )}
        {reason && (
          <span className="cw-option-reason" id={`${id}-reason`}>
            <span className="cw-option-reason-label">{t(disabled ? "companyWizard.notAvailable" : "ownerChoice.warnLabel")}</span>{" "}
            {reason}
          </span>
        )}
      </span>
    </label>
  );
}
