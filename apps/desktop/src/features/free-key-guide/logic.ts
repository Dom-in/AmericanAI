/** Pure logic for the free-key guide: state machine, key checks and the hand-off. */
import { t, tr } from "@/lib/i18n";
import type { NewAccount } from "../provider-dashboard/types";
import type { FreeKeyProvider, GuideAction, GuideState, GuideStep, ProviderKind } from "./types";

export const INITIAL_STATE: GuideState = { step: "choose", provider: null, opened: false, acknowledged: false };

/** The label shown next to every free-tier fact. */
export const mayChange = (): string => t("freeKeyGuide.mayChange");

const STEP_KEY: Record<GuideStep, string> = {
  choose: "freeKeyGuide.stepChoose",
  create: "freeKeyGuide.stepCreate",
  paste: "freeKeyGuide.stepPaste",
  done: "freeKeyGuide.stepDone",
};

export const stepLabel = (step: GuideStep): string => t(STEP_KEY[step]);

type VendorField = "free_tier" | "data_use" | "caveat";

/**
 * A vendor fact in the current language. data.ts keeps the sourced English;
 * a translation lives at `freeKeyGuide.vendor.<kind>.<field>` and falls back to it.
 */
export function vendorText(p: FreeKeyProvider, field: VendorField): string {
  const english = p[field] ?? "";
  return tr(`freeKeyGuide.vendor.${p.kind}.${field}`, english);
}

/** The vendor's steps in the current language, falling back to data.ts. */
export function vendorSteps(p: FreeKeyProvider): string[] {
  return p.steps.map((step, i) => tr(`freeKeyGuide.vendor.${p.kind}.step${i + 1}`, step));
}

export function findProvider(list: readonly FreeKeyProvider[], kind: ProviderKind | null): FreeKeyProvider | null {
  return kind == null ? null : (list.find((p) => p.kind === kind) ?? null);
}

/** Whether "Next" is allowed on the current step. */
export function canAdvance(state: GuideState): boolean {
  switch (state.step) {
    case "choose":
      return state.provider != null;
    case "create":
      return state.acknowledged;
    default:
      return false;
  }
}

export function guideReducer(state: GuideState, action: GuideAction): GuideState {
  switch (action.type) {
    case "choose":
      if (state.step !== "choose") return state;
      // A different vendor starts the reading over.
      return action.provider === state.provider ? state : { ...state, provider: action.provider, opened: false, acknowledged: false };
    case "opened":
      return state.step === "create" ? { ...state, opened: true } : state;
    case "acknowledge":
      return state.step === "create" ? { ...state, acknowledged: action.value } : state;
    case "next":
      if (!canAdvance(state)) return state;
      return { ...state, step: state.step === "choose" ? "create" : "paste" };
    case "back":
      if (state.step === "create") return { ...state, step: "choose" };
      if (state.step === "paste") return { ...state, step: "create" };
      return state;
    case "saved":
      return state.step === "paste" ? { ...state, step: "done" } : state;
    case "reset":
      return INITIAL_STATE;
  }
}

/** Position of a step, 1-based, for "Step 2 of 3". `done` has none. */
export function stepNumber(step: GuideStep): number | null {
  return step === "choose" ? 1 : step === "create" ? 2 : step === "paste" ? 3 : null;
}

/**
 * The key as it will be handed off: surrounding whitespace and quotes removed
 * (common when copying from a web page). Never logged or stored.
 */
export function cleanKey(raw: string): string {
  return raw.trim().replace(/^["'`]+|["'`]+$/g, "").trim();
}

/**
 * A problem with the pasted key, or `null`. Only checks that need no vendor
 * knowledge: key formats are not validated, since most vendors do not
 * document them. The gateway's own check runs after the hand-off.
 */
export function keyProblem(raw: string): string | null {
  const key = cleanKey(raw);
  if (key.length === 0) return t("freeKeyGuide.keyEmpty");
  if (/\s/.test(key)) return t("freeKeyGuide.keySpaces");
  if (/^https?:\/\//i.test(key)) return t("freeKeyGuide.keyUrl");
  return null;
}

/** The URL is one the guide may open: https only. */
export function isOpenableUrl(url: string): boolean {
  try {
    return new URL(url).protocol === "https:";
  } catch {
    return false;
  }
}

/**
 * The provider-dashboard `NewAccount` an adapter can send for a guided key.
 * Only fields the gateway stores; no cap, group or priority is invented.
 */
export function newAccountFor(provider: FreeKeyProvider, key: string): NewAccount {
  return {
    provider: provider.kind,
    display_name: t("freeKeyGuide.accountName", { name: provider.name }),
    base_url: null,
    api_key: key,
    account_group: null,
    priority: null,
    monthly_limit_usd: null,
  };
}

/** Plain-language "checked on" text. */
export function checkedText(p: FreeKeyProvider): string {
  return t("freeKeyGuide.checked", { date: p.checked });
}

/**
 * Entries that break the rules of this guide (used by tests and at load):
 * missing facts, a non-https link, a bad date.
 */
export function entryProblems(p: FreeKeyProvider): string[] {
  const out: string[] = [];
  if (!p.kind.trim()) out.push("kind is empty");
  if (!p.name.trim()) out.push("name is empty");
  if (!isOpenableUrl(p.create_key_url)) out.push("create_key_url is not https");
  if (!isOpenableUrl(p.source_url)) out.push("source_url is not https");
  if (!/^\d{4}-\d{2}-\d{2}$/.test(p.checked)) out.push("checked is not YYYY-MM-DD");
  if (!p.free_tier.trim()) out.push("free_tier is empty");
  if (!p.data_use.trim()) out.push("data_use is empty");
  if (p.steps.length === 0) out.push("no steps");
  if (!p.source_doc.startsWith("docs/integrations/")) out.push("source_doc is not a docs/integrations file");
  return out;
}
