/** Minimal toast store (transient confirmations and errors). */
import { useSyncExternalStore } from "react";

export type ToastTone = "info" | "success" | "error";

export interface Toast {
  id: number;
  tone: ToastTone;
  title: string;
  detail?: string;
  /** What a command was refused with: its reason, Details and button come from it. */
  error?: unknown;
}

/**
 * How long a toast stays, in ms; `null` means until dismissed. Errors carry details
 * that need reading (WCAG 2.2.1), so they never time out.
 */
export function toastLifetime(tone: ToastTone): number | null {
  return tone === "error" ? null : 6000;
}

interface Timer {
  remaining: number;
  startedAt: number;
  handle: ReturnType<typeof setTimeout> | undefined;
}

let toasts: Toast[] = [];
let nextId = 1;
let paused = false;
const timers = new Map<number, Timer>();
const listeners = new Set<() => void>();

const emit = () => listeners.forEach((l) => l());

function startTimer(id: number, timer: Timer): void {
  timer.startedAt = Date.now();
  timer.handle = setTimeout(() => dismissToast(id), timer.remaining);
}

export function dismissToast(id: number): void {
  const timer = timers.get(id);
  if (timer?.handle) clearTimeout(timer.handle);
  timers.delete(id);
  toasts = toasts.filter((t) => t.id !== id);
  emit();
}

/**
 * Shows a toast; returns its id, for `dismissToast` when what it says stops being true.
 * Give a failure itself, not its message: the toast then says why in the owner's language and
 * brings the button that helps.
 */
export function toast(tone: ToastTone, title: string, about?: string | Error): number {
  const detail = about instanceof Error ? about.message : about;
  const error = about instanceof Error ? about : undefined;
  const id = nextId++;
  const kept = toasts.slice(-3);
  for (const dropped of toasts.slice(0, -3)) {
    const timer = timers.get(dropped.id);
    if (timer?.handle) clearTimeout(timer.handle);
    timers.delete(dropped.id);
  }
  toasts = [...kept, { id, tone, title, detail, error }];
  const lifetime = toastLifetime(tone);
  if (lifetime != null) {
    const timer: Timer = { remaining: lifetime, startedAt: Date.now(), handle: undefined };
    timers.set(id, timer);
    if (!paused) startTimer(id, timer);
  }
  emit();
  return id;
}

/** Stops every countdown while the pointer or keyboard focus is on the toasts. */
export function pauseToasts(): void {
  if (paused) return;
  paused = true;
  const now = Date.now();
  for (const timer of timers.values()) {
    if (!timer.handle) continue;
    clearTimeout(timer.handle);
    timer.handle = undefined;
    timer.remaining = Math.max(0, timer.remaining - (now - timer.startedAt));
  }
}

/** Resumes the countdowns; each toast keeps the time it had left, with at least 2 s more. */
export function resumeToasts(): void {
  if (!paused) return;
  paused = false;
  for (const [id, timer] of timers) {
    timer.remaining = Math.max(timer.remaining, 2000);
    startTimer(id, timer);
  }
}

export function useToasts(): Toast[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => toasts,
    () => toasts,
  );
}

/** For tests: the current toasts. */
export function currentToasts(): readonly Toast[] {
  return toasts;
}
