/**
 * When to show "What's new". Pure, so every case is tested without a backend.
 *
 * - The version last seen is kept in the app preferences (`last_seen_version`).
 * - A new install stores the version it started on and shows nothing.
 * - After an update to a version with highlights, the popup shows once on the
 *   main screen; closing it stores the version.
 * - The same version, an older one or a version with no highlights: nothing to show.
 */

/** `setup`: the first-run setup is on screen. `main`: signed in, past setup. */
export type Screen = "setup" | "main";

/** `store`: save the current version silently. `show`: open the popup. */
export type WhatsNewDecision = "none" | "store" | "show";

export interface WhatsNewInput {
  current: string;
  lastSeen: string | null;
  screen: Screen;
  hasHighlights: (version: string) => boolean;
}

export function decideWhatsNew({ current, lastSeen, screen, hasHighlights }: WhatsNewInput): WhatsNewDecision {
  if (lastSeen === current) return "none";
  // First launch: a newcomer needs no changelog. Store now, before setup ends.
  if (screen === "setup") return lastSeen === null ? "store" : "none";
  // Nothing stored past setup: a build before 0.1.2 ran here, so this is an update.
  if (lastSeen !== null && !isNewer(current, lastSeen)) return "store";
  return hasHighlights(current) ? "show" : "store";
}

/** What this window already did: the version whose popup was closed, and the one it saved. */
export interface Seen {
  closed: string | null;
  saved: string | null;
}

export const NOTHING_SEEN: Seen = { closed: null, saved: null };

/**
 * One look at the inputs: whether the popup is open, and a version to save now
 * (each version is saved at most once per window, so a failed save does not loop).
 */
export function whatsNewStep(input: WhatsNewInput, seen: Seen): { show: boolean; save: string | null } {
  const decision = decideWhatsNew(input);
  return {
    show: decision === "show" && seen.closed !== input.current,
    save: decision === "store" && seen.saved !== input.current ? input.current : null,
  };
}

/** The owner closed the popup of `version`: it stays closed, and `version` is saved. */
export function closeWhatsNew(version: string): Seen {
  return { closed: version, saved: version };
}

/** Whether `a` is a later version than `b` ("0.1.10" after "0.1.9"). An unreadable version counts as different, so later. */
export function isNewer(a: string, b: string): boolean {
  const pa = parts(a);
  const pb = parts(b);
  if (!pa || !pb) return a !== b;
  for (let i = 0; i < 3; i++) if (pa[i] !== pb[i]) return pa[i]! > pb[i]!;
  return false;
}

function parts(v: string): number[] | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)/.exec(v.trim());
  return m ? m.slice(1, 4).map(Number) : null;
}
