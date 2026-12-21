/** Command palette model and matching. Pure: the palette component supplies the commands. */

export interface PaletteCommand {
  id: string;
  title: string;
  /** Section heading, e.g. "Go to" or "Actions". */
  section: string;
  /** Secondary text shown beside the title. */
  hint?: string;
  /** Extra words to match that are not displayed. */
  keywords?: string;
  /** Display-only shortcut, e.g. "Ctrl+N". */
  shortcut?: string;
  /** Present when the command cannot run right now; shown instead of the hint. */
  disabledReason?: string;
  /** The hint is a whole sentence: it goes on its own line and is never cut off. */
  long?: boolean;
  run: () => void;
}

export interface ScoredCommand<C> {
  command: C;
  score: number;
}

const normalise = (s: string) => s.toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "");

/**
 * Score how well `query` matches `text`, or `null` for no match.
 * Every query character must appear in order. Higher is better:
 * prefix > word start > contiguous run > scattered.
 */
export function matchScore(query: string, text: string): number | null {
  const q = normalise(query).trim();
  const t = normalise(text);
  if (q === "") return 0;
  if (t.startsWith(q)) return 1000 - t.length;
  const wordAt = t.indexOf(` ${q}`);
  if (wordAt >= 0) return 800 - wordAt;
  const at = t.indexOf(q);
  if (at >= 0) return 600 - at;

  let score = 0;
  let ti = 0;
  let streak = 0;
  for (const ch of q) {
    if (ch === " ") continue;
    const found = t.indexOf(ch, ti);
    if (found < 0) return null;
    streak = found === ti ? streak + 1 : 0;
    const wordStart = found === 0 || t[found - 1] === " ";
    score += 10 + streak * 5 + (wordStart ? 15 : 0) - Math.min(found - ti, 10);
    ti = found + 1;
  }
  return Math.max(1, Math.min(score, 500));
}

/**
 * Commands matching `query`, best first. With an empty query the original
 * order is kept. Titles outrank keyword and hint matches; ties keep input order.
 * `boost` (optional) adds a small bonus per command, e.g. from how often it is used.
 */
export function filterCommands<C extends Pick<PaletteCommand, "title" | "keywords" | "hint" | "section">>(commands: readonly C[], query: string, boost?: (command: C) => number): C[] {
  if (query.trim() === "") return [...commands];
  const scored: (ScoredCommand<C> & { index: number })[] = [];
  commands.forEach((command, index) => {
    const title = matchScore(query, command.title);
    // Keywords and hints must contain the query outright; scattered-letter matching there is noise.
    const extra = normalise(`${command.keywords ?? ""} ${command.hint ?? ""} ${command.section}`);
    const secondary = extra.includes(normalise(query).trim()) ? matchScore(query, extra) : null;
    const score = Math.max(title === null ? -1 : title + 1000, secondary === null ? -1 : secondary);
    if (score >= 0) scored.push({ command, score: score + (boost?.(command) ?? 0), index });
  });
  scored.sort((a, b) => b.score - a.score || a.index - b.index);
  return scored.map((s) => s.command);
}

/** Group commands by section, preserving the order sections first appear in. */
export function groupBySection<C extends Pick<PaletteCommand, "section">>(commands: readonly C[]): { section: string; commands: C[] }[] {
  const groups: { section: string; commands: C[] }[] = [];
  for (const command of commands) {
    let group = groups.find((g) => g.section === command.section);
    if (!group) {
      group = { section: command.section, commands: [] };
      groups.push(group);
    }
    group.commands.push(command);
  }
  return groups;
}

/** Next index when moving through a list with the arrow keys, wrapping at both ends. */
export function cycleIndex(current: number, delta: number, length: number): number {
  if (length <= 0) return 0;
  return (((current + delta) % length) + length) % length;
}

/** What a key press in the palette's search box does. */
export type PaletteKeyAction = { kind: "move"; delta: 1 | -1 } | { kind: "run"; index: number | null } | { kind: "scope" } | { kind: "close" } | null;

/**
 * The palette's keys: arrows move, Enter opens the chosen row, Ctrl+1..9 opens the nth row,
 * Tab switches the search scope, Esc and Ctrl+K close. Anything else is typing (`null`).
 * `index` null means the chosen row.
 */
export function paletteKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">): PaletteKeyAction {
  const ctrl = e.ctrlKey || e.metaKey;
  if (e.altKey) return null;
  if (!ctrl && !e.shiftKey && e.key === "ArrowDown") return { kind: "move", delta: 1 };
  if (!ctrl && !e.shiftKey && e.key === "ArrowUp") return { kind: "move", delta: -1 };
  if (!ctrl && !e.shiftKey && e.key === "Enter") return { kind: "run", index: null };
  if (!ctrl && !e.shiftKey && e.key === "Tab") return { kind: "scope" };
  if (!ctrl && e.key === "Escape") return { kind: "close" };
  if (ctrl && !e.shiftKey && e.key.toLowerCase() === "k") return { kind: "close" };
  if (ctrl && !e.shiftKey && /^[1-9]$/.test(e.key)) return { kind: "run", index: Number(e.key) - 1 };
  return null;
}
