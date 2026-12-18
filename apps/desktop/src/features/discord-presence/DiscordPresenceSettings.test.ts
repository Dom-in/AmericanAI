/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { DiscordPresenceSettings, DiscordPresenceView, PresenceCard, type DiscordPresenceViewProps } from "./DiscordPresenceSettings";
import { BASIC, DETAILED, IDLE, NOW_MS, SETTINGS, pendingApi } from "./fixtures.test-data";

const text = (html: string) =>
  html
    .replace(/<[^>]+>/g, " ")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/\s+/g, " ")
    .trim();

function view(over: Partial<DiscordPresenceViewProps> = {}) {
  return renderToStaticMarkup(
    createElement(DiscordPresenceView, {
      settings: SETTINGS,
      status: { state: "connected" },
      preview: BASIC,
      nowMs: NOW_MS,
      saveError: null,
      onChange: () => {},
      ...over,
    }),
  );
}

describe("DiscordPresenceSettings", () => {
  it("shows a skeleton until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(DiscordPresenceSettings, { api: pendingApi }));
    expect(html).toContain("skeleton");
    expect(text(html)).toContain("Discord");
  });
});

describe("DiscordPresenceView", () => {
  it("shows the toggle, detail choice, extra switches and the status line", () => {
    const html = view();
    const t = text(html);
    expect(html).toMatch(/role="switch" aria-checked="true"/);
    expect(t).toContain("Show what AmericanAI is doing on my Discord profile");
    expect(t).toContain("Connected to Discord");
    expect(html).toContain('role="radiogroup" aria-label="How much the presence says"');
    expect(t).toContain("Basic");
    expect(t).toContain("Detailed");
    expect(t).toContain("Time since AmericanAI started");
    expect(t).toContain("A Try AmericanAI button linking to the project on GitHub");
  });

  it("renders the preview card like Discord's activity", () => {
    const t = text(view());
    expect(t).toContain("Playing a game");
    expect(t).toContain("AmericanAI Running an AI company 3 employees working 1:02:03 elapsed");
    expect(t).toContain("Try AmericanAI");
    expect(t).toContain("Badge: 3 employees working");
  });

  it("shows the detailed preview with company and focus", () => {
    const t = text(view({ settings: { ...SETTINGS, detail: "detailed" }, preview: DETAILED }));
    expect(t).toContain("Running Acme Robotics");
    expect(t).toContain("Fixing CI on AmericasM");
  });

  it("says Off and shows nothing when turned off, with the other controls disabled", () => {
    const html = view({ settings: { ...SETTINGS, enabled: false }, status: { state: "connected" } });
    const t = text(html);
    expect(t).toContain("Off");
    expect(t).not.toContain("Connected to Discord");
    expect(t).toContain("Nothing is shown on Discord.");
    expect(t).toContain("Nothing is shared on Discord.");
    expect(html).not.toContain('role="radiogroup"');
    expect((html.match(/role="switch"[^>]*disabled/g) ?? []).length).toBe(2);
  });

  it("says Discord is not running", () => {
    expect(text(view({ status: { state: "not_running" } }))).toContain("Discord not running");
  });

  it("reports a failed save", () => {
    const html = view({ saveError: "disk full" });
    expect(html).toContain('role="alert"');
    expect(text(html)).toContain("The change was not saved: disk full");
  });
});

describe("PresenceCard", () => {
  it("omits what the activity leaves out", () => {
    const t = text(renderToStaticMarkup(createElement(PresenceCard, { activity: IDLE, nowMs: NOW_MS })));
    expect(t).toContain("Idle");
    expect(t).not.toContain("elapsed");
    expect(t).not.toContain("Try AmericanAI");
  });

  it("is never a link, so a click cannot move the app's webview", () => {
    const html = renderToStaticMarkup(createElement(PresenceCard, { activity: BASIC, nowMs: NOW_MS }));
    expect(html).not.toContain("<a ");
    expect(html).not.toContain("href=");
  });

  it("says when the preview is unavailable", () => {
    expect(text(renderToStaticMarkup(createElement(PresenceCard, { activity: undefined, nowMs: NOW_MS })))).toBe("The preview is not available right now.");
  });
});

describe("DiscordPresenceView in Polish", () => {
  afterEach(() => setLocale("en"));

  it("renders translated text with no missing keys", async () => {
    const en = view();
    await setLocale("pl");
    const pl = view();
    expect(pl).not.toBe(en);
    expect(pl).toContain("Podgląd");
    expect(pl).not.toMatch(/discordPresence\.\w/);
  });
});
