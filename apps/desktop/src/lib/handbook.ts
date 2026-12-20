/**
 * Pure helpers for the Handbook section: which version employees get now,
 * and a line diff between two versions.
 */
import type { CompanyHandbook, HandbookVersion } from "./api-handbook";

/** The version employees get now: the newest, unless it is empty. */
export function currentHandbook(h: CompanyHandbook | undefined): HandbookVersion | null {
  const latest = h?.versions[0];
  return latest && latest.body.trim() !== "" ? latest : null;
}

export type DiffLine = { kind: "same" | "added" | "removed"; text: string };

/**
 * Line diff from `before` to `after` (longest common subsequence). Handbooks
 * are at most a few hundred lines, so the quadratic table is fine; past
 * `maxCells` it falls back to "all removed, all added" rather than freeze.
 */
export function diffLines(before: string, after: string, maxCells = 4_000_000): DiffLine[] {
  const a = before === "" ? [] : before.split("\n");
  const b = after === "" ? [] : after.split("\n");
  if (a.length * b.length > maxCells) {
    return [...a.map((text) => ({ kind: "removed" as const, text })), ...b.map((text) => ({ kind: "added" as const, text }))];
  }
  const w = b.length + 1;
  const lcs = new Uint32Array((a.length + 1) * w);
  const at = (i: number, j: number) => lcs[i * w + j] ?? 0;
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i * w + j] = a[i] === b[j] ? at(i + 1, j + 1) + 1 : Math.max(at(i + 1, j), at(i, j + 1));
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    const x = a[i];
    const y = b[j];
    if (x !== undefined && y !== undefined && x === y) {
      out.push({ kind: "same", text: x });
      i++;
      j++;
    } else if (x !== undefined && (y === undefined || at(i + 1, j) >= at(i, j + 1))) {
      out.push({ kind: "removed", text: x });
      i++;
    } else if (y !== undefined) {
      out.push({ kind: "added", text: y });
      j++;
    }
  }
  return out;
}

/** Lines added and removed, for the history row. */
export function diffCounts(lines: DiffLine[]): { added: number; removed: number } {
  return {
    added: lines.filter((l) => l.kind === "added").length,
    removed: lines.filter((l) => l.kind === "removed").length,
  };
}
