/**
 * What became of the owner's messages and how the answers to them stand, for the thread.
 * All of it is recorded by the backend (`ChatPage.deliveries` and `.replies`); nothing is
 * guessed from what an employee wrote. No JSX; unit tested in `replies.test.ts`.
 */
import type { ChatDelivery, ChatMessage, ChatPage, ChatReply, ChatReplyUsage } from "@/lib/api-chat";
import type { RunSummary } from "@/lib/api";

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
  reason: string | null;
}

/** Messages that go out only when the owner says so, summed up as the one thing to do first. */
export function heldOf(deliveries: ReadonlyMap<string, ChatDelivery>): Held | null {
  const held = [...deliveries.values()].filter((d) => d.state === "held");
  if (held.length === 0) return null;
  const first = held.find((d) => d.needs !== null) ?? held[held.length - 1]!;
  return { needs: first.needs, reason: first.reason };
}

/** On its way but not read: said under the last message, when that is the owner's. */
export function onItsWay(messages: readonly ChatMessage[], deliveries: ReadonlyMap<string, ChatDelivery>): ChatDelivery | null {
  const last = messages[messages.length - 1];
  if (last?.author.type !== "owner") return null;
  const d = deliveries.get(last.id);
  return d && (d.state === "waiting" || d.state === "next_step") ? d : null;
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
