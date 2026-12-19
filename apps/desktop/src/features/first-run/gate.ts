/**
 * When the first-run setup is shown, and what it remembers. A view preference in
 * this window's local storage; companies themselves always come from the backend.
 */
import type { Connections, Extras, LocalStatus } from "./types";
import type { LocalProbe, ProviderAccount } from "@/lib/api";

const DONE_KEY = "aai.first-run.done";
const EXTRAS_KEY = "aai.first-run.extras";

function store(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function firstRunDone(): boolean {
  return store()?.getItem(DONE_KEY) === "1";
}

/**
 * Keeps the optional extras chosen in setup. Discord presence and automatic update
 * checks have no backend setting yet, so the choice is kept here for when they do.
 */
export function saveFirstRunExtras(extras: Extras): void {
  store()?.setItem(EXTRAS_KEY, JSON.stringify(extras));
}

/** The extras chosen in setup, or null when none were saved. */
export function savedFirstRunExtras(): Extras | null {
  try {
    const raw = store()?.getItem(EXTRAS_KEY);
    return raw ? (JSON.parse(raw) as Extras) : null;
  } catch {
    return null;
  }
}

/** Setup is finished: it is not shown again in this window's profile. */
export function markFirstRunDone(): void {
  try {
    store()?.setItem(DONE_KEY, "1");
  } catch {
    // Storage blocked: setup shows again next launch, which is harmless.
  }
}

/** First launch: setup not finished here and the backend reports no company yet. */
export function shouldShowFirstRun(done: boolean, companyCount: number | undefined): boolean {
  return !done && companyCount === 0;
}

/** What the first-run Connect step counts, from saved accounts and local server probes. */
export function connectionsFrom(accounts: readonly ProviderAccount[], probes: readonly LocalProbe[]): Connections {
  const local: LocalStatus[] = (["ollama", "lm_studio"] as const).map((runtime) => {
    const p = probes.find((x) => x.provider === runtime);
    return { runtime, running: !!p?.reachable, models: p?.reachable ? p.models.length : 0 };
  });
  // Signing in with a vendor's app is not connected in the backend yet, so its state stays unknown.
  return { apiKeys: accounts.filter((a) => a.has_secret).length, signIn: [], local };
}
