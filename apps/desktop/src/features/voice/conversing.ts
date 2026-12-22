/** Which conversation is held by voice, in the whole window: at most one. */
import { useSyncExternalStore } from "react";

let open: string | null = null;
const listeners = new Set<() => void>();
function set(next: string | null): void {
  if (open === next) return;
  open = next;
  listeners.forEach((l) => l());
}
function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const conversing = {
  open: (conversationId: string) => set(conversationId),
  /** Only if it is this one's. */
  close: (conversationId: string) => {
    if (open === conversationId) set(null);
  },
};
export const useAnyConversing = (): boolean =>
  useSyncExternalStore(
    subscribe,
    () => open !== null,
    () => false,
  );
export const useConversing = (conversationId: string): boolean =>
  useSyncExternalStore(
    subscribe,
    () => open === conversationId,
    () => false,
  );
