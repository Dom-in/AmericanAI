/**
 * What the command palette remembers between openings, on this computer only:
 * how often and how recently each command was run. It feeds the "Recent"
 * section and nudges frequently used commands up among similar matches.
 */

export interface CommandUse {
  /** Times run. */
  n: number;
  /** Last run, epoch milliseconds. */
  at: number;
}

export type Usage = Record<string, CommandUse>;

const KEY = "aai.palette.usage";
/** Older entries are dropped beyond this many, so the record stays small. */
export const MAX_REMEMBERED = 50;
const DAY = 24 * 60 * 60 * 1000;
/** The most a command's history can add to its match score (see filterCommands). */
export const MAX_BOOST = 150;

/** Keep only well-formed entries; anything else in storage is ignored. */
export function parseUsage(raw: unknown): Usage {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const out: Usage = {};
  for (const [id, v] of Object.entries(raw)) {
    if (v && typeof v === "object" && Number.isFinite((v as CommandUse).n) && Number.isFinite((v as CommandUse).at) && (v as CommandUse).n > 0) {
      out[id] = { n: Math.floor((v as CommandUse).n), at: (v as CommandUse).at };
    }
  }
  return out;
}

/** Record one run of `id`, keeping at most MAX_REMEMBERED commands (the most recent). */
export function recordUse(usage: Usage, id: string, now: number): Usage {
  const next: Usage = { ...usage, [id]: { n: (usage[id]?.n ?? 0) + 1, at: now } };
  const ids = Object.keys(next);
  if (ids.length <= MAX_REMEMBERED) return next;
  ids.sort((a, b) => next[b]!.at - next[a]!.at);
  return Object.fromEntries(ids.slice(0, MAX_REMEMBERED).map((k) => [k, next[k]!]));
}

/**
 * Frequency weighted by recency, as a score bonus from 0 to MAX_BOOST. It is
 * small next to the gap between match kinds, so a scattered-letter match never
 * overtakes a title that starts with the query just because it was used more.
 */
export function usageBoost(use: CommandUse | undefined, now: number): number {
  if (!use) return 0;
  const age = Math.max(0, now - use.at);
  const recency = age < DAY ? 1 : age < 7 * DAY ? 0.7 : age < 30 * DAY ? 0.4 : 0.15;
  return Math.min(MAX_BOOST, Math.round(40 * Math.log2(1 + use.n) * recency));
}

/** Ids run most recently first, limited to `limit`, keeping only those `exists` accepts. */
export function recentIds(usage: Usage, limit: number, exists: (id: string) => boolean): string[] {
  return Object.entries(usage)
    .filter(([id]) => exists(id))
    .sort((a, b) => b[1].at - a[1].at)
    .slice(0, limit)
    .map(([id]) => id);
}

export function loadUsage(): Usage {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? parseUsage(JSON.parse(raw)) : {};
  } catch {
    // Unreadable or blocked storage: the palette works, it just has no history.
    return {};
  }
}

export function saveUsage(usage: Usage): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(usage));
  } catch {
    // Storage full or blocked: history is not kept, nothing else is affected.
  }
}

/** A question asked in the palette joins the main assistant's message box; text already there stays above it. */
export function mergeDraft(draft: string, asked: string): string {
  const merged = draft.trim() === "" ? asked : draft.endsWith(asked) ? draft : `${draft}\n${asked}`;
  return merged.slice(0, 8000);
}
