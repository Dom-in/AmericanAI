/**
 * The shortcut sheet lists only keys the app really handles, and every key it handles: global
 * shortcuts against AppShell's registrations, screen shortcuts against their own key handlers.
 */
import { describe, expect, it } from "vitest";
import { TEXT_SCALES } from "@/app/appearance";
import { comboKeys } from "@/components/ui";
import { shortcutSections } from "@/app/ShortcutSheet";
import { CHORDS, PLACE_SHORTCUTS, SHORTCUT_HELP, SHORTCUT_PLACES, eventKeyOf, parseCombo } from "@/app/shortcuts";
import shellSource from "@/app/AppShell.tsx?raw";
import { t } from "./i18n";

const sources = import.meta.glob<string>("../**/*.tsx", { query: "?raw", import: "default", eager: true });
const source = (path: string) => sources[`../${path}`];
const labels = { general: "Everywhere", goTo: "Go to" };

describe("global shortcuts", () => {
  const registered = new Set([...shellSource.matchAll(/combo: "([^"]+)"/g)].map((m) => m[1]!.replace("Shift+?", "?")));

  it("lists nothing AppShell does not register, apart from the message box and dialog keys", () => {
    // Enter sends (appearance.ts isSendKeyEvent, used by both message boxes); Esc closes a native <dialog>.
    const elsewhere = new Set(["Enter", "Esc"]);
    for (const s of SHORTCUT_HELP) if (!elsewhere.has(s.combo)) expect(registered.has(s.combo), s.combo).toBe(true);
    expect(source("app/AppShell.tsx")).toBe(shellSource);
    expect(source("features/chat/ChatComposer.tsx")).toContain("isSendKeyEvent");
    expect(source("components/Dialog.tsx")).toContain("onCancel");
  });

  it("registers nothing the sheet leaves out", () => {
    const listed = new Set(SHORTCUT_HELP.map((s) => s.combo));
    for (const combo of registered) expect(listed.has(combo), combo).toBe(true);
  });

  it("does not promise that Esc stops a reply everywhere: only the Conversations screen does that", () => {
    const esc = SHORTCUT_HELP.find((s) => s.combo === "Esc")!;
    expect(esc.description.toLowerCase()).not.toContain("reply");
    expect(PLACE_SHORTCUTS.find((s) => s.id === "stopReply")?.place).toBe("conversations");
  });
});

describe("screen shortcuts", () => {
  it.each(PLACE_SHORTCUTS.map((s) => [s.id, s] as const))("%s is handled in its source", (_id, s) => {
    const code = source(s.source);
    expect(code, s.source).toBeTypeOf("string");
    for (const shown of s.keys) {
      const key = eventKeyOf(shown);
      expect(code!.toLowerCase(), `${shown} in ${s.source}`).toContain(`"${key.toLowerCase()}"`);
      if (parseCombo(shown).alt) expect(code, `${shown} needs Alt`).toContain("altKey");
    }
  });

  it("has a named place for each shortcut and a shortcut for each place", () => {
    const places = Object.keys(SHORTCUT_PLACES);
    for (const s of PLACE_SHORTCUTS) expect(places).toContain(s.place);
    for (const p of places) expect(PLACE_SHORTCUTS.some((s) => s.place === p), p).toBe(true);
  });

  it("maps shown keys to the KeyboardEvent key", () => {
    expect(eventKeyOf("↑")).toBe("ArrowUp");
    expect(eventKeyOf("Alt+↓")).toBe("ArrowDown");
    expect(eventKeyOf("Esc")).toBe("Escape");
    expect(eventKeyOf("Alt+A")).toBe("a");
    expect(eventKeyOf("Delete")).toBe("Delete");
    expect(eventKeyOf("+")).toBe("+");
  });
});

describe("the sheet", () => {
  it("shows every global shortcut, chord and screen shortcut once", () => {
    const sections = shortcutSections("enter", "", labels);
    const rows = sections.flatMap((s) => s.rows);
    expect(rows).toHaveLength(SHORTCUT_HELP.length + CHORDS.length + PLACE_SHORTCUTS.length);
    expect(sections.map((s) => s.title)).toEqual(["Everywhere", "Go to", ...Object.values(SHORTCUT_PLACES)]);
  });

  it("finds a screen's keys by the screen's name", () => {
    const sections = shortcutSections("enter", "team map", labels);
    expect(sections.map((s) => s.title)).toEqual([SHORTCUT_PLACES.teamMap]);
    expect(sections[0]!.rows[0]!.keys).toEqual(["+", "-"]);
  });

  it("shows keys pressed together as a set and go-to keys as a chord", () => {
    const rows = shortcutSections("enter", "", labels).flatMap((s) => s.rows);
    expect(rows.find((r) => r.keys.join() === "J,K")?.kind).toBe("set");
    expect(rows.find((r) => r.keys[0] === "G")?.kind).toBe("chord");
  });
});

describe("key caps", () => {
  it("split combinations but keep a plus key whole", () => {
    expect(comboKeys("Ctrl+Shift+E")).toEqual(["Ctrl", "Shift", "E"]);
    expect(comboKeys("+")).toEqual(["+"]);
    expect(comboKeys("Ctrl++")).toEqual(["Ctrl", "+"]);
    expect(comboKeys("Alt+↑")).toEqual(["Alt", "↑"]);
  });
});

describe("text size", () => {
  it("names every size in words", () => {
    for (const s of TEXT_SCALES) expect(t(`app.textScale.${s}`), String(s)).not.toBe(`app.textScale.${s}`);
    expect(TEXT_SCALES.map((s) => t(`app.textScale.${s}`))).toEqual(["Small", "Normal", "Large", "Larger"]);
  });
});
