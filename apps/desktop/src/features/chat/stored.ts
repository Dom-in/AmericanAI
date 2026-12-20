/**
 * Small view state kept in this window's local storage: open tabs, drafts, closed groups.
 * Nothing here is a record of work; the messages themselves live in the backend.
 */
import { useCallback, useSyncExternalStore } from "react";

const PREFIX = "aai.chat.";

export interface Stored<T> {
  get: () => T;
  set: (next: T | ((previous: T) => T)) => void;
  subscribe: (listener: () => void) => () => void;
}

/** A value under one storage key. `parse` rejects anything unreadable by returning null. */
export function stored<T>(key: string, fallback: T, parse: (raw: unknown) => T | null): Stored<T> {
  const listeners = new Set<() => void>();
  let value: T | undefined;
  const read = (): T => {
    try {
      const raw = window.localStorage.getItem(PREFIX + key);
      return raw === null ? fallback : (parse(JSON.parse(raw)) ?? fallback);
    } catch {
      return fallback; // Storage blocked or the text is not ours: start clean.
    }
  };
  const get = () => (value === undefined ? (value = read()) : value);
  return {
    get,
    set: (next) => {
      value = typeof next === "function" ? (next as (p: T) => T)(get()) : next;
      try {
        window.localStorage.setItem(PREFIX + key, JSON.stringify(value));
      } catch {
        // Not remembered; it still applies until the window closes.
      }
      listeners.forEach((l) => l());
    },
    subscribe: (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
  };
}

export function useStored<T>(store: Stored<T>): [T, Stored<T>["set"]] {
  return [useSyncExternalStore(store.subscribe, store.get, store.get), store.set];
}

const strings = (raw: unknown): string[] | null => (Array.isArray(raw) && raw.every((x) => typeof x === "string") ? raw : null);
const textMap = (raw: unknown): Record<string, string> | null =>
  typeof raw === "object" && raw !== null && !Array.isArray(raw) && Object.values(raw).every((x) => typeof x === "string") ? (raw as Record<string, string>) : null;

/** Group keys the owner folded shut. */
export const closedGroups = stored<string[]>("closed-groups", [], strings);
/** Employee ids of the open conversations, left to right. */
export const openTabs = stored<string[]>("tabs", [], strings);
/** Unsent text by employee id. */
export const drafts = stored<Record<string, string>>("drafts", {}, textMap);
export const peopleHidden = stored<boolean>("people-hidden", false, (x) => (typeof x === "boolean" ? x : null));

export function withDraft(all: Record<string, string>, employeeId: string, text: string): Record<string, string> {
  const { [employeeId]: _old, ...rest } = all;
  return text === "" ? rest : { ...rest, [employeeId]: text };
}

/** The draft of one conversation, kept while the owner looks at another one. */
export function useDraft(employeeId: string): [string, (text: string) => void] {
  const [all, set] = useStored(drafts);
  return [all[employeeId] ?? "", useCallback((text: string) => set((d) => withDraft(d, employeeId, text)), [set, employeeId])];
}

/**
 * Earlier versions kept messages for busy employees in this window. Their text goes back
 * into that employee's message box, unsent, once; the app now keeps waiting messages itself.
 */
export function keepOldFollowUps(): void {
  const key = `${PREFIX}follow-ups`;
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === null) return;
    const old: unknown = JSON.parse(raw);
    const texts = new Map<string, string[]>();
    if (Array.isArray(old))
      for (const f of old as { employeeId?: unknown; text?: unknown }[])
        if (f && typeof f.employeeId === "string" && typeof f.text === "string" && f.text.trim() !== "") texts.set(f.employeeId, [...(texts.get(f.employeeId) ?? []), f.text]);
    drafts.set((all) => {
      let next = all;
      for (const [id, list] of texts) next = withDraft(next, id, [next[id] ?? "", ...list].filter(Boolean).join("\n\n"));
      return next;
    });
    window.localStorage.removeItem(key);
  } catch {
    // Storage blocked or not readable: left as it is, nothing is sent.
  }
}

export const MAX_TABS = 8;

/** Opens a tab at the end; the oldest one makes room when there are too many. */
export function withTab(tabs: readonly string[], id: string): string[] {
  return tabs.includes(id) ? [...tabs] : [...tabs, id].slice(-MAX_TABS);
}

/** Closes a tab and says which one to show next when it was the open one. */
export function withoutTab(tabs: readonly string[], id: string): { tabs: string[]; next: string | null } {
  const i = tabs.indexOf(id);
  const rest = tabs.filter((x) => x !== id);
  return { tabs: rest, next: rest[Math.min(Math.max(i, 0), rest.length - 1)] ?? null };
}
