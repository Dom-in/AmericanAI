/** Applies theme and accent to the document. CSS does the rest through tokens. */
import { ACCENTS, type Accent, type Theme } from "@/lib/api";

export interface Appearance {
  theme: Theme;
  accent: Accent;
}

const CACHE_KEY = "aai.appearance";
const DEFAULT: Appearance = { theme: "dark", accent: "cobalt" };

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
