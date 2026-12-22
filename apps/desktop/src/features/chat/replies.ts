/**
 * What became of the owner's messages and how the answers to them stand, for the thread.
 * All of it is recorded by the backend (`ChatPage.deliveries` and `.replies`); nothing is
 * guessed from what an employee wrote. No JSX; unit tested in `replies.test.ts`.
 */
import type { ChatDelivery, ChatHoldCause, ChatMessage, ChatPage, ChatQueued, ChatReply, ChatReplyUsage } from "@/lib/api-chat";
import type { RunSummary } from "@/lib/api";
import { RELEASE_STOP, placeStep, type PlaceName, type Step } from "@/lib/refusals";

/** Pages come newest first; what a newer page says about a message or reply wins. */
export function repliesOf(pages: readonly ChatPage[] | undefined): ChatReply[] {
  const byId = new Map<string, ChatReply>();
  for (const page of pages ?? []) for (const r of page.replies) if (!byId.has(r.id)) byId.set(r.id, r);
  return [...byId.values()].sort((a, b) => Date.parse(a.started_at) - Date.parse(b.started_at));
}

export function deliveriesOf(pages: readonly ChatPage[] | undefined): Map<string, ChatDelivery> {
  const byId = new Map<string, ChatDelivery>();
  for (const page of pages ?? []) for (const d of page.deliveries) if (!byId.has(d.message_id)) byId.set(d.message_id, d);
  return byId;
}

/**
 * The text so far: what the page knew plus what was heard live. The two overlap, because
 * listening starts before the page is read; the overlap is shown once.
 */
export function joinDraft(draft: string, heard: string): string {
  for (let k = Math.min(draft.length, heard.length); k > 0; k--) if (draft.endsWith(heard.slice(0, k))) return draft + heard.slice(k);
  return draft + heard;
}

export interface Held {
  needs: ChatDelivery["needs"];
  cause: ChatHoldCause | null;
  reason: string | null;
}

/** Messages that go out only when the owner says so, summed up as the one thing to do first. */
export function heldOf(deliveries: ReadonlyMap<string, ChatDelivery>): Held | null {
  const held = [...deliveries.values()].filter((d) => d.state === "held");
  if (held.length === 0) return null;
  const first = held.find((d) => d.needs !== null) ?? held[held.length - 1]!;
  return { needs: first.needs, cause: first.cause ?? null, reason: first.reason };
}

/** The owner's messages nobody has read yet, by id: they can still be changed or removed. Only the newest page lists them. */
export function queuedOf(pages: readonly ChatPage[] | undefined): Map<string, ChatQueued> {
  return new Map((pages?.[0]?.queue ?? []).map((q) => [q.message_id, q]));
}

const CAUSES: ReadonlySet<string> = new Set<ChatHoldCause>([
  "emergency_stop",
  "paused",
  "company_stopped",
  "left",
  "suspended",
  "wakes_off",
  "busy",
  "company_limit",
  "budget",
  "usage_limit",
  "no_token_count",
  "no_model",
  "approval",
  "question",
  "allow",
  "sign_in",
  "install",
  "not_allowed",
  "stopped_by_you",
  "app_closed",
  "failed",
]);

/**
 * The plain-words text for why a message waits or is held. A code this screen does not know
 * yet, or none (messages from before codes were kept), gets a general text; the app's own
 * English reason is then shown beside it.
 */
export function causeKey(cause: string | null): { key: string; known: boolean } {
  return cause !== null && CAUSES.has(cause) ? { key: `chat.cause.${cause}`, known: true } : { key: "chat.cause.other", known: false };
}

const CAUSE_PLACES: Partial<Record<string, PlaceName>> = {
  paused: "employee",
  company_stopped: "teamMap",
  left: "people",
  wakes_off: "atOnce",
  busy: "employee",
  company_limit: "companyLimits",
  budget: "budgets",
  usage_limit: "aiAccounts",
  no_model: "aiAccounts",
  approval: "decide",
  question: "answer",
};

/** The button for what an answer waits for; null when nothing can be opened that helps. */
export function stepForCause(cause: string | null, employeeId: string): Step | null {
  if (cause === "emergency_stop") return RELEASE_STOP;
  const place = cause ? CAUSE_PLACES[cause] : undefined;
  return place ? placeStep(place, { employee: employeeId }) : null;
}

/** The answer still under way, writing or waiting, if there is one. */
export function underWay(replies: readonly ChatReply[]): ChatReply | null {
  return replies.findLast((r) => r.ended_at === null && (r.state === "working" || r.state === "waiting")) ?? null;
}

/** The newest answer, when it ended without a message and nothing was written since. */
export function endedSilently(messages: readonly ChatMessage[], replies: readonly ChatReply[]): ChatReply | null {
  const r = replies[replies.length - 1];
  if (!r || r.message_id !== null || r.ended_at === null || (r.state !== "stopped" && r.state !== "done")) return null;
  const last = messages[messages.length - 1];
  return last && Date.parse(last.created_at) > Date.parse(r.ended_at) ? null : r;
}

/** Runs that only wrote an answer say nothing the answer does not; the ones that used tools stay. */
export function withoutPlainAnswers(runs: readonly RunSummary[], replies: readonly ChatReply[]): RunSummary[] {
  const plain = new Set(replies.filter((r) => r.message_id !== null && r.tools.length === 0).map((r) => r.run_id));
  return runs.filter((r) => !plain.has(r.id));
}

/** Everything read, from memory or not, and everything written. Null when the program did not say. */
export function tokensOf(u: ChatReplyUsage): { read: number; wrote: number } | null {
  if (u.input_tokens === null || u.output_tokens === null) return null;
  return { read: u.input_tokens + (u.cache_read_tokens ?? 0) + (u.cache_write_tokens ?? 0), wrote: u.output_tokens };
}
