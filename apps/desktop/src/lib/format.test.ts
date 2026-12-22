import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "./i18n";
import { formatBytes, formatCompact, formatCost, formatDate, formatLatency, formatPricing, formatRelative, formatSentAt, formatTokens, formatUntil, formatUsd, humanize, share, shownPath } from "./format";

describe("formatCompact", () => {
  it("keeps small numbers exact and abbreviates large ones", () => {
    expect(formatCompact(0)).toBe("0");
    expect(formatCompact(950)).toBe("950");
    expect(formatCompact(12_340)).toBe("12.3K");
    expect(formatCompact(200_000)).toBe("200K");
    expect(formatCompact(2_500_000)).toBe("2.5M");
    expect(formatCompact(1_048_576)).toBe("1M");
  });
  it("carries into the next unit instead of printing 1000K", () => {
    expect(formatCompact(999_950)).toBe("1M");
  });
});

describe("costs", () => {
  it("never presents an unknown cost as zero", () => {
    expect(formatCost(null)).toBe("cost unknown");
    expect(formatCost(undefined)).toBe("cost unknown");
    expect(formatCost(0)).toBe("$0.00");
    expect(formatTokens(null)).toBe("—");
  });
  it("keeps meaningful precision for small amounts", () => {
    expect(formatUsd(12.5)).toBe("$12.50");
    expect(formatUsd(1234.5)).toBe("$1,234.50");
    expect(formatUsd(0.0421)).toBe("$0.0421");
    expect(formatUsd(0.05)).toBe("$0.05");
    expect(formatUsd(0.00042)).toBe("$0.00042");
    expect(formatUsd(0.000003)).toBe("$0.0000030");
  });
  it("shows a zero price as money, never as free, and tells it apart from unknown", () => {
    expect(formatPricing(null)).toBe("Unknown");
    expect(formatPricing({ input_per_mtok: 0, output_per_mtok: 0, source: "local" })).toBe("$0 / $0");
    expect(formatPricing({ input_per_mtok: 3, output_per_mtok: 15, source: "provider" })).toBe("$3 / $15");
    expect(formatPricing({ input_per_mtok: 0.15, output_per_mtok: 0.6, source: "user" })).toBe("$0.15 / $0.6");
  });
});

describe("durations and sizes", () => {
  it("formats latency across magnitudes", () => {
    expect(formatLatency(840)).toBe("840 ms");
    expect(formatLatency(2340)).toBe("2.3 s");
    expect(formatLatency(75_000)).toBe("1 min 15 s");
    expect(formatLatency(120_000)).toBe("2 min");
  });
  it("formats binary sizes", () => {
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2_019_393_189)).toBe("1.88 GB");
    expect(formatBytes(47 * 1024 * 1024)).toBe("47.0 MB");
  });
});

describe("relative time", () => {
  const now = new Date("2026-03-10T12:00:00Z");
  it("describes the past", () => {
    expect(formatRelative(null, now)).toBe("never");
    expect(formatRelative("2026-03-10T11:59:40Z", now)).toBe("just now");
    expect(formatRelative("2026-03-10T11:56:00Z", now)).toBe("4 min ago");
    expect(formatRelative("2026-03-10T09:00:00Z", now)).toBe("3 h ago");
    expect(formatRelative("2026-03-09T10:00:00Z", now)).toBe("yesterday");
    expect(formatRelative("2026-03-06T12:00:00Z", now)).toBe("4 days ago");
    expect(formatRelative("not a date", now)).toBe("—");
  });
  it("describes cooldowns that end in the future", () => {
    expect(formatUntil("2026-03-10T12:00:40Z", now)).toBe("in 40 s");
    expect(formatUntil("2026-03-10T12:11:30Z", now)).toBe("in 12 min");
    expect(formatUntil("2026-03-10T17:00:00Z", now)).toBe("in 5 h");
    expect(formatUntil("2026-03-10T11:00:00Z", now)).toBe("now");
    expect(formatRelative("2026-03-10T12:11:30Z", now)).toBe("in 12 min");
  });
});

describe("misc", () => {
  it("humanizes snake case", () => {
    expect(humanize("account_health_changed")).toBe("Account health changed");
  });
  it("guards share against a zero whole", () => {
    expect(share(1, 0)).toBe(0);
    expect(share(1, 4)).toBe(0.25);
    expect(share(9, 4)).toBe(1);
  });
});

describe("formatDate", () => {
  it("matches toLocaleDateString and marks bad input", () => {
    const iso = "2026-03-04T12:00:00Z";
    expect(formatDate(iso)).toBe(new Date(iso).toLocaleDateString());
    expect(formatDate("not a date")).toBe("—");
  });
});

describe("formatSentAt", () => {
  afterEach(() => setLocale("en"));
  // Local times: the message shows the time where the owner is.
  const now = new Date(2026, 11, 21, 16, 30);
  const at = (d: Date) => d.toISOString();
  it("shows the clock today, the day before that and the year for another year", () => {
    expect(formatSentAt(at(new Date(2026, 11, 21, 9, 5)), now)).toBe("9:05 AM");
    expect(formatSentAt(at(new Date(2026, 11, 19, 14, 5)), now)).toBe("Dec 19, 2:05 PM");
    expect(formatSentAt(at(new Date(2025, 11, 31, 23, 59)), now)).toBe("Dec 31, 2025, 11:59 PM");
    expect(formatSentAt("not a date", now)).toBe("—");
  });
  it("follows the app language", async () => {
    await setLocale("de");
    expect(formatSentAt(at(new Date(2026, 11, 21, 14, 5)), now)).toBe("14:05");
    expect(formatSentAt(at(new Date(2026, 11, 19, 14, 5)), now)).toBe(new Intl.DateTimeFormat("de", { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }).format(new Date(2026, 11, 19, 14, 5)));
  });
});

describe("numbers in the app language", () => {
  afterEach(() => setLocale("en"));
  const plain = (s: string) => s.replace(/[\u00a0\u202f]/g, " ");
  it("writes sizes, tokens, seconds and money the Polish way", async () => {
    await setLocale("pl");
    expect(formatBytes(2_019_393_189)).toBe("1,88 GB");
    expect(formatCompact(12_340)).toBe("12,3K");
    expect(formatCompact(999_950)).toBe("1M");
    expect(formatLatency(2340)).toBe("2,3 s");
    expect(plain(formatUsd(0))).toBe("0,00 USD");
    expect(plain(formatUsd(12.5))).toBe("12,50 USD");
    expect(plain(formatUsd(0.0421))).toBe("0,0421 USD");
  });
});

describe("shownPath", () => {
  it("shows a Windows path with backslashes only", () => {
    expect(shownPath("D:/AmericanAI/data\\workspaces\\c1")).toBe("D:\\AmericanAI\\data\\workspaces\\c1");
    expect(shownPath("C:\\Users\\a")).toBe("C:\\Users\\a");
  });

  it("leaves other paths as they are", () => {
    expect(shownPath("/home/a/data/workspaces")).toBe("/home/a/data/workspaces");
  });
});
