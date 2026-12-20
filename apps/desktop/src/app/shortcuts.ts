import { useEffect, useRef } from "react";
import { localizeFields } from "@/lib/i18n";

export interface Shortcut {
  /** e.g. "Ctrl+K", "Ctrl+Shift+E", "Ctrl+,". */
  combo: string;
  description: string;
  run: () => void;
  /** Also fires while a modal dialog is open. Only the emergency stop should. */
  inDialogs?: boolean;
}

interface ParsedCombo {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  key: string;
}

export function parseCombo(combo: string): ParsedCombo {
  const parts = combo.split("+").map((p) => p.trim().toLowerCase());
  const key = parts[parts.length - 1] ?? "";
  return { ctrl: parts.includes("ctrl"), shift: parts.includes("shift"), alt: parts.includes("alt"), key };
}

export function matchesCombo(combo: string, e: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "key">): boolean {
  const c = parseCombo(combo);
  return (e.ctrlKey || e.metaKey) === c.ctrl && e.shiftKey === c.shift && e.altKey === c.alt && e.key.toLowerCase() === c.key;
}

/**
 * The shortcut a key press triggers, if any. While a modal dialog is open, global shortcuts
 * are off (they would act on the page behind it), except those marked `inDialogs`.
 */
export function shortcutFor<S extends Shortcut>(shortcuts: readonly S[], e: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "key">, dialogOpen: boolean): S | undefined {
  const hit = shortcuts.find((s) => matchesCombo(s.combo, e));
  if (!hit || (dialogOpen && !hit.inDialogs)) return undefined;
  return hit;
}

/** True when the key press is typing into a field, where a plain key must stay a character. */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest("input, textarea, select, [contenteditable=''], [contenteditable='true']")) return true;
  return false;
}

/** Register global shortcuts for the lifetime of the calling component. */
export function useShortcuts(shortcuts: readonly Shortcut[]): void {
  const ref = useRef(shortcuts);
  ref.current = shortcuts;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const hit = shortcutFor(ref.current, e, document.querySelector("dialog[open]") !== null);
      if (!hit) return;
      // Combinations without Ctrl or Alt ("?") are characters while typing in a field.
      const plain = !parseCombo(hit.combo).ctrl && !parseCombo(hit.combo).alt;
      if (plain && isTypingTarget(e.target)) return;
      e.preventDefault();
      hit.run();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

// --- Go-to chords: G, then a letter -------------------------------------------------------------

export interface Chord {
  /** The second key, after G. */
  key: string;
  path: string;
  description: string;
}

/** G then a letter moves to an area, from anywhere outside a text field or dialog. */
export const CHORDS: readonly Chord[] = [
  { key: "h", path: "/home", description: "Go to Home" },
  { key: "i", path: "/reviews", description: "Go to: Approvals (what waits for you)" },
  { key: "t", path: "/tasks", description: "Go to Tasks" },
  { key: "r", path: "/agents", description: "Go to: Who is working" },
  { key: "a", path: "/activity", description: "Go to Activity" },
  { key: "s", path: "/settings", description: "Go to Settings" },
];
for (const c of CHORDS) localizeFields(c, `app.chord.${c.key}`, ["description"]);

/** How long after G the second key still counts. */
export const CHORD_WINDOW_MS = 1500;

/**
 * One step of the chord state machine. Pure: returns the chord to run (if any) and the new
 * pending time (when G was pressed, or null).
 */
export function chordStep(pendingSince: number | null, key: string, now: number, chords: readonly Chord[] = CHORDS): { run: Chord | null; pendingSince: number | null } {
  const k = key.toLowerCase();
  if (pendingSince !== null && now - pendingSince <= CHORD_WINDOW_MS) {
    const hit = chords.find((c) => c.key === k) ?? null;
    if (hit) return { run: hit, pendingSince: null };
  }
  return { run: null, pendingSince: k === "g" ? now : null };
}

/** Listen for G-chords for the lifetime of the calling component. */
export function useChords(go: (path: string) => void): void {
  const ref = useRef(go);
  ref.current = go;
  useEffect(() => {
    let pending: number | null = null;
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.repeat || e.key.length !== 1) return;
      if (isTypingTarget(e.target) || document.querySelector("dialog[open]")) {
        pending = null;
        return;
      }
      const step = chordStep(pending, e.key, Date.now());
      pending = step.pendingSince;
      if (step.run) {
        e.preventDefault();
        ref.current(step.run.path);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/**
 * Every global shortcut, as shown in the shortcut sheet and Settings. AppShell registers the same
 * combinations (a test reads AppShell to keep them in step). "?" is registered as Shift+?.
 */
export const SHORTCUT_HELP: readonly { combo: string; description: string }[] = [
  { combo: "Ctrl+K", description: "Open the command palette" },
  { combo: "Ctrl+/", description: "Show keyboard shortcuts" },
  { combo: "?", description: "Show keyboard shortcuts (outside text fields)" },
  { combo: "Ctrl+N", description: "New conversation" },
  { combo: "Ctrl+B", description: "Collapse or expand the navigation" },
  { combo: "Ctrl+,", description: "Open Settings" },
  { combo: "Ctrl+Shift+E", description: "Engage the emergency stop" },
  { combo: "Enter", description: "Send the message (Shift+Enter for a new line)" },
  { combo: "Esc", description: "Stop the reply being generated, or close a dialog" },
];
for (const s of SHORTCUT_HELP) localizeFields(s, `app.shortcut.${s.combo}`, ["description"]);

/** The message-sending line, for the chosen send key (see appearance.ts). */
export const SEND_CTRL_ENTER_HELP = { combo: "Ctrl+Enter", description: "Send the message (Enter for a new line)" };
localizeFields(SEND_CTRL_ENTER_HELP, "app.shortcut.Ctrl+Enter", ["description"]);
