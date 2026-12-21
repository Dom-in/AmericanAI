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

describe("WhatsNewView", () => {
  it("shows the version, one line per highlight, the release page and Got it", () => {
    const html = render();
    expect(text(html)).toContain("What's new in v0.1.2");
    expect(html.match(/<li>/g)).toHaveLength(highlightsFor("0.1.2")!.length);
    expect(html).toContain(`href="${releaseNotesUrl("0.1.2")}"`);
    expect(html).toContain('target="_blank"');
    expect(text(html)).toContain("Full release notes");
    expect(text(html)).toContain("Got it");
    expect(releaseNotesUrl("0.1.2")).toBe("https://github.com/Dom-in/AmericanAI/releases/tag/v0.1.2");
  });

  it("keeps the list short: 4 to 6 highlights per version", () => {
    for (const keys of Object.values(HIGHLIGHTS)) {
      expect(keys.length).toBeGreaterThanOrEqual(4);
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
