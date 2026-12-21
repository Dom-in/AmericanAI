/** Applies theme and accent to the document, and the per-computer comfort settings. CSS does the rest through tokens. */
import { useSyncExternalStore } from "react";
import { ACCENTS, type Accent, type Theme } from "@/lib/api";

export interface Appearance {
  theme: Theme;
  accent: Accent;
}

const CACHE_KEY = "aai.appearance";
const DEFAULT: Appearance = { theme: "dark", accent: "orange" };

export function resolveTheme(theme: Theme, systemPrefersDark: boolean): "dark" | "light" {
  if (theme === "system") return systemPrefersDark ? "dark" : "light";
  return theme;
}

/** Parse the cached appearance, tolerating anything that is not a valid value. */
export function parseAppearance(raw: string | null): Appearance {
  if (!raw) return DEFAULT;
  try {
    const value = JSON.parse(raw) as Partial<Appearance> | null;
    const theme = value?.theme;
    const accent = value?.accent;
    return {
      theme: theme === "dark" || theme === "light" || theme === "system" ? theme : DEFAULT.theme,
      accent: accent && (ACCENTS as readonly string[]).includes(accent) ? accent : DEFAULT.accent,
    };
  } catch {
    return DEFAULT;
  }
}

export function readCachedAppearance(): Appearance {
  try {
    return parseAppearance(window.localStorage.getItem(CACHE_KEY));
  } catch {
    return DEFAULT;
  }
}

export function applyAppearance({ theme, accent }: Appearance): void {
  const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  const root = document.documentElement;
  root.dataset.theme = resolveTheme(theme, dark);
  root.dataset.accent = accent;
  try {
    window.localStorage.setItem(CACHE_KEY, JSON.stringify({ theme, accent }));
  } catch {
    // The cache only avoids a flash at startup; losing it is harmless.
  }
}

// --- Comfort: contrast, text size, density and the send key ------------------------------------
// Per computer, like the interface size in display.ts: they depend on the screen and the person,
// so they live in local storage and apply before the first paint.

export const TEXT_SCALES = [90, 100, 112, 125] as const;
export type TextScale = (typeof TEXT_SCALES)[number];
/** "system" follows Windows (prefers-contrast: more); "more" is always on. */
export type ContrastChoice = "system" | "more";
export type Density = "comfortable" | "compact";
/** Which key sends a message in multi-line boxes; the other combination inserts a new line. */
export type SendKey = "enter" | "ctrl-enter";

export interface Comfort {
  contrast: ContrastChoice;
  textScale: TextScale;
  density: Density;
  sendKey: SendKey;
}

const COMFORT_KEY = "aai.comfort";
export const DEFAULT_COMFORT: Comfort = { contrast: "system", textScale: 100, density: "comfortable", sendKey: "enter" };

/** Parse stored comfort settings; anything unknown falls back to its default, field by field. */
export function parseComfort(raw: string | null): Comfort {
  if (!raw) return DEFAULT_COMFORT;
  try {
    const v = JSON.parse(raw) as Partial<Record<keyof Comfort, unknown>> | null;
    return {
      contrast: v?.contrast === "more" ? "more" : "system",
      textScale: (TEXT_SCALES as readonly unknown[]).includes(v?.textScale) ? (v?.textScale as TextScale) : DEFAULT_COMFORT.textScale,
      density: v?.density === "compact" ? "compact" : "comfortable",
      sendKey: v?.sendKey === "ctrl-enter" ? "ctrl-enter" : "enter",
    };
  } catch {
    return DEFAULT_COMFORT;
  }
}

/** Whether a key press in a multi-line box should send, for the chosen send key. Pure. */
export function isSendKeyEvent(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "isComposing">, sendKey: SendKey): boolean {
  if (e.key !== "Enter" || e.isComposing || e.altKey || e.shiftKey) return false;
  const ctrl = e.ctrlKey || e.metaKey;
  return sendKey === "enter" || ctrl; // Ctrl+Enter always sends
}

let comfort: Comfort = DEFAULT_COMFORT;
const comfortListeners = new Set<() => void>();
let contrastQuery: MediaQueryList | undefined;

function applyComfort(c: Comfort): void {
  const root = document.documentElement;
  const more = c.contrast === "more" || (contrastQuery?.matches ?? false);
  if (more) root.dataset.contrast = "more";
  else delete root.dataset.contrast;
  root.style.setProperty("--text-scale", String(c.textScale / 100));
  root.dataset.density = c.density;
}

/** Reads the stored comfort settings and applies them; call once before the first render. */
export function initComfort(): void {
  try {
    comfort = parseComfort(window.localStorage.getItem(COMFORT_KEY));
  } catch {
    comfort = DEFAULT_COMFORT;
  }
  if (!contrastQuery && typeof window.matchMedia === "function") {
    contrastQuery = window.matchMedia("(prefers-contrast: more)");
    contrastQuery.addEventListener("change", () => applyComfort(comfort));
  }
  applyComfort(comfort);
}

export function setComfort(patch: Partial<Comfort>): void {
  comfort = { ...comfort, ...patch };
  applyComfort(comfort);
  try {
    window.localStorage.setItem(COMFORT_KEY, JSON.stringify(comfort));
  } catch {
    // Not saved; it still applies until the window closes.
  }
  comfortListeners.forEach((l) => l());
}

/** The current comfort settings, re-rendering on change. */
export function useComfort(): Comfort {
  return useSyncExternalStore(
    (l) => {
      comfortListeners.add(l);
      return () => comfortListeners.delete(l);
    },
    () => comfort,
  );
}

/** The chosen send key, for message composers and note boxes (re-renders on change). */
export function useSendKey(): SendKey {
  return useComfort().sendKey;
}

/** The chosen send key outside React. */
export function getSendKey(): SendKey {
  return comfort.sendKey;
}
