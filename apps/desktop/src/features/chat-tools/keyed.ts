/**
 * Values by conversation that last as long as the window: the passage being answered, and which
 * conversations the owner has just marked unread. Unit tested in `keyed.test.ts`.
 */
import type { ChatQuote } from "@/lib/api-chat-tools";

export interface Keyed<T> {
  get: (key: string) => T | null;
  /** `null` removes the value. */
  set: (key: string, value: T | null) => void;
  subscribe: (listener: () => void) => () => void;
}

export function keyed<T>(): Keyed<T> {
  const values = new Map<string, T>();
  const listeners = new Set<() => void>();
  return {
    get: (key) => values.get(key) ?? null,
    set: (key, value) => {
      if (value === (values.get(key) ?? null)) return;
      if (value === null) values.delete(key);
      else values.set(key, value);
      listeners.forEach((l) => l());
    },
    subscribe: (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
  };
}

/** The passage each conversation's message box is answering. */
export const quotes = keyed<ChatQuote>();

/**
 * Conversations marked unread while they are open. The screen must not mark them read again just
 * because the messages are still in view; the hold ends when the owner leaves the conversation.
 */
export const heldUnread = keyed<true>();
