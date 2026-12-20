import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import type { AwakeState, ClosePhase, LifecycleStatus } from "@/lib/api-lifecycle";
import { setLocale } from "@/lib/i18n";
import { AwakeStatusView } from "./AwakeStatus";
import { CloseDialogView } from "./CloseDialog";
import { canRemember, choicesFor, rememberFlag, trayTexts } from "./closeFlow";

const status = (patch: Partial<LifecycleStatus> = {}): LifecycleStatus => ({
  prefs: { on_close: "ask", keep_awake: false },
  working: [{ employee: "Ada", task: "Write the docs" }],
  working_count: 1,
  generating: 0,
  awake: { state: "off" },
  background: false,
  locked: false,
  ...patch,
});
const dialog = (phase: ClosePhase, s: LifecycleStatus | undefined) => renderToStaticMarkup(createElement(CloseDialogView, { phase, status: s, busy: null, error: null, onChoose: () => undefined }));
const bar = (awake: AwakeState) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(AwakeStatusView, { awake })));

describe("close question", () => {
  it("offers background, stop and stay, and staying is possible in every phase", () => {
    expect(choicesFor("ask")).toEqual(["background", "stop_and_quit", "cancel"]);
    for (const phase of ["ask", "stopping", "still_working", "stop_failed"] as const) expect(choicesFor(phase)).toContain("cancel");
  });
  it("offers to cut a step off only after waiting for it", () => {
    expect(choicesFor("ask")).not.toContain("quit_now");
    expect(choicesFor("stopping")).not.toContain("quit_now");
    expect(choicesFor("still_working")).toContain("quit_now");
  });
  it("says who is working on what", () => {
    const html = dialog("ask", status());
    expect(html).toContain("Ada");
    expect(html).toContain("Write the docs");
    expect(html).toContain("Keep working in the background");
    expect(html).toContain("Stop the work and quit");
  });
  it("counts the people it does not name", () => {
    const working = Array.from({ length: 6 }, (_, i) => ({ employee: `E${i}`, task: `T${i}` }));
    expect(dialog("ask", status({ working, working_count: 6 }))).toContain("and 2 more");
  });
  it("gives no names and remembers nothing on the lock screen", () => {
    const locked = status({ locked: true, working: [], working_count: 2 });
    const html = dialog("ask", locked);
    expect(html).toContain("2 employees working");
    expect(html).not.toContain("checkbox");
    expect(rememberFlag(true, "background", "ask", locked)).toBe(false);
  });
});

describe("remembering the choice", () => {
  it("happens only when the box is ticked", () => {
    expect(rememberFlag(false, "background", "ask", status())).toBe(false);
    expect(rememberFlag(true, "background", "ask", status())).toBe(true);
    expect(rememberFlag(true, "stop_and_quit", "ask", status())).toBe(true);
  });
  it("never applies to staying, to quitting mid-step or to a later phase", () => {
    expect(rememberFlag(true, "cancel", "ask", status())).toBe(false);
    expect(rememberFlag(true, "quit_now", "still_working", status())).toBe(false);
    expect(rememberFlag(true, "stop_and_quit", "still_working", status())).toBe(false);
    expect(canRemember("ask", undefined)).toBe(false);
  });
  it("starts unticked", () => {
    expect(dialog("ask", status())).not.toMatch(/checkbox"[^>]*checked/);
  });
});

describe("keeping the computer awake", () => {
  it("shows in the status bar only while it is active or refused", () => {
    expect(bar({ state: "active" })).toContain("Keeping this PC awake");
    expect(bar({ state: "failed", reason: "x" })).toContain("Cannot keep this PC awake");
    for (const state of ["off", "idle", "on_battery"] as const) expect(bar({ state })).toBe("");
  });
});

describe("tray texts", () => {
  afterEach(() => setLocale("en"));
  it("keep the number's place for the backend, in every language", async () => {
    for (const locale of ["en", "pl", "sv", "de", "es", "fr", "uk", "pt-BR"] as const) {
      await setLocale(locale);
      const texts = trayTexts();
      expect(texts.working, locale).toContain("{n}");
      // The limits TrayTexts::valid checks in src-tauri.
      for (const text of Object.values(texts)) expect(text.trim().length > 0 && [...text].length <= 120, `${locale}: ${text}`).toBe(true);
    }
    await setLocale("pl");
    expect(trayTexts().open).toBe("Otwórz AmericanAI");
  }, 30_000);
});
