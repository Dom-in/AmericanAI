/**
 * Pure logic for the "New company" wizard: step validation, which connected
 * models may be the boss, the boss's starting chain, and the review summary.
 * No React, no I/O; unit tested in logic.test.ts.
 */
import { localizeFields, localizeTable, plural, t } from "@/lib/i18n";
import { modelReason } from "@/lib/modelReasons";
import type { BossAppOption } from "./bossApps";
import { TIER_LABEL, TIER_RANK, isTry, makeId, sameTarget, tryFromOption, validateChain } from "@/features/fallback-blocks/logic";
import type { ModelOption, TryTarget } from "@/features/fallback-blocks/types";
import type {
  BossChoice,
  BossStaffingMode,
  ChainStep,
  CompanyBasics,
  ConnectedPoolItem,
  ConnectionKind,
  CreateCompanyRequest,
  EligibilityReport,
  FallbackChain,
  PoolStatus,
  WizardTemplate,
} from "./types";

export const NAME_MAX = 80;
export const MISSION_MAX = 1000;
/**
 * The employee id the boss's chain carries before the company exists: the nil UUID, because
 * `Chain.employee_id` is a UUID. The backend swaps in the real CEO id before saving the chain.
 */
export const DRAFT_BOSS_ID = "00000000-0000-0000-0000-000000000000";
/** Id of the end block in the eligibility probe chain; pool item ids never take this form. */
export const PROBE_END_ID = "__wizard_probe_end__";

// ---- Steps ------------------------------------------------------------------------

export type StepId = "basics" | "boss" | "chain" | "team" | "review";

export interface StepInfo {
  id: StepId;
  title: string;
  /** One line under the step's heading. */
  intro: string;
}

export const STEPS: readonly StepInfo[] = [
  { id: "basics", title: "Basics", intro: "Name the company, say what it is for, and start from a template or from scratch." },
  { id: "boss", title: "Choose the boss", intro: "The boss (CEO) runs the company. Pick one of the agents you connected in AI accounts." },
  { id: "chain", title: "Who steps in for the boss", intro: "If the boss's own agent cannot answer, these are tried next, from top to bottom." },
  { id: "team", title: "How the boss runs the team", intro: "Decide who picks the models and backups of the people the boss hires." },
  { id: "review", title: "Review and create", intro: "Check everything once more. Nothing is created until you press Create company." },
];
for (const s of STEPS) localizeFields(s, `companyWizard.step.${s.id}`, ["title", "intro"]);

export function stepIndex(id: StepId): number {
  return STEPS.findIndex((s) => s.id === id);
}

/** Spoken when the step changes (focus moves to the step's heading at the same time). `index` is 0-based. */
export function stepAnnouncement(index: number): string {
  const s = STEPS[index];
  return s ? t("companyWizard.stepAnnouncement", { n: index + 1, total: STEPS.length, title: s.title }) : "";
}

/** The connection kinds among `kinds`, in a fixed order, each once: for the visible key above the boss cards. */
export function connectionKindsIn(kinds: readonly ConnectionKind[]): ConnectionKind[] {
  return (Object.keys(CONNECTION_LABEL) as ConnectionKind[]).filter((k) => kinds.includes(k));
}

// ---- Draft --------------------------------------------------------------------------

export interface WizardDraft {
  basics: CompanyBasics;
  boss_item_id: string | null;
  /** The coding app the boss works in instead of a model (an external agent id); null for a model. */
  boss_app_id: string | null;
  /** The boss's chain as last saved in the embedded editor; null until a boss is chosen. */
  boss_chain: ChainStep[] | null;
  boss_staffing_mode: BossStaffingMode;
}

export function emptyDraft(): WizardDraft {
  return { basics: { name: "", mission: "", template_id: null }, boss_item_id: null, boss_app_id: null, boss_chain: null, boss_staffing_mode: "ask_me" };
}

// ---- Basics ---------------------------------------------------------------------------

export interface BasicsErrors {
  name: string | null;
  mission: string | null;
  template: string | null;
}

export function validateBasics(basics: CompanyBasics, templates: readonly WizardTemplate[]): BasicsErrors {
  const name = basics.name.trim();
  const mission = basics.mission.trim();
  return {
    name: name.length === 0 ? t("companyWizard.nameRequired") : name.length > NAME_MAX ? t("companyWizard.nameTooLong", { max: NAME_MAX + 1 }) : null,
    mission: mission.length > MISSION_MAX ? t("companyWizard.missionTooLong", { max: MISSION_MAX + 1 }) : null,
    template: basics.template_id !== null && !templates.some((t) => t.id === basics.template_id) ? t("companyWizard.templateGone") : null,
  };
}

export function firstBasicsError(errors: BasicsErrors): string | null {
  return errors.name ?? errors.mission ?? errors.template;
}

/**
 * Switch template. The name and mission follow the template while they are
 * empty or still the previous template's text; anything the owner typed stays.
 */
export function applyTemplate(basics: CompanyBasics, templates: readonly WizardTemplate[], templateId: string | null): CompanyBasics {
  const prev = templates.find((t) => t.id === basics.template_id) ?? null;
  const next = templates.find((t) => t.id === templateId) ?? null;
  const follows = (value: string, prevValue: string | null | undefined) => value.trim() === "" || (prevValue != null && value === prevValue);
  return {
    template_id: next ? next.id : null,
    name: follows(basics.name, prev?.name) ? (next?.name ?? "") : basics.name,
    mission: follows(basics.mission, prev?.mission) ? (next?.mission ?? "") : basics.mission,
  };
}

// ---- Connected pool -------------------------------------------------------------------

export const CONNECTION_LABEL: Record<ConnectionKind, string> = {
  api_key: "API key",
  subscription: "Signed in",
  local: "Local",
};
localizeFields(CONNECTION_LABEL, "companyWizard.connection", ["api_key", "subscription", "local"]);

export const CONNECTION_HINT: Record<ConnectionKind, string> = {
  api_key: "Uses an API key; the AI service charges for each use.",
  subscription: "Uses your own subscription, signed in through the AI service's own app.",
  local: "Runs on this computer; no per-token charge.",
};
localizeFields(CONNECTION_HINT, "companyWizard.connectionHint", ["api_key", "subscription", "local"]);

export type StatusTone = "ok" | "warn" | "danger" | "neutral";

export const STATUS_INFO: Record<PoolStatus, { label: string; tone: StatusTone; usable: boolean }> = {
  ready: { label: "Ready", tone: "ok", usable: true },
  // The backend's pool offers only ready entries, so a reached limit is not usable either.
  limit_reached: { label: "Limit reached", tone: "warn", usable: false },
  needs_sign_in: { label: "Needs sign-in", tone: "danger", usable: false },
  unavailable: { label: "Not available", tone: "danger", usable: false },
  disabled: { label: "Turned off", tone: "neutral", usable: false },
};
localizeTable(STATUS_INFO, "companyWizard.status", ["label"]);

const STATUS_REASON: Record<PoolStatus, string> = {
  ready: "",
  limit_reached: "Its usage limit or credit is used up for now. Try again when it resets, or pick another agent.",
  needs_sign_in: "The sign-in or key is missing or has expired. Sign in again in AI accounts.",
  unavailable: "The model is not offered right now, or the service is down. Check it in AI accounts.",
  disabled: "It is turned off in AI accounts.",
};
localizeFields(STATUS_REASON, "companyWizard.statusReason", ["limit_reached", "needs_sign_in", "unavailable", "disabled"]);

export function targetOf(item: Pick<ConnectedPoolItem, "connection" | "account_id" | "model_id">): TryTarget {
  return item.connection === "local" ? { kind: "local", account_id: item.account_id, model_id: item.model_id } : { kind: "account", account_id: item.account_id, model_id: item.model_id };
}

/** One Try step per pool item, ids = pool item ids, so one eligibility call rates every item for a position. */
export function poolProbeChain(items: readonly ConnectedPoolItem[]): FallbackChain {
  const steps: ChainStep[] = items.map((item) => ({ id: item.id, type: "try", target: targetOf(item), max_attempts: 1, on_failure: ["any"] }));
  steps.push({ id: PROBE_END_ID, type: "ask_owner" });
  return { version: 1, employee_id: DRAFT_BOSS_ID, steps };
}

/** Pool items as the block editor's model options. */
export function toModelOptions(items: readonly ConnectedPoolItem[]): ModelOption[] {
  return items.map((item) => ({
    provider: item.provider,
    provider_name: item.provider_name,
    account_id: item.account_id,
    account_name: item.account_name,
    model_id: item.model_id,
    display_name: item.display_name,
    tier: item.tier,
    local: item.connection === "local",
    available: STATUS_INFO[item.status].usable,
  }));
}

export interface BossCandidate {
  item: ConnectedPoolItem;
  selectable: boolean;
  /** Why it cannot be the boss, in plain words; null when it can. */
  reason: string | null;
  /** It can be the boss, but staffing advises against it: what may not work, in plain words. Null otherwise. */
  warning: string | null;
}

/**
 * Rate every pool item for the CEO seat. The verdict is the backend's (the
 * report from `checkEligibility("ceo", poolProbeChain(items))`); an item the
 * report does not mention is not selectable. An item that is not ready is not
 * selectable whatever the report says, with its status as the reason. One only
 * advice is against (unrated, a lower tier, a missing capability) is the owner's
 * choice: selectable, with the warning. Those that fit come first, then those with
 * a warning, strongest tier first.
 */
export function bossCandidates(items: readonly ConnectedPoolItem[], report: EligibilityReport): BossCandidate[] {
  const out = items.map((item): BossCandidate => {
    // Status first: the backend rates a non-ready item as not eligible with a reason unrelated to its status.
    if (!STATUS_INFO[item.status].usable) return { item, selectable: false, reason: item.status_message ? modelReason(item.status_message) : STATUS_REASON[item.status], warning: null };
    const verdict = report.steps[item.id];
    if (!verdict) return { item, selectable: false, reason: t("companyWizard.notChecked"), warning: null };
    const said = (verdict.reason && modelReason(verdict.reason)) ?? bossMinimumText(report) ?? t("companyWizard.notAllowedBoss");
    if (!verdict.eligible && verdict.advice === true) return { item, selectable: true, reason: null, warning: said };
    if (!verdict.eligible) return { item, selectable: false, reason: said, warning: null };
    return { item, selectable: true, reason: null, warning: null };
  });
  const fit = (c: BossCandidate) => (!c.selectable ? 0 : c.warning ? 1 : 2);
  return out.sort((a, b) => fit(b) - fit(a) || TIER_RANK[b.item.tier] - TIER_RANK[a.item.tier] || a.item.display_name.localeCompare(b.item.display_name) || a.item.account_name.localeCompare(b.item.account_name));
}

/** The boss's models the owner was warned about (the boss and its chain), with the warning, in chain order. */
export function chainWarnings(draft: WizardDraft, ctx: WizardContext): { name: string; warning: string }[] {
  const out: { name: string; warning: string }[] = [];
  for (const step of (draft.boss_chain ?? []).filter(isTry)) {
    const target = step.target;
    const hit = (ctx.candidates ?? []).find(
      (c) => c.warning && c.item.model_id === target.model_id && (target.kind === "provider" ? c.item.provider === target.provider && c.item.connection !== "local" : c.item.account_id === target.account_id),
    );
    if (hit?.warning && !out.some((w) => w.name === hit.item.display_name)) out.push({ name: hit.item.display_name, warning: hit.warning });
  }
  return out;
}

/** "A boss needs a Frontier model or better." from the report's minimum tier. */
export function bossMinimumText(report: EligibilityReport): string | null {
  const min = report.minimum_tier;
  if (!min || min === "unrated") return null;
  return min === "frontier" ? t("companyWizard.bossNeedsFrontier") : t("companyWizard.bossNeedsTier", { tier: TIER_LABEL[min] });
}

export function bossChoice(item: ConnectedPoolItem): BossChoice {
  return { pool_item_id: item.id, connection: item.connection, provider: item.provider, account_id: item.account_id, model_id: item.model_id };
}

/** The chain a newly chosen boss starts with: its own model on its own connection, then "Ask me". */
export function initialBossChain(item: ConnectedPoolItem, newId: () => string = makeId): ChainStep[] {
  const [option] = toModelOptions([item]);
  if (!option) return [];
  return [tryFromOption(option, true, newId()), { id: newId(), type: "ask_owner" }];
}

/**
 * Choose a boss. A different boss resets the chain to that boss's starting
 * chain; choosing the same one again keeps the chain as it is.
 */
export function chooseBoss(draft: WizardDraft, item: ConnectedPoolItem, newId: () => string = makeId): WizardDraft {
  if (draft.boss_item_id === item.id && draft.boss_chain) return draft.boss_app_id === null ? draft : { ...draft, boss_app_id: null };
  return { ...draft, boss_item_id: item.id, boss_app_id: null, boss_chain: initialBossChain(item, newId) };
}

/**
 * Put the boss in a coding app. It has no fallback chain: it never switches to another AI. It cannot
 * set up its hires' models there either, so that starts as "I'll do it myself" (the owner may change it).
 */
export function chooseBossApp(draft: WizardDraft, agentId: string): WizardDraft {
  if (draft.boss_app_id === agentId) return draft;
  return { ...draft, boss_item_id: null, boss_app_id: agentId, boss_chain: null, boss_staffing_mode: "off" };
}

export type BossPlace = "first" | "later" | "missing";

/** Where the boss's own model sits in its chain. */
export function bossPlaceInChain(steps: readonly ChainStep[], item: ConnectedPoolItem): BossPlace {
  const tries = steps.filter(isTry);
  const target = targetOf(item);
  // A provider-wide block for the same model also reaches the boss's connection.
  const matches = (t: TryTarget) => sameTarget(t, target) || (t.kind === "provider" && item.connection !== "local" && t.provider === item.provider && t.model_id === item.model_id);
  const at = tries.findIndex((s) => matches(s.target));
  return at < 0 ? "missing" : at === 0 ? "first" : "later";
}

export function bossPlaceNote(place: BossPlace, item: ConnectedPoolItem): string | null {
  if (place === "first") return null;
  if (place === "later") return t("companyWizard.bossNotFirst", { name: item.display_name });
  return t("companyWizard.bossMissing", { name: item.display_name });
}

// ---- Validation per step ---------------------------------------------------------------

export interface WizardContext {
  templates: readonly WizardTemplate[];
  /** Null until the pool and its eligibility have loaded. */
  candidates: readonly BossCandidate[] | null;
  /** Coding apps with the owner's sign-in; null or absent until loaded (or when they could not be read). */
  apps?: readonly BossAppOption[] | null;
}

export function selectedApp(draft: WizardDraft, ctx: WizardContext): BossAppOption | null {
  return ctx.apps?.find((a) => a.choice.agent_id === draft.boss_app_id) ?? null;
}

export function selectedCandidate(draft: WizardDraft, ctx: WizardContext): BossCandidate | null {
  return ctx.candidates?.find((c) => c.item.id === draft.boss_item_id) ?? null;
}

/** Why the owner cannot continue past `step`, or null when they can. */
export function stepProblem(step: StepId, draft: WizardDraft, ctx: WizardContext): string | null {
  switch (step) {
    case "basics":
      return firstBasicsError(validateBasics(draft.basics, ctx.templates));
    case "boss": {
      if (!ctx.candidates) return t("companyWizard.waitingAgents");
      if (draft.boss_app_id) {
        const app = selectedApp(draft, ctx);
        if (!app) return t("companyWizard.chosenGone");
        if (!app.selectable) return t("companyWizard.cannotBeBoss", { name: app.label, reason: app.reason ?? t("companyWizard.notAllowed") });
        return null;
      }
      if (!draft.boss_item_id) return t("companyWizard.chooseBoss");
      const chosen = selectedCandidate(draft, ctx);
      if (!chosen) return t("companyWizard.chosenGone");
      if (!chosen.selectable) return t("companyWizard.cannotBeBoss", { name: chosen.item.display_name, reason: chosen.reason ?? t("companyWizard.notAllowed") });
      return null;
    }
    case "chain": {
      if (draft.boss_app_id) return null;
      if (!draft.boss_chain) return t("companyWizard.chooseBossFirst");
      const models = toModelOptions((ctx.candidates ?? []).map((c) => c.item));
      const error = validateChain(draft.boss_chain, models, null).find((i) => i.severity === "error");
      return error ? t("companyWizard.chainError", { message: error.message }) : null;
    }
    case "team":
      return null;
    case "review":
      for (const s of STEPS) {
        if (s.id === "review") break;
        const p = stepProblem(s.id, draft, ctx);
        if (p) return p;
      }
      return null;
  }
}

/** The furthest step the owner may open: every step before it has no problem. */
export function furthestReachable(draft: WizardDraft, ctx: WizardContext): number {
  for (let i = 0; i < STEPS.length - 1; i++) {
    const s = STEPS[i];
    if (s && stepProblem(s.id, draft, ctx)) return i;
  }
  return STEPS.length - 1;
}

/**
 * `acceptWarnings`: the owner answered "Keep models with warnings?" for the boss's models.
 * Without it a draft with warnings builds nothing: the wizard asks first, as the employee-page editor does.
 */
export function buildCreateRequest(draft: WizardDraft, ctx: WizardContext, acceptWarnings = false): CreateCompanyRequest | null {
  if (stepProblem("review", draft, ctx)) return null;
  const basics = { name: draft.basics.name.trim(), mission: draft.basics.mission.trim(), template_id: draft.basics.template_id };
  const app = draft.boss_app_id ? selectedApp(draft, ctx) : null;
  if (app) {
    return { basics, boss: null, boss_app: app.choice.agent_id, boss_chain: { version: 1, employee_id: DRAFT_BOSS_ID, steps: [] }, boss_staffing_mode: draft.boss_staffing_mode, accept_warnings: false, boss_title: t("companyWizard.bossTitle") };
  }
  const chosen = selectedCandidate(draft, ctx);
  if (!chosen || !draft.boss_chain) return null;
  const warned = chainWarnings(draft, ctx).length > 0;
  if (warned && !acceptWarnings) return null;
  return {
    basics,
    boss: bossChoice(chosen.item),
    boss_app: null,
    boss_chain: { version: 1, employee_id: DRAFT_BOSS_ID, steps: draft.boss_chain },
    boss_staffing_mode: draft.boss_staffing_mode,
    // Only the warnings the owner just confirmed are accepted.
    accept_warnings: warned,
    boss_title: t("companyWizard.bossTitle"),
  };
}

// ---- How the boss runs the team -------------------------------------------------------

export interface ModeOption {
  value: BossStaffingMode;
  title: string;
  explanation: string;
}

export const MODE_OPTIONS: readonly ModeOption[] = [
  {
    value: "ask_me",
    title: "Ask me",
    explanation: "The boss suggests who to hire, which agent each person gets and their backup agents. Nothing changes until you approve it.",
  },
  {
    value: "auto_within_rules",
    title: "Automatically, within the rules",
    explanation: "The boss hires and sets each person's agent and backup agents by itself. Every change shows up in Activity, and you can change it afterwards.",
  },
  {
    value: "off",
    title: "I'll do it myself",
    explanation: "The boss leaves models and backups alone. You choose the agent and backup agents for every person yourself.",
  },
];
for (const m of MODE_OPTIONS) localizeFields(m, `companyWizard.mode.${m.value}`, ["title", "explanation"]);

/** The rules that hold whatever the owner chooses. Enforced by the app, not by the boss. */
export const STAFFING_RULES: readonly string[] = [
  "The boss can only use agents you connected in AI accounts.",
  "The boss can never give a manager position a weak model: managers and directors need agents rated high enough for the job.",
  "If no allowed agent is left, the work waits and you are asked. It never drops to a weaker agent.",
];
localizeFields(STAFFING_RULES as unknown as Record<string, string>, "companyWizard.rule", ["0", "1", "2"]);

// ---- Review -------------------------------------------------------------------------------

export interface SummaryRow {
  step: StepId;
  label: string;
  value: string;
  /** A second line, e.g. the chain's order or the mode's explanation. */
  detail: string | null;
}

export function describeChain(steps: readonly ChainStep[], items: readonly ConnectedPoolItem[]): string[] {
  const nameOf = (target: TryTarget) => {
    const item = items.find((i) => i.model_id === target.model_id && (target.kind === "provider" ? i.provider === target.provider : i.account_id === target.account_id));
    const name = item?.display_name ?? target.model_id;
    if (target.kind === "provider") return t("companyWizard.anyConnection", { name, provider: item?.provider_name ?? target.provider });
    return item ? t("companyWizard.nameWithAccount", { name, account: item.account_name }) : name;
  };
  return steps.map((s) => {
    switch (s.type) {
      case "try":
        return t("companyWizard.chainTry", { name: nameOf(s.target) });
      case "wait":
        return t("companyWizard.chainWait", { seconds: s.seconds });
      case "ask_owner":
        return t("companyWizard.chainAsk");
      case "stop":
        return t("companyWizard.chainStop");
    }
  });
}

function sentence(text: string): string {
  return text ? `${text.charAt(0).toUpperCase()}${text.slice(1)}.` : text;
}

export function summarise(draft: WizardDraft, ctx: WizardContext): SummaryRow[] {
  const template = ctx.templates.find((t) => t.id === draft.basics.template_id) ?? null;
  const chosen = selectedCandidate(draft, ctx);
  const app = draft.boss_app_id ? selectedApp(draft, ctx) : null;
  const items = (ctx.candidates ?? []).map((c) => c.item);
  const mode = MODE_OPTIONS.find((m) => m.value === draft.boss_staffing_mode);
  const chain = draft.boss_chain ?? [];
  const fallbacks = chain.filter(isTry).length - (chosen && bossPlaceInChain(chain, chosen.item) !== "missing" ? 1 : 0);
  return [
    { step: "basics", label: t("companyWizard.rowName"), value: draft.basics.name.trim() || t("companyWizard.notSet"), detail: null },
    { step: "basics", label: t("companyWizard.rowMission"), value: draft.basics.mission.trim() || t("companyWizard.noMission"), detail: null },
    {
      step: "basics",
      label: t("companyWizard.rowStartFrom"),
      value: template ? t("companyWizard.templateValue", { name: template.name }) : t("companyWizard.blankCompany"),
      detail: template ? plural("companyWizard.templateHires", Math.max(0, template.headcount - 1)) : t("companyWizard.onlyBoss"),
    },
    app
      ? { step: "boss", label: t("companyWizard.rowBoss"), value: app.label, detail: t("bossApp.reviewDetail", { app: app.choice.app, cost: app.cost }) }
      : {
      step: "boss",
      label: t("companyWizard.rowBoss"),
      value: chosen ? `${chosen.item.display_name}, ${chosen.item.provider_name}` : t("companyWizard.notChosen"),
      detail: chosen ? t("companyWizard.bossDetail", { connection: CONNECTION_LABEL[chosen.item.connection], account: chosen.item.account_name, tier: TIER_LABEL[chosen.item.tier] }) : null,
    },
    app
      ? { step: "chain", label: t("companyWizard.rowFallbacks"), value: t("companyWizard.noFallbacks"), detail: t("bossApp.noChain", { app: app.choice.app }) }
      : {
      step: "chain",
      label: t("companyWizard.rowFallbacks"),
      value: draft.boss_chain ? (fallbacks <= 0 ? t("companyWizard.noFallbacks") : plural("companyWizard.fallbackCount", fallbacks)) : t("companyWizard.notSet"),
      detail: draft.boss_chain ? sentence(describeChain(chain, items).join(t("companyWizard.chainThen"))) : null,
    },
    { step: "team", label: t("companyWizard.rowTeam"), value: mode?.title ?? draft.boss_staffing_mode, detail: mode?.explanation ?? null },
    ...warningRows(app ? [] : chainWarnings(draft, ctx)),
  ];
}

function warningRows(warnings: readonly { name: string; warning: string }[]): SummaryRow[] {
  if (warnings.length === 0) return [];
  return [
    {
      step: "chain",
      label: t("ownerChoice.rowWarnings"),
      value: warnings.map((w) => w.name).join(", "),
      detail: warnings.map((w) => t("ownerChoice.warningLine", { name: w.name, warning: w.warning })).join(" "),
    },
  ];
}
