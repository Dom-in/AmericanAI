/**
 * Accessibility behaviour of the shell: toasts that wait for the reader, shortcuts that
 * stay out of dialogs, per-machine display options, and the error and toast live regions.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDisplay } from "@/app/display";
import { shortcutFor, type Shortcut } from "@/app/shortcuts";
import { Toasts } from "@/components/Toasts";
import { Field, StatusDot } from "@/components/ui";
import { currentToasts, dismissToast, pauseToasts, resumeToasts, toast, toastLifetime } from "./toast";

const clear = () => currentToasts().forEach((t) => dismissToast(t.id));

describe("toasts", () => {
  afterEach(() => {
    resumeToasts();
    clear();
    vi.useRealTimers();
  });

  it("keep errors until dismissed; confirmations time out", () => {
    expect(toastLifetime("error")).toBeNull();
    expect(toastLifetime("success")).toBeGreaterThan(0);
    vi.useFakeTimers();
    toast("error", "Could not save");
    toast("success", "Saved");
    vi.advanceTimersByTime(60_000);
    expect(currentToasts().map((t) => t.title)).toEqual(["Could not save"]);
  });

  it("pause while the pointer or focus is on them, and resume with the time they had left", () => {
    vi.useFakeTimers();
    toast("info", "Copied");
    const lifetime = toastLifetime("info") as number;
    vi.advanceTimersByTime(lifetime - 3000);
    pauseToasts();
    vi.advanceTimersByTime(60_000);
    expect(currentToasts()).toHaveLength(1);
    resumeToasts();
    vi.advanceTimersByTime(2999);
    expect(currentToasts()).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(currentToasts()).toHaveLength(0);
  });

  it("announce through two persistent regions, with no role on each toast", () => {
    const html = renderToStaticMarkup(createElement(Toasts));
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain('role="alert"');
    expect(html).not.toContain('role="status"');
  });
});

describe("shortcutFor", () => {
  const shortcuts: Shortcut[] = [
    { combo: "Ctrl+K", description: "Palette", run: () => {} },
    { combo: "Ctrl+Shift+E", description: "Stop", run: () => {}, inDialogs: true },
  ];
  const key = (k: string, mods: Partial<KeyboardEvent> = {}) => ({ key: k, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...mods });

  it("fires normally when no dialog is open", () => {
    expect(shortcutFor(shortcuts, key("k", { ctrlKey: true }), false)?.description).toBe("Palette");
  });
  it("is off while a dialog is open, except the emergency stop", () => {
    expect(shortcutFor(shortcuts, key("k", { ctrlKey: true }), true)).toBeUndefined();
    expect(shortcutFor(shortcuts, key("E", { ctrlKey: true, shiftKey: true }), true)?.description).toBe("Stop");
  });
});

describe("parseDisplay", () => {
  it("accepts only the offered sizes and motion choices", () => {
    expect(parseDisplay(JSON.stringify({ size: 125, motion: "reduce" }))).toEqual({ size: 125, motion: "reduce" });
    expect(parseDisplay(JSON.stringify({ size: 300, motion: "fast" }))).toEqual({ size: 100, motion: "system" });
    expect(parseDisplay("not json")).toEqual({ size: 100, motion: "system" });
    expect(parseDisplay(null)).toEqual({ size: 100, motion: "system" });
  });
});

describe("Field", () => {
  it("keeps a polite error region in place before any error, not an alert", () => {
    const html = renderToStaticMarkup(createElement(Field, { label: "Name", children: (p) => createElement("input", p) }));
    expect(html).toMatch(/<p class="field-error" id="[^"]+" aria-live="polite"><\/p>/);
    expect(html).not.toContain('role="alert"');
  });
  it("points the control at the error once there is one", () => {
    const html = renderToStaticMarkup(createElement(Field, { label: "Name", error: "Give it a name.", children: (p) => createElement("input", p) }));
    const errorId = /class="field-error" id="([^"]+)"/.exec(html)?.[1];
    expect(html).toContain(`aria-describedby="${errorId}"`);
    expect(html).toContain('aria-invalid="true"');
  });
});

describe("StatusDot", () => {
  it("names the status for screen readers instead of relying on colour", () => {
    const html = renderToStaticMarkup(createElement(StatusDot, { tone: "danger", label: "Critical:" }));
    expect(html).toContain("status-danger");
    expect(html).toContain('<span class="sr-only">Critical:</span>');
  });
});
