/** Pure logic of the "Own this result" screen. */
import type { Tone } from "@/components/ui";
import type { AskFirst, OutcomeLimits, OutcomeView } from "./api-outcomes";
import { MICROS_PER_UNIT } from "./budget";

/** Under the tasks prefix: every task change refreshes the jobs made of tasks. */
export const outcomesKey = (companyId: string) => ["tasks", "outcomes", companyId] as const;

export const ASK_FIRST: readonly AskFirst[] = ["write", "delete", "execute", "network", "install", "publish"];
/** Ticked in a new job: what is hard to take back. */
export const ASK_FIRST_DEFAULT: readonly AskFirst[] = ["delete", "install", "publish"];
/** Offered rhythms in hours; `null` is "only at the deadline and when it is done". */
export const CHECK_IN_HOURS: readonly (number | null)[] = [null, 4, 24, 72, 168];

/** One thing to say about a job: the most urgent one. */
export type OutcomeSituation = "draft" | "needs_you" | "limit" | "overdue" | "failed" | "working" | "waiting" | "paused" | "done" | "stopped";

export function situationOf(job: OutcomeView): OutcomeSituation {
  if (job.status !== "active") return job.status;
  if (job.waiting_approvals > 0) return "needs_you";
  if (job.limit_hit) return "limit";
  if (job.task_status === "failed") return "failed";
  if (job.overdue) return "overdue";
  return job.working ? "working" : "waiting";
}

export const SITUATION_TONE: Record<OutcomeSituation, Tone> = {
  draft: "neutral",
  needs_you: "warn",
  limit: "warn",
  overdue: "warn",
  failed: "danger",
  working: "accent",
  waiting: "neutral",
  paused: "neutral",
  done: "ok",
  stopped: "neutral",
};

/** The one obvious next step, or none while the job gets on by itself. */
export type NextStep = "start" | "review" | "limits" | "continue" | "none";

export function nextStep(job: OutcomeView): NextStep {
  switch (situationOf(job)) {
    case "draft":
      return "start";
    case "needs_you":
      return "review";
    case "limit":
      return "limits";
    case "paused":
    case "waiting":
      return "continue";
    case "overdue":
      return job.working ? "limits" : "continue";
    default:
      return "none";
  }
}

/** Dollars typed by a person, as micros; null when it is not a usable amount. */
export function parseDollars(text: string): number | null {
  const clean = text.trim().replace(/^\$\s*/, "").replace(",", ".");
  if (!/^\d+(\.\d{1,2})?$/.test(clean)) return null;
  const micros = Math.round(Number(clean) * MICROS_PER_UNIT);
  return micros > 0 ? micros : null;
}

/** One proof per line, without empty lines and list marks. */
export function parseCriteria(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.replace(/^\s*(?:[-*•]|\d+[.)])\s+/, "").trim())
    .filter(Boolean);
}

const pad = (n: number) => String(n).padStart(2, "0");

/** A date for `<input type="datetime-local">`, in local time. */
export function toLocalInput(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** The typed local date as ISO time; null when empty, unreadable or not after `now`. */
export function parseDeadline(text: string, now: Date = new Date()): string | null {
  const date = new Date(text);
  return Number.isNaN(date.getTime()) || date <= now ? null : date.toISOString();
}

export interface LimitsDraft {
  deadline: string;
  dollars: string;
  askFirst: AskFirst[];
  checkIn: number | null;
}

export function draftOf(limits: OutcomeLimits): LimitsDraft {
  return {
    deadline: toLocalInput(new Date(limits.deadline)),
    dollars: (limits.cap_micros / MICROS_PER_UNIT).toFixed(2),
    askFirst: limits.must_ask,
    checkIn: limits.check_in_hours,
  };
}

/**
 * The limits to send, or null while a field is not usable. `kept` is the job's
 * own deadline: unchanged, it may already have passed.
 */
export function limitsOf(draft: LimitsDraft, kept: string | null = null, now: Date = new Date()): OutcomeLimits | null {
  const same = kept !== null && draft.deadline === toLocalInput(new Date(kept));
  const deadline = same ? kept : parseDeadline(draft.deadline, now);
  const cap = parseDollars(draft.dollars);
  if (!deadline || cap === null) return null;
  return { deadline, cap_micros: cap, must_ask: ASK_FIRST.filter((a) => draft.askFirst.includes(a)), check_in_hours: draft.checkIn };
}
