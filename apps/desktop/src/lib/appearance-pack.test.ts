/** Appearance pack: comfort settings, the send key, go-to chords and the shortcut sheet. */
import { describe, expect, it } from "vitest";
import { DEFAULT_COMFORT, isSendKeyEvent, parseComfort } from "@/app/appearance";
import { shortcutSections } from "@/app/ShortcutSheet";
import { CHORDS, CHORD_WINDOW_MS, SHORTCUT_HELP, chordStep } from "@/app/shortcuts";
import shellSource from "@/app/AppShell.tsx?raw";

describe("parseComfort", () => {
  it("falls back to the defaults for nothing or nonsense", () => {
    expect(parseComfort(null)).toEqual(DEFAULT_COMFORT);
    expect(parseComfort("not json")).toEqual(DEFAULT_COMFORT);
    expect(parseComfort('{"contrast":"max","textScale":300,"density":"tiny","sendKey":"space"}')).toEqual(DEFAULT_COMFORT);
  });

  it("keeps each valid field on its own", () => {
    expect(parseComfort('{"contrast":"more","textScale":125,"density":"compact","sendKey":"ctrl-enter"}')).toEqual({ contrast: "more", textScale: 125, density: "compact", sendKey: "ctrl-enter" });
    expect(parseComfort('{"textScale":112}')).toEqual({ ...DEFAULT_COMFORT, textScale: 112 });
  });
});

describe("send key", () => {
  const key = (over: Partial<KeyboardEvent>) => ({ key: "Enter", ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, isComposing: false, ...over });

  it("Enter sends and Shift+Enter is a new line by default", () => {
    expect(isSendKeyEvent(key({}), "enter")).toBe(true);
    expect(isSendKeyEvent(key({ shiftKey: true }), "enter")).toBe(false);
    expect(isSendKeyEvent(key({ ctrlKey: true }), "enter")).toBe(false);
  });

  it("with Ctrl+Enter chosen, plain Enter is a new line", () => {
    expect(isSendKeyEvent(key({}), "ctrl-enter")).toBe(false);
    expect(isSendKeyEvent(key({ ctrlKey: true }), "ctrl-enter")).toBe(true);
  });

  it("never sends while an input method is composing", () => {
    expect(isSendKeyEvent(key({ isComposing: true }), "enter")).toBe(false);
  });
});

describe("go-to chords", () => {
  it("runs G then a letter inside the window", () => {
    const first = chordStep(null, "g", 1000);
    expect(first).toEqual({ run: null, pendingSince: 1000 });
    expect(chordStep(first.pendingSince, "i", 1400).run?.path).toBe("/reviews");
  });

  it("ignores a late second key and a lone letter", () => {
    expect(chordStep(1000, "t", 1000 + CHORD_WINDOW_MS + 1).run).toBeNull();
    expect(chordStep(null, "t", 1000).run).toBeNull();
  });

  it("has one chord per letter, none on g", () => {
    const keys = CHORDS.map((c) => c.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(keys).not.toContain("g");
  });
});

describe("shortcut sheet", () => {
  const labels = { general: "Everywhere", goTo: "Go to" };

  it("lists every combination AppShell registers", () => {
    const registered = [...shellSource.matchAll(/combo: "([^"]+)"/g)].map((m) => m[1]!.replace("Shift+?", "?"));
    const listed = new Set(SHORTCUT_HELP.map((s) => s.combo));
    expect(registered.length).toBeGreaterThanOrEqual(6);
    for (const combo of registered) expect(listed.has(combo), combo).toBe(true);
  });

  it("shows the chosen send key", () => {
    const rows = (sendKey: "enter" | "ctrl-enter") => shortcutSections(sendKey, "", labels)[0]!.rows.map((r) => r.keys[0]);
    expect(rows("enter")).toContain("Enter");
    expect(rows("ctrl-enter")).toContain("Ctrl+Enter");
    expect(rows("ctrl-enter")).not.toContain("Enter");
  });

  it("filters by description or key, and drops empty sections", () => {
    const sections = shortcutSections("enter", "emergency", labels);
    expect(sections).toHaveLength(1);
    expect(sections[0]!.rows[0]!.keys).toEqual(["Ctrl+Shift+E"]);
    expect(shortcutSections("enter", "G R", labels)[0]!.title).toBe("Go to");
    expect(shortcutSections("enter", "zzz", labels)).toEqual([]);
  });
});
