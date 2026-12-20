/**
 * The conversation's logic: one ordered list out of the loaded pages, with time
 * separators, the "new" line and bubbles joined by author. No JSX; unit tested in
 * `thread.test.ts`.
 */
import type { ChatMessage, ChatPage } from "@/lib/api-chat";
import { formatClock } from "@/lib/format";
import { formatDate, formatRelativeDay, t } from "@/lib/i18n";
import { daysBetween } from "./people";

/** A pause this long starts a new time separator. */
const QUIET_GAP_MS = 60 * 60_000;
/** Messages by one author closer than this read as one turn. */
const JOIN_GAP_MS = 5 * 60_000;

export type ThreadItem =
  | { type: "time"; key: string; at: string }
  | { type: "new"; key: string }
  | { type: "message"; key: string; message: ChatMessage; first: boolean; last: boolean };

/** Pages come newest first, each oldest first; overlapping pages are merged by id. */
export function messagesOf(pages: readonly ChatPage[] | undefined): ChatMessage[] {
  const byId = new Map<string, ChatMessage>();
  for (const page of pages ?? []) for (const m of page.messages) if (!byId.has(m.id)) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.seq - b.seq);
}

export const authorKey = (m: Pick<ChatMessage, "author">): string => (m.author.type === "employee" ? m.author.id : m.author.type);

const ms = (iso: string) => Date.parse(iso);

export function startsNewTime(previous: string | null, at: string): boolean {
  if (previous === null) return true;
  return ms(at) - ms(previous) >= QUIET_GAP_MS || daysBetween(new Date(previous), new Date(at)) > 0;
}

/** Nothing in the conversation had been read. */
export const READ_NOTHING = "";

/**
 * What the thread shows, top to bottom. `readUpTo` is the last message the owner had read
 * when the conversation was opened (null: nothing is new): the "new" line goes before the first employee message after it.
 */
export function threadItems(messages: readonly ChatMessage[], readUpTo: string | null): ThreadItem[] {
  const out: ThreadItem[] = [];
  const readSeq = readUpTo === null ? null : readUpTo === READ_NOTHING ? -Infinity : (messages.find((m) => m.id === readUpTo)?.seq ?? null);
  let marked = readSeq === null;
  messages.forEach((m, i) => {
    const prev = messages[i - 1];
    const next = messages[i + 1];
    const time = startsNewTime(prev?.created_at ?? null, m.created_at);
    const isNew = !marked && readSeq !== null && m.seq > readSeq && m.author.type !== "owner";
    if (time) out.push({ type: "time", key: `time:${m.id}`, at: m.created_at });
    if (isNew) {
      marked = true;
      out.push({ type: "new", key: "new" });
    }
    const joins = (a: ChatMessage | undefined, b: ChatMessage | undefined) =>
      a !== undefined && b !== undefined && a.kind === b.kind && authorKey(a) === authorKey(b) && ms(b.created_at) - ms(a.created_at) < JOIN_GAP_MS && !startsNewTime(a.created_at, b.created_at);
    out.push({ type: "message", key: m.id, message: m, first: isNew || !joins(prev, m), last: !joins(m, next) });
  });
  return out;
}

/** "Today 14:38", "Yesterday 09:12", "Monday 10:05", "3 May 10:05". */
export function timeLabel(iso: string, now: Date = new Date()): string {
  const then = new Date(iso);
  const days = daysBetween(then, now);
  const clock = formatClock(iso);
  if (days <= 0) return t("chat.dayTime", { day: formatRelativeDay(0), time: clock });
  if (days === 1) return t("chat.dayTime", { day: formatRelativeDay(1), time: clock });
  const day = days < 7 ? formatDate(then, { weekday: "long" }) : formatDate(then, then.getFullYear() === now.getFullYear() ? { day: "numeric", month: "long" } : { dateStyle: "long" });
  return t("chat.dayTime", { day: day.charAt(0).toLocaleUpperCase() + day.slice(1), time: clock });
}

/** The newest message someone else wrote: what reading to the end marks as read. */
export function lastIncoming(messages: readonly ChatMessage[]): ChatMessage | null {
  return messages.findLast((m) => m.author.type !== "owner") ?? null;
}
