import { describe, expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf, type Message } from "@/lib/i18n";

/**
 * The app was called AmericanAI before 0.1.5 and is RivoBot now. Texts written on older branches
 * may bring the old name back; tools/rebrand/rivobot.py renames them. Only these keys may name it:
 * About, and the 0.1.5 "What's new" line that announces the rename.
 */
const MAY_NAME_THE_OLD_NAME = new Set(["about.formerly", "whatsNew.v0_1_5.rename"]);
const OLD_NAME = /american[\s._-]?ai/i;

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

const texts = (m: Message): string[] => (typeof m === "string" ? [m] : Object.values(m).filter((v): v is string => typeof v === "string"));

describe("the product name in texts", () => {
  it.each(LOCALES.map((l) => l.code))("%s never shows the old name AmericanAI", (locale) => {
    const found: string[] = [];
    for (const [key, message] of messagesOf(locale)) {
      if (MAY_NAME_THE_OLD_NAME.has(key)) continue;
      for (const text of texts(message)) if (OLD_NAME.test(text)) found.push(`${key}: ${text}`);
    }
    expect(found, "run: python tools/rebrand/rivobot.py").toEqual([]);
  });

  it.each(LOCALES.map((l) => l.code))("%s says once, in About, that RivoBot was AmericanAI", (locale) => {
    const formerly = messagesOf(locale).get("about.formerly");
    expect(typeof formerly === "string" && formerly.includes("RivoBot") && formerly.includes("AmericanAI")).toBe(true);
  });
});
