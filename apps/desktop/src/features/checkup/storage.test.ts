import { describe, expect, it } from "vitest";
import type { StorageReport } from "@/lib/api-checkup";
import { retentionDays, withRetention } from "@/lib/api-checkup";
import { blockerText, formatGrowth, worthCompacting } from "./storage";

function report(bytes: number, free: number): StorageReport {
  return {
    measured_at: "2026-12-20T00:00:00Z",
    database: { size: { page_size: 4096, page_count: bytes / 4096, free_pages: free / 4096 }, bytes, free_bytes: free, largest_tables: [] },
    database_error: null,
    data_folder: null,
    samples: [],
    growth: null,
    retention: { transcripts_days: null, run_logs_days: null },
    retention_previews: [],
    retention_error: null,
    compact_blockers: [],
  };
}

describe("storage helpers", () => {
  it("formats growth with its direction", () => {
    expect(formatGrowth(0.2)).toBe("No change");
    expect(formatGrowth(2048)).toBe("+2.00 KB a day");
    expect(formatGrowth(-2048)).toBe("−2.00 KB a day");
  });
  it("names what compacting waits for", () => {
    expect(blockerText({ kind: "work", count: 1 })).toContain("1 task is being worked on");
    expect(blockerText({ kind: "chat_replies", count: 2 })).toContain("2 chat replies");
  });
  it("suggests compacting only when enough space is free", () => {
    expect(worthCompacting(report(100 * 1024 * 1024, 20 * 1024 * 1024))).toBe(true);
    expect(worthCompacting(report(100 * 1024 * 1024, 1024 * 1024))).toBe(false);
    expect(worthCompacting(report(4096 * 10, 4096 * 5))).toBe(false);
  });
  it("reads and changes one retention rule", () => {
    const s = { transcripts_days: 90, run_logs_days: null };
    expect(retentionDays(s, "transcripts")).toBe(90);
    expect(withRetention(s, "run_logs", 30)).toEqual({ transcripts_days: 90, run_logs_days: 30 });
    expect(withRetention(s, "transcripts", null).transcripts_days).toBeNull();
  });
});
