/**
 * Follow-ups the owner wrote while an employee was busy. They wait in this window and are
 * posted, in order, once the employee is free. Until then they can be edited or removed:
 * nothing has been sent yet, and the list says so.
 */
import { QueryObserver, type QueryClient } from "@tanstack/react-query";
import { chatApi, type ChatList, type ChatPresence } from "@/lib/api-chat";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { queryKeys } from "@/lib/events";
import { postMessage } from "./data";
import { peopleOf } from "./people";
import { stored } from "./stored";

export interface FollowUp {
  id: string;
  employeeId: string;
  text: string;
  /** The passage it answers. */
  quote?: ChatQuote | null;
  /**
   * Not sent by itself: it was left over from an earlier session or sending it failed.
   * The owner sends, edits or removes it.
   */
  held: boolean;
  error: string | null;
}

function quoteIn(x: Partial<ChatQuote> | null | undefined): ChatQuote | null {
  return x && typeof x.message_id === "string" && typeof x.text === "string" ? { message_id: x.message_id, text: x.text } : null;
}

function parse(raw: unknown): FollowUp[] | null {
  if (!Array.isArray(raw)) return null;
  const ok = raw.every((x: Partial<FollowUp> | null) => x && typeof x.id === "string" && typeof x.employeeId === "string" && typeof x.text === "string");
  // Whoever wrote these has closed the app since: do not surprise them by sending now.
  return ok ? (raw as FollowUp[]).map((x) => ({ id: x.id, employeeId: x.employeeId, text: x.text, quote: quoteIn(x.quote), held: true, error: null })) : null;
}

export const followUps = stored<FollowUp[]>("follow-ups", [], parse);

let sequence = 0;
export function newFollowUp(employeeId: string, text: string, quote: ChatQuote | null = null): FollowUp {
  return { id: `${Date.now().toString(36)}-${++sequence}`, employeeId, text, quote, held: false, error: null };
}

export const addFollowUp = (f: FollowUp) => followUps.set((q) => [...q, f]);
export const removeFollowUp = (id: string) => followUps.set((q) => q.filter((f) => f.id !== id));

/** Follow-ups that may go out now: their employee is free and nobody held them back. */
export function readyToSend(queue: readonly FollowUp[], presenceOf: (employeeId: string) => ChatPresence | null, stopped: boolean): FollowUp[] {
  if (stopped) return [];
  const blocked = new Set<string>();
  return queue.filter((f) => {
    // Order matters: one held message keeps the later ones behind it.
    if (f.held) blocked.add(f.employeeId);
    return !blocked.has(f.employeeId) && presenceOf(f.employeeId) === "idle";
  });
}

/** Sends one follow-up and takes it off the list; a failure keeps it there, marked. */
export async function sendFollowUp(client: QueryClient, f: FollowUp): Promise<boolean> {
  if (sending.has(f.id)) return false;
  sending.add(f.id);
  try {
    await postMessage(f.employeeId, f.text, f.quote ?? null);
    removeFollowUp(f.id);
    void client.invalidateQueries({ queryKey: queryKeys.teamChat });
    return true;
  } catch (e) {
    const error = e instanceof Error ? e.message : String(e);
    followUps.set((q) => q.map((x) => (x.id === f.id ? { ...x, held: true, error } : x)));
    return false;
  } finally {
    sending.delete(f.id);
  }
}
const sending = new Set<string>();

let running: QueryClient | null = null;
/**
 * Watches who is busy while follow-ups wait, also when the owner is on another screen.
 * Safe to call more than once; stays for the life of the window.
 */
export function watchFollowUps(client: QueryClient, isStopped: () => boolean): void {
  if (running === client) return;
  running = client;
  const observer = new QueryObserver<ChatList>(client, { queryKey: queryKeys.teamChatList, queryFn: chatApi.list });
  let off: (() => void) | null = null;
  let busy = false;

  const flush = async () => {
    if (busy) return;
    const list = observer.getCurrentResult().data;
    if (!list) return;
    const presence = new Map(peopleOf(list).map((p) => [p.employee_id, p.activity.presence]));
    const ready = readyToSend(followUps.get(), (id) => presence.get(id) ?? null, isStopped());
    if (ready.length === 0) return;
    busy = true;
    const failed = new Set<string>();
    for (const f of ready) {
      // The owner may have removed or edited it while an earlier one was being sent.
      const now = followUps.get().find((x) => x.id === f.id);
      if (now && !now.held && !failed.has(now.employeeId) && !(await sendFollowUp(client, now))) failed.add(now.employeeId);
    }
    busy = false;
  };
  const sync = () => {
    const waiting = followUps.get().some((f) => !f.held);
    if (waiting && !off) {
      off = observer.subscribe(() => void flush());
      // They may have become free just before this was added.
      void flush();
    }
    if (!waiting && off) {
      off();
      off = null;
    }
  };
  followUps.subscribe(sync);
  sync();
}
