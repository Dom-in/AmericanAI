/** Form logic for the review-comment settings. The backend checks everything again. */
import type { PrCommentSettings, PrCommentStatus } from "@/lib/api-pr-comments";

export const MIN_TASKS = 1;
export const MAX_TASKS = 10;

export interface Draft {
  enabled: boolean;
  /** As typed: logins separated by commas, spaces or new lines. */
  reviewers: string;
  max: number;
}

export const draftOf = (s: PrCommentSettings): Draft => ({ enabled: s.enabled, reviewers: s.reviewers.join(", "), max: s.max_fix_tasks });

/** The logins in `text`, without a leading @ and without repeats. */
export function parseLogins(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of text.split(/[\s,;]+/)) {
    const login = part.replace(/^@/, "");
    if (!login || seen.has(login.toLowerCase())) continue;
    seen.add(login.toLowerCase());
    out.push(login);
  }
  return out;
}

/** The first entry that cannot be a login: GitHub's `name` or `name[bot]`, or a Forgejo user name, which may contain dots. */
export const badLogin = (logins: readonly string[]): string | null => logins.find((l) => !/^[A-Za-z0-9_.-]{1,100}(\[bot\])?$/.test(l)) ?? null;

export const validMax = (n: number): boolean => Number.isInteger(n) && n >= MIN_TASKS && n <= MAX_TASKS;

export const settingsOf = (d: Draft): PrCommentSettings => ({ enabled: d.enabled, max_fix_tasks: d.max, reviewers: parseLogins(d.reviewers) });

export const isDirty = (d: Draft, saved: PrCommentSettings): boolean => JSON.stringify(settingsOf(d)) !== JSON.stringify(saved);

export type PrState = "needsYou" | "error" | "notChecked" | "hasTask" | "quiet";

/** What matters most about one pull request. */
export function prState(s: PrCommentStatus): PrState {
  if (s.owner_notified_at) return "needsYou";
  if (s.last_error) return "error";
  if (!s.last_checked_at) return "notChecked";
  return s.fix_tasks > 0 && s.last_task ? "hasTask" : "quiet";
}
