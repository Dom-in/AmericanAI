/** Minimal toast store (transient confirmations and errors). */
import { useSyncExternalStore } from "react";

export type ToastTone = "info" | "success" | "error";

export interface Toast {
  id: number;
  tone: ToastTone;
  title: string;
  detail?: string;
}

let toasts: Toast[] = [];
let nextId = 1;
const listeners = new Set<() => void>();

const emit = () => listeners.forEach((l) => l());

export function dismissToast(id: number): void {
  toasts = toasts.filter((t) => t.id !== id);
  emit();
}

export function toast(tone: ToastTone, title: string, detail?: string): void {
  const id = nextId++;
  toasts = [...toasts.slice(-3), { id, tone, title, detail }];
  emit();
  // Errors stay longer: they usually need reading.
  window.setTimeout(() => dismissToast(id), tone === "error" ? 9000 : 4500);
}

export function useToasts(): Toast[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => toasts,
  );
}
