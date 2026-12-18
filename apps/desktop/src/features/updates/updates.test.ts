import { describe, expect, it } from "vitest";
import { downloadPercent, releaseDate } from "./updates";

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
});
