import { describe, expect, it } from "vitest";
import { computeWindow, type Slot, type WindowInput } from "./useWindowedList";

const base: WindowInput = { count: 1000, rowHeight: 40, scrollOffset: 0, viewportHeight: 400, overscan: 5, focusIndex: null };
const rowIndexes = (slots: Slot[]) => slots.flatMap((s) => (s.kind === "row" ? [s.index] : []));
const gaps = (slots: Slot[]) => slots.flatMap((s) => (s.kind === "gap" ? [[s.key, s.size] as const] : []));
const totalHeight = (slots: Slot[], h: number) => slots.reduce((sum, s) => sum + (s.kind === "gap" ? s.size : h), 0);

describe("computeWindow", () => {
  it("renders nothing for an empty list", () => {
    expect(computeWindow({ ...base, count: 0 })).toEqual({ start: 0, end: 0, slots: [] });
  });

  it("renders every row when the viewport is not measured", () => {
    const w = computeWindow({ ...base, count: 3, viewportHeight: 0 });
    expect(rowIndexes(w.slots)).toEqual([0, 1, 2]);
    expect(gaps(w.slots)).toEqual([]);
  });

  it("renders the first screen plus overscan at the top", () => {
    const w = computeWindow(base);
    expect([w.start, w.end]).toEqual([0, 15]);
    expect(gaps(w.slots)).toEqual([["gap-bottom", 985 * 40]]);
  });

  it("windows around the scroll position with overscan on both sides", () => {
    const w = computeWindow({ ...base, scrollOffset: 4000 });
    expect([w.start, w.end]).toEqual([95, 115]);
    expect(gaps(w.slots)).toEqual([
      ["gap-top", 95 * 40],
      ["gap-bottom", 885 * 40],
    ]);
  });

  it("keeps the total height equal to count times row height", () => {
    for (const scrollOffset of [-500, 0, 123, 4000, 39_000, 80_000]) {
      for (const focusIndex of [null, 0, 500, 999]) {
        const w = computeWindow({ ...base, scrollOffset, focusIndex });
        expect(totalHeight(w.slots, 40)).toBe(1000 * 40);
      }
    }
  });

  it("clamps at the end of the list", () => {
    const w = computeWindow({ ...base, scrollOffset: 39_800 });
    expect(w.end).toBe(1000);
    expect(rowIndexes(w.slots).at(-1)).toBe(999);
    expect(gaps(w.slots).map(([k]) => k)).toEqual(["gap-top"]);
  });

  it("renders the start of the list while it is still below the viewport top", () => {
    const w = computeWindow({ ...base, scrollOffset: -200 });
    expect([w.start, w.end]).toEqual([0, 10]);
  });

  it("renders no rows once the list is scrolled far past", () => {
    const w = computeWindow({ ...base, scrollOffset: 80_000 });
    expect(rowIndexes(w.slots)).toEqual([]);
    expect(totalHeight(w.slots, 40)).toBe(40_000);
  });

  it("keeps a focused row below the window rendered, with a gap between", () => {
    const w = computeWindow({ ...base, focusIndex: 500 });
    const idx = rowIndexes(w.slots);
    expect(idx.slice(0, 15)).toEqual([...Array(15).keys()]);
    expect(idx.at(-1)).toBe(500);
    expect(gaps(w.slots)).toEqual([
      ["gap-mid", (500 - 15) * 40],
      ["gap-bottom", 499 * 40],
    ]);
  });

  it("keeps a focused row above the window rendered, before the window", () => {
    const w = computeWindow({ ...base, scrollOffset: 20_000, focusIndex: 3 });
    const idx = rowIndexes(w.slots);
    expect(idx[0]).toBe(3);
    expect(idx[1]).toBe(w.start);
    expect(gaps(w.slots).map(([k]) => k)).toEqual(["gap-top", "gap-mid", "gap-bottom"]);
  });

  it("does not duplicate a focused row inside the window", () => {
    const w = computeWindow({ ...base, focusIndex: 7 });
    expect(rowIndexes(w.slots).filter((i) => i === 7)).toHaveLength(1);
  });

  it("ignores a focus index outside the list", () => {
    expect(computeWindow({ ...base, focusIndex: 5000 })).toEqual(computeWindow(base));
    expect(computeWindow({ ...base, focusIndex: -1 })).toEqual(computeWindow(base));
  });

  it("drops a zero-size gap next to the focused row", () => {
    const w = computeWindow({ ...base, focusIndex: 15 });
    expect(gaps(w.slots).map(([k]) => k)).toEqual(["gap-bottom"]);
    expect(rowIndexes(w.slots).at(-1)).toBe(15);
  });

  it("treats a zero row height as one pixel instead of dividing by zero", () => {
    const w = computeWindow({ ...base, rowHeight: 0, count: 50, viewportHeight: 10 });
    expect([w.start, w.end]).toEqual([0, 15]);
  });
});
