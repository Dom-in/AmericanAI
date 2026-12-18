/** Pure logic for the first-run flow. */
import { DEFAULT_LOCALES, LOCAL_NAMES, S, SIGN_IN_VENDORS } from "./strings";
import type { Connections, Extras, FirstRunAction, FirstRunResult, FirstRunState, LocaleOption, LocalRuntime, SignInVendor, Step } from "./types";
import { STEPS } from "./types";

/** Discord presence on (Basic level), automatic update checks on. */
export const DEFAULT_EXTRAS: Extras = { discordPresence: true, autoCheckUpdates: true };

export const EMPTY_CONNECTIONS: Connections = { apiKeys: 0, signIn: [], local: [] };

export function initialState(locale = "en"): FirstRunState {
  return { step: "language", locale, skipAi: false, company: null, extras: { ...DEFAULT_EXTRAS } };
}

export const stepIndex = (step: Step) => STEPS.indexOf(step);
/** 1-based, as shown to the owner. */
export const stepNumber = (step: Step) => stepIndex(step) + 1;

/** Sign-in vendors that count as connected: app installed and not known to be signed out. */
export function connectedSignIn(c: Connections): SignInVendor[] {
  return c.signIn.filter((s) => s.install === "installed" && s.signedIn === true).map((s) => s.vendor);
}

/** Local runtimes that count as connected: running with at least one model. */
export function connectedLocal(c: Connections): LocalRuntime[] {
  return c.local.filter((l) => l.running && l.models > 0).map((l) => l.runtime);
}

export function connectedCount(c: Connections): number {
  return (c.apiKeys > 0 ? 1 : 0) + connectedSignIn(c).length + connectedLocal(c).length;
}

export const hasConnection = (c: Connections) => connectedCount(c) > 0;

/** Whether "Next" is allowed on `state.step`. */
export function canAdvance(state: FirstRunState, c: Connections): boolean {
  switch (state.step) {
    case "connect":
      return hasConnection(c) || state.skipAi;
    case "company":
      return state.company !== null;
    case "done":
      return false;
    default:
      return true;
  }
}

/** Why "Next" is off, for the hint under the buttons. null when it is on. */
export function advanceProblem(state: FirstRunState, c: Connections): string | null {
  if (state.step === "connect" && !canAdvance(state, c)) return S.needOne;
  return null;
}

export function reducer(state: FirstRunState, action: FirstRunAction): FirstRunState {
  const i = stepIndex(state.step);
  switch (action.type) {
    case "locale":
      return { ...state, locale: action.code };
    case "next":
      return i < STEPS.length - 1 ? { ...state, step: STEPS[i + 1]! } : state;
    case "back":
      return i > 0 ? { ...state, step: STEPS[i - 1]! } : state;
    case "goto":
      return { ...state, step: action.step };
    case "skipAi":
      return { ...state, skipAi: action.value };
    case "company":
      return { ...state, company: action.value };
    case "extras":
      return { ...state, extras: { ...state.extras, ...action.patch } };
  }
}

/** The language to show: the requested one if offered, else English, else the first offered. */
export function pickLocale(locales: readonly LocaleOption[], wanted: string | undefined): string {
  if (wanted && locales.some((l) => l.code === wanted)) return wanted;
  const base = wanted?.split("-")[0];
  const sameBase = base ? locales.find((l) => l.code.split("-")[0] === base) : undefined;
  if (sameBase) return sameBase.code;
  return locales.find((l) => l.code === "en")?.code ?? locales[0]?.code ?? "en";
}

export function localeName(locales: readonly LocaleOption[], code: string): string {
  return locales.find((l) => l.code === code)?.nativeName ?? DEFAULT_LOCALES.find((l) => l.code === code)?.nativeName ?? code;
}

export function result(state: FirstRunState, c: Connections): FirstRunResult {
  const connected = { apiKeys: c.apiKeys, signIn: connectedSignIn(c), local: connectedLocal(c) };
  return {
    locale: state.locale,
    connected,
    skippedAi: !hasConnection(c),
    company: state.company ?? "skipped",
    extras: { ...state.extras },
  };
}

const vendorName = (v: SignInVendor) => SIGN_IN_VENDORS.find((x) => x.vendor === v)?.name ?? v;

/** Rows for the Done step, label then value. */
export function summaryRows(r: FirstRunResult, locales: readonly LocaleOption[]): [string, string][] {
  const ai = [...(r.connected.apiKeys > 0 ? [S.apiKeysPart(r.connected.apiKeys)] : []), ...r.connected.signIn.map(vendorName), ...r.connected.local.map((l) => LOCAL_NAMES[l])];
  return [
    [S.sumLanguage, localeName(locales, r.locale)],
    [S.sumAi, ai.length ? ai.join(", ") : S.sumNone],
    [S.sumCompany, r.company === "wizard" ? S.sumWizard : S.sumSkipped],
    [S.sumDiscord, r.extras.discordPresence ? S.onBasic : S.off],
    [S.sumUpdates, r.extras.autoCheckUpdates ? S.autoCheck : S.manualCheck],
  ];
}

export const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Only http(s) links are handed to the browser. */
export function isOpenableUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || u.protocol === "http:";
  } catch {
    return false;
  }
}
