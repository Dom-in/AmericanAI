import { describe, expect, it } from "vitest";
import type { CompanyHandbook, HandbookVersion } from "./api-handbook";
import { currentHandbook, diffCounts, diffLines } from "./handbook";

const v = (version: number, body: string): HandbookVersion => ({
  company_id: "c",
  version,
  body,
  note: null,
  author: "Owner",
  created_at: "2026-12-20T10:00:00Z",
});
const book = (versions: HandbookVersion[]): CompanyHandbook => ({ company_id: "c", versions, max_chars: 12000, note_max_chars: 200 });

describe("currentHandbook", () => {
  it("is the newest version, or nothing when it was cleared or never written", () => {
    expect(currentHandbook(undefined)).toBeNull();
    expect(currentHandbook(book([]))).toBeNull();
    expect(currentHandbook(book([v(2, "B"), v(1, "A")]))?.version).toBe(2);
    expect(currentHandbook(book([v(2, "  "), v(1, "A")]))).toBeNull();
  });
});

describe("diffLines", () => {
  it("keeps common lines and marks what was added and removed", () => {
    const d = diffLines("a\nb\nc", "a\nx\nc\nd");
    expect(d).toEqual([
      { kind: "same", text: "a" },
      { kind: "removed", text: "b" },
      { kind: "added", text: "x" },
      { kind: "same", text: "c" },
      { kind: "added", text: "d" },
    ]);
    expect(diffCounts(d)).toEqual({ added: 2, removed: 1 });
  });

  it("handles empty sides", () => {
    expect(diffLines("", "a\nb")).toEqual([
      { kind: "added", text: "a" },
      { kind: "added", text: "b" },
    ]);
    expect(diffLines("a", "")).toEqual([{ kind: "removed", text: "a" }]);
    expect(diffLines("", "")).toEqual([]);
  });

  it("falls back to whole replacement past the size limit", () => {
    expect(diffCounts(diffLines("a\nb", "a\nc", 1))).toEqual({ added: 2, removed: 2 });
  });
});
