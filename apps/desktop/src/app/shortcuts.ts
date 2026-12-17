import { useEffect, useRef } from "react";

export interface Shortcut {
  /** e.g. "Ctrl+K", "Ctrl+Shift+E", "Ctrl+,". */
  combo: string;
  description: string;
  run: () => void;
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

/** Register global shortcuts for the lifetime of the calling component. */
export function useShortcuts(shortcuts: readonly Shortcut[]): void {
  const ref = useRef(shortcuts);
  ref.current = shortcuts;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const hit = ref.current.find((s) => matchesCombo(s.combo, e));
      if (!hit) return;
      e.preventDefault();
      hit.run();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** The shortcut list shown in Settings. Kept beside the hook so they cannot drift apart. */
export const SHORTCUT_HELP: readonly { combo: string; description: string }[] = [
  { combo: "Ctrl+K", description: "Open the command palette" },
  { combo: "Ctrl+N", description: "New conversation" },
  { combo: "Ctrl+B", description: "Collapse or expand the navigation" },
  { combo: "Ctrl+,", description: "Open Settings" },
  { combo: "Ctrl+Shift+E", description: "Engage the emergency stop" },
  { combo: "Enter", description: "Send the message (Shift+Enter for a new line)" },
  { combo: "Esc", description: "Stop the reply being generated, or close a dialog" },
];
