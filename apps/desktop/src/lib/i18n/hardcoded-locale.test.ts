/**
 * Dates and numbers follow the chosen language. A hard-coded "en-US" (or any other tag) in a
 * toLocale*String call or an Intl constructor would show English formats in all 8 languages.
 */
import { afterEach, describe, expect, it } from "vitest";
import { dayLabel } from "@/lib/activity";
import { bucketAxisLabel } from "@/lib/ranges";
import { formatRelativeDay, setLocale } from "./index";

const sources = import.meta.glob<string>(["/src/**/*.{ts,tsx}", "!/src/**/*.test.{ts,tsx}", "!/src/lib/i18n/**"], { query: "?raw", import: "default", eager: true });

afterEach(() => setLocale("en"));

describe("locale-correct formatting", () => {
  it("never hard-codes a language tag outside lib/i18n", () => {
    const pattern = /toLocale(?:Date|Time)?String\(\s*["'`][a-z]{2}|new Intl\.\w+\(\s*["'`][a-z]{2}/;
    const offenders = Object.entries(sources)
      .flatMap(([file, text]) => text.split("\n").map((line, i) => ({ file, line: i + 1, text: line })))
      .filter((l) => pattern.test(l.text))
      .map((l) => `${l.file}:${l.line}  ${l.text.trim()}`);
    expect(Object.keys(sources).length).toBeGreaterThan(100);
    expect(offenders).toEqual([]);
  });

  it("names days and axis dates in the chosen language", async () => {
    const now = new Date(2026, 5, 15, 12);
    expect(formatRelativeDay(0)).toBe("Today");
    await setLocale("pl");
    expect(dayLabel(new Date(2026, 5, 15, 1).toISOString(), now)).toBe("Dzisiaj");
    expect(dayLabel(new Date(2026, 5, 14, 9).toISOString(), now)).toBe("Wczoraj");
    expect(dayLabel(new Date(2026, 5, 10, 9).toISOString(), now)).toMatch(/czerwca/);
    expect(bucketAxisLabel("2026-03-09")).toMatch(/mar/);
  });
});
