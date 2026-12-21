import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { downloadPercent, failureReason, releaseDate } from "./updates";

describe("downloadPercent", () => {
  it("is null without a known size", () => {
    expect(downloadPercent(null)).toBeNull();
    expect(downloadPercent({ downloaded_bytes: 10, total_bytes: null })).toBeNull();
    expect(downloadPercent({ downloaded_bytes: 10, total_bytes: 0 })).toBeNull();
  });
  it("rounds down and caps at 100", () => {
    expect(downloadPercent({ downloaded_bytes: 999, total_bytes: 1000 })).toBe(99);
    expect(downloadPercent({ downloaded_bytes: 1200, total_bytes: 1000 })).toBe(100);
  });
});

describe("releaseDate", () => {
  it("ignores missing or invalid dates", () => {
    expect(releaseDate(null)).toBeNull();
    expect(releaseDate("not a date")).toBeNull();
  });
  it("formats a valid RFC 3339 date", () => {
    expect(releaseDate("2026-12-18T10:00:00Z")).toMatch(/2026/);
  });
  describe("in the chosen language", () => {
    afterEach(() => setLocale("en"));
    it("follows the app's locale, not the system's", async () => {
      expect(releaseDate("2026-12-18T10:00:00Z")).toBe("Dec 18, 2026");
      await setLocale("de");
      expect(releaseDate("2026-12-18T10:00:00Z")).toBe("18. Dez. 2026");
      await setLocale("pl");
      expect(releaseDate("2026-12-18T10:00:00Z")).toBe("18 gru 2026");
    }, 30_000);
  });
});

describe("why a step failed", () => {
  it("says a dropped connection as such, and everything else in the error's own words", () => {
    expect(failureReason({ stage: "download", message: "Checking for updates failed.", code: "update.check_failed" })).toContain("connection");
    expect(failureReason({ stage: "install", message: "The installer could not be started.", code: "update.installer_failed" })).toBe("The installer could not be started.");
  });
});
