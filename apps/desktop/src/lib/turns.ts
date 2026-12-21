/**
 * In-flight chat turns.
 *
 * Streaming text lives outside React Query (it changes many times a second)
 * and outside any component (a reply keeps streaming while the user visits
 * another screen). Persisted messages are written into the thread query cache
 * as the backend reports them.
 */
import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { api, toAppError, type AppError, type ConversationThread, type TurnEvent } from "./api";
import type { DraftFile } from "./attachments";
import { queryKeys } from "./events";

export interface ActiveTurn {
  requestId: string;
  conversationId: string;
  /** Text streamed so far. */
  text: string;
  startedAt: number;
  accountName: string;
  modelId: string;
  /** The user's text, shown until the backend confirms it was stored. */
  pendingUserText: string | null;
  stopping: boolean;
}

/** A turn that could not start (never reached a provider). */
export interface TurnStartFailure {
  conversationId: string;
  error: AppError;
  /** The text the user tried to send, so it is not lost. */
  text: string | null;
  /** The files that were to go with it; they are still stored, unsent. */
  files: readonly DraftFile[];
}

let turns: ReadonlyMap<string, ActiveTurn> = new Map();
let startFailures: ReadonlyMap<string, TurnStartFailure> = new Map();
const listeners = new Set<() => void>();
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};
const emit = () => listeners.forEach((l) => l());

function setTurn(conversationId: string, turn: ActiveTurn | null): void {
  const next = new Map(turns);
  if (turn) next.set(conversationId, turn);
  else next.delete(conversationId);
  turns = next;
  emit();
}

function setStartFailure(conversationId: string, failure: TurnStartFailure | null): void {
  const next = new Map(startFailures);
  if (failure) next.set(conversationId, failure);
  else next.delete(conversationId);
  startFailures = next;
  emit();
}

/**
 * Deltas arrive far faster than the screen refreshes. They are collected here
 * and committed once per frame (or on a timer while the window is hidden,
 * when frames do not run).
 */
const pendingText = new Map<string, string>();
let flushScheduled = false;

function flushDeltas(): void {
  flushScheduled = false;
  if (pendingText.size === 0) return;
  const next = new Map(turns);
  for (const [conversationId, text] of pendingText) {
    const turn = next.get(conversationId);
    if (turn) next.set(conversationId, { ...turn, text: turn.text + text });
  }
  pendingText.clear();
  turns = next;
  emit();
}

function queueDelta(conversationId: string, text: string): void {
  pendingText.set(conversationId, (pendingText.get(conversationId) ?? "") + text);
  if (flushScheduled) return;
  flushScheduled = true;
  if (typeof requestAnimationFrame === "function" && typeof document !== "undefined" && !document.hidden) requestAnimationFrame(flushDeltas);
  else setTimeout(flushDeltas, 100);
}

export const useActiveTurn = (conversationId: string | undefined): ActiveTurn | undefined =>
  useSyncExternalStore(subscribe, () => (conversationId ? turns.get(conversationId) : undefined));

export const useActiveTurnCount = (): number => useSyncExternalStore(subscribe, () => turns.size);

export const useTurnStartFailure = (conversationId: string | undefined): TurnStartFailure | undefined =>
  useSyncExternalStore(subscribe, () => (conversationId ? startFailures.get(conversationId) : undefined));

export const clearTurnStartFailure = (conversationId: string) => setStartFailure(conversationId, null);

/** Apply one backend turn event to the thread cache. Exported for tests. */
export function applyTurnEvent(thread: ConversationThread | undefined, event: TurnEvent): ConversationThread | undefined {
  if (!thread) return thread;
  switch (event.type) {
    case "started": {
      // The backend trims failed or stopped replies before regenerating; mirror that.
      const lastUser = thread.messages.map((m) => m.role).lastIndexOf("user");
      const kept = event.user_message ? thread.messages : thread.messages.slice(0, lastUser + 1);
      return { conversation: event.conversation, messages: event.user_message ? [...kept, event.user_message] : kept };
    }
    case "completed":
    case "failed":
    case "cancelled":
      if (thread.messages.some((m) => m.id === event.message.id)) return thread;
      return {
        conversation: { ...thread.conversation, message_count: thread.messages.length + 1, updated_at: event.message.created_at },
        messages: [...thread.messages, event.message],
      };
    case "delta":
      return thread;
  }
}

export interface StartTurnInput {
  conversationId: string;
  /** New message text, or `null` to regenerate the last reply. */
  text: string | null;
  accountId: string;
  accountName: string;
  modelId: string;
  files?: readonly DraftFile[];
  /** The owner was shown that files already in the chat go to this account for the first time. */
  olderFilesOk?: boolean;
}

/** Start a turn and stream it into the store. Resolves when the turn has ended. */
export async function startTurn(client: QueryClient, input: StartTurnInput): Promise<void> {
  const { conversationId, files = [] } = input;
  if (turns.has(conversationId)) return;
  const requestId = crypto.randomUUID();
  const threadKey = queryKeys.conversationThread(conversationId);
  setStartFailure(conversationId, null);
  setTurn(conversationId, {
    requestId,
    conversationId,
    text: "",
    startedAt: Date.now(),
    accountName: input.accountName,
    modelId: input.modelId,
    pendingUserText: input.text,
    stopping: false,
  });

  const onEvent = (event: TurnEvent) => {
    if (event.type === "delta") {
      queueDelta(conversationId, event.text);
      return;
    }
    // Anything else ends or changes the turn: commit text still waiting for a frame first.
    flushDeltas();
    const current = turns.get(conversationId);
    client.setQueryData<ConversationThread>(threadKey, (thread) => applyTurnEvent(thread, event));
    if (event.type === "started") {
      if (files.length > 0) void client.invalidateQueries({ queryKey: ["attachments", "conversation", conversationId] });
      if (current) setTurn(conversationId, { ...current, pendingUserText: null });
    } else {
      setTurn(conversationId, null);
    }
  };

  try {
    await api.chatSend(
      { request_id: requestId, conversation_id: conversationId, text: input.text, account_id: input.accountId, model_id: input.modelId, attachments: files.flatMap((f) => (f.attachment ? [f.attachment.id] : [])), older_files_ok: input.olderFilesOk ?? false },
      onEvent,
    );
  } catch (e) {
    setStartFailure(conversationId, { conversationId, error: toAppError(e), text: input.text, files });
  } finally {
    setTurn(conversationId, null);
    // Reconcile with what was actually stored, and refresh list order and titles.
    void client.invalidateQueries({ queryKey: threadKey });
    void client.invalidateQueries({ queryKey: queryKeys.conversationList });
    void client.invalidateQueries({ queryKey: ["attachments"], predicate: (q) => q.queryKey[1] !== "content" });
  }
}

/** Ask the backend to stop the reply being generated for a conversation. */
export async function stopTurn(conversationId: string): Promise<void> {
  const turn = turns.get(conversationId);
  if (!turn || turn.stopping) return;
  setTurn(conversationId, { ...turn, stopping: true });
  try {
    await api.chatCancel(turn.requestId);
  } catch {
    const current = turns.get(conversationId);
    if (current) setTurn(conversationId, { ...current, stopping: false });
  }
}
