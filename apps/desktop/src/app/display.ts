/**
 * Display options kept on this computer: interface size and reduced motion.
 * They are per-machine (a screen and a person's needs), so they live in local storage,
 * not in the synced preferences, and apply before the first paint.
 */
import { useSyncExternalStore } from "react";

export const UI_SIZES = [90, 100, 110, 125, 150] as const;
export type UiSize = (typeof UI_SIZES)[number];
export type MotionChoice = "system" | "reduce";

export interface Display {
  size: UiSize;
  motion: MotionChoice;
}

const KEY = "aai.display";
export const DEFAULT_DISPLAY: Display = { size: 100, motion: "system" };

export function parseDisplay(raw: string | null): Display {
  if (!raw) return DEFAULT_DISPLAY;
  try {
    const v = JSON.parse(raw) as Partial<Display> | null;
    const size = (UI_SIZES as readonly number[]).includes(v?.size as number) ? (v?.size as UiSize) : DEFAULT_DISPLAY.size;
    const motion = v?.motion === "reduce" ? "reduce" : "system";
    return { size, motion };
  } catch {
    return DEFAULT_DISPLAY;
  }
}

let current: Display = DEFAULT_DISPLAY;
const listeners = new Set<() => void>();

function apply(display: Display): void {
  const root = document.documentElement;
  // CSS zoom scales the whole interface; .app divides its viewport height by the same factor.
  root.style.setProperty("--ui-zoom", String(display.size / 100));
  if (display.motion === "reduce") root.dataset.reduceMotion = "";
  else delete root.dataset.reduceMotion;
}

export function initDisplay(): void {
  try {
    current = parseDisplay(window.localStorage.getItem(KEY));
  } catch {
    current = DEFAULT_DISPLAY;
  }
  apply(current);
}

export function setDisplay(patch: Partial<Display>): void {
  current = { ...current, ...patch };
  apply(current);
  try {
    window.localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    // Not saved; it still applies for this session.
  }
  listeners.forEach((l) => l());
}

export function useDisplay(): Display {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
  );
}
