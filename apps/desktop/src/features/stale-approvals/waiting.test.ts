import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { LOCALES, loadLocale, setLocale } from "@/lib/i18n";
import { WaitingSince } from "./WaitingSince";
import { isLongWait, sinceWhen, waitingText } from "./waiting";

const at = (day: number, hour: number, minute = 0) => new Date(2026, 11, day, hour, minute);
const iso = (d: Date) => d.toISOString();

// Every language is its own chunk; load them before the tests, not on a test's clock.
await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

afterEach(() => setLocale("en"));

describe("waiting since", () => {
  const now = at(20, 15);

  it("shows the time today and how long that is", () => {
    expect(waitingText(iso(at(20, 12)), now)).toMatch(/^Waiting since 12:00\sPM \(3 h ago\)$/);
  });

  it("leaves the age out in the short form", () => {
    expect(waitingText(iso(at(20, 12)), now, true)).toMatch(/^Waiting since 12:00\sPM$/);
  });

  it("adds the day when it was not today, and drops the age after a week", () => {
    expect(waitingText(iso(at(18, 9, 5)), now)).toMatch(/^Waiting since Dec 18.*9:05\sAM \(2 days ago\)$/);
    expect(waitingText(iso(at(1, 9, 5)), now)).toMatch(/^Waiting since Dec 1.*9:05\sAM$/);
    expect(sinceWhen(iso(new Date(2025, 11, 31, 9)), now)).toContain("2025");
  });

  it("claims no age for a time that is unreadable or ahead of this clock", () => {
    expect(waitingText("not a time", now)).toBe("Waiting since —");
    expect(waitingText(iso(at(20, 16)), now)).not.toContain("(");
  });

  it("marks a wait of four hours or more", () => {
    expect(isLongWait(iso(at(20, 11, 1)), now)).toBe(false);
    expect(isLongWait(iso(at(20, 11)), now)).toBe(true);
    expect(isLongWait("not a time", now)).toBe(false);
  });

  it("renders a machine-readable time, marked when the wait is long", () => {
    const old = renderToStaticMarkup(createElement(WaitingSince, { since: "2026-01-02T10:00:00Z" }));
    expect(old).toMatch(/dateTime="2026-01-02T10:00:00Z"/i);
    expect(old).toContain("tone-warn");
    expect(renderToStaticMarkup(createElement(WaitingSince, { since: new Date().toISOString() }))).not.toContain("tone-warn");
  });

  it("reads in every language", async () => {
    for (const { code } of LOCALES) {
      await setLocale(code);
      const text = waitingText(iso(at(20, 12)), now);
      expect(text, code).not.toContain("staleApprovals");
      expect(text, code).not.toContain("{");
    }
  });
});
