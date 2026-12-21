import { expect, it } from "vitest";
import { messagesOf } from "@/lib/i18n";

const sources = import.meta.glob<string>(["../../**/*.{ts,tsx}", "!../../**/*.test.{ts,tsx}", "!./locales/**"], { eager: true, query: "?raw", import: "default" });

/** A key that does not exist is shown on the screen as it is, for example "common.back" on a button. */
it("every text key written in the code exists", () => {
  const known = messagesOf("en");
  const missing: string[] = [];
  let checked = 0;
  for (const [file, source] of Object.entries(sources)) {
    for (const line of source.split("\n")) {
      if (/^\s*(?:\*|\/\/|\/\*)/.test(line)) continue;
      const keys = [...line.matchAll(/\bt{1,2}\(\s*"([\w-]+\.[\w.-]+)"/g), ...line.matchAll(/\bt{1,2}\([^"()]*\? "([\w-]+\.[\w.-]+)" : "([\w-]+\.[\w.-]+)"/g)].flatMap((m) => m.slice(1));
      checked += keys.length;
      for (const key of keys) if (!known.has(key)) missing.push(`${file}: ${key}`);
    }
  }
  expect(checked).toBeGreaterThan(1000);
  expect(missing).toEqual([]);
});
