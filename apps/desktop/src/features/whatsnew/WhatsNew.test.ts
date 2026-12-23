/**
 * Rendering and text. vitest runs in node without a DOM, so the popup is
 * rendered to static markup; behaviour is covered in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf, setLocale } from "@/lib/i18n";
import { HIGHLIGHTS, highlightsFor, releaseNotesUrl } from "./notes";
import { WhatsNewView } from "./WhatsNew";

const render = (version = "0.1.2") => renderToStaticMarkup(createElement(WhatsNewView, { version, highlights: highlightsFor(version)!, onClose: () => {} }));
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/\s+/g, " ");

afterEach(() => setLocale("en"));

/** The app's own version (package.json). */
const PACKAGE = Object.values(import.meta.glob<string>("../../../package.json", { eager: true, query: "?raw", import: "default" }))[0] ?? "{}";
const APP_VERSION = (JSON.parse(PACKAGE) as { version: string }).version;
/** Whether version `a` comes after `b`. */
const newer = (a: string, b: string) => {
  const [x, y] = [a, b].map((v) => v.split(".").map(Number));
  for (let i = 0; i < 3; i++) if ((x![i] ?? 0) !== (y![i] ?? 0)) return (x![i] ?? 0) > (y![i] ?? 0);
  return false;
};

describe("WhatsNewView", () => {
  it("shows the version, one line per highlight, the release page and Got it", () => {
    const html = render();
    expect(text(html)).toContain("What's new in v0.1.2");
    expect(html.match(/<li>/g)).toHaveLength(highlightsFor("0.1.2")!.length);
    expect(html).toContain(`href="${releaseNotesUrl("0.1.2")}"`);
    expect(html).toContain('target="_blank"');
    expect(text(html)).toContain("Full release notes");
    expect(text(html)).toContain("Got it");
    expect(releaseNotesUrl("0.1.2")).toBe("https://github.com/Domin-Studio/RivoBot/releases/tag/v0.1.2");
  });

  it("keeps the list short: 4 to 6 highlights per version", () => {
    // A version after this one is still being put together, one feature at a time: at least one line.
    const released = (v: string) => newer(APP_VERSION, v) || v === APP_VERSION;
    for (const [version, keys] of Object.entries(HIGHLIGHTS)) {
      expect(keys.length).toBeGreaterThanOrEqual(released(version) ? 4 : 1);
      expect(keys.length).toBeLessThanOrEqual(6);
    }
  });

  it("is translated: every language has every key", async () => {
    const keys = ["whatsNew.title", "whatsNew.lead", "whatsNew.fullNotes", "whatsNew.gotIt", ...Object.values(HIGHLIGHTS).flat()];
    for (const { code } of LOCALES) {
      await loadLocale(code);
      const messages = messagesOf(code);
      const missing = keys.filter((k) => typeof messages.get(k) !== "string" || !(messages.get(k) as string).trim());
      expect(missing, code).toEqual([]);
    }
  });

  it("renders in another language", async () => {
    await setLocale("pl");
    expect(text(render())).toContain("Co nowego w v0.1.2");
  });
});
