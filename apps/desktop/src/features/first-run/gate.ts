/**
 * When the first-run setup is shown, and what it remembers. A view preference in
 * this window's local storage; companies themselves always come from the backend.
 */
import type { Extras } from "./types";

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
 * The extras an older build (before 0.1.1) kept in local storage. They now live
 * in the backend (see extras.ts); this copy is read only to move it there once.
 */
export function savedFirstRunExtras(): Extras | null {
  try {
    const raw = store()?.getItem(EXTRAS_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as Partial<Extras> | null;
    if (typeof v?.discordPresence !== "boolean" || typeof v.autoCheckUpdates !== "boolean") return null;
    return { discordPresence: v.discordPresence, autoCheckUpdates: v.autoCheckUpdates };
  } catch {
    return null;
  }
}

/** Forget the local copy once it is in the backend. */
export function clearSavedFirstRunExtras(): void {
  try {
    store()?.removeItem(EXTRAS_KEY);
  } catch {
    // Storage blocked: nothing was saved there either.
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
