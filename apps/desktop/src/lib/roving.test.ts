import { describe, expect, it } from "vitest";
import { rovingTarget, tabStopIndex } from "./roving";

describe("rovingTarget", () => {
  it("moves forward and back with the arrow keys and wraps at both ends", () => {
    expect(rovingTarget("ArrowRight", 0, 3)).toBe(1);
    expect(rovingTarget("ArrowDown", 2, 3)).toBe(0);
    expect(rovingTarget("ArrowLeft", 0, 3)).toBe(2);
    expect(rovingTarget("ArrowUp", 1, 3)).toBe(0);
  });

  it("goes to the ends with Home and End", () => {
    expect(rovingTarget("Home", 2, 4)).toBe(0);
    expect(rovingTarget("End", 0, 4)).toBe(3);
  });

  it("respects the orientation", () => {
    expect(rovingTarget("ArrowDown", 0, 3, "horizontal")).toBeNull();
    expect(rovingTarget("ArrowRight", 0, 3, "vertical")).toBeNull();
    expect(rovingTarget("ArrowRight", 0, 3, "horizontal")).toBe(1);
    expect(rovingTarget("ArrowDown", 0, 3, "vertical")).toBe(1);
  });

  it("lets every other key through", () => {
    expect(rovingTarget("Tab", 0, 3)).toBeNull();
    expect(rovingTarget(" ", 0, 3)).toBeNull();
    expect(rovingTarget("a", 0, 3)).toBeNull();
    expect(rovingTarget("ArrowRight", 0, 0)).toBeNull();
  });

  it("skips disabled items, including at the ends", () => {
    const disabled = (i: number) => i === 1 || i === 3;
    expect(rovingTarget("ArrowRight", 0, 4, "both", disabled)).toBe(2);
    expect(rovingTarget("ArrowRight", 2, 4, "both", disabled)).toBe(0);
    expect(rovingTarget("ArrowLeft", 0, 4, "both", disabled)).toBe(2);
    expect(rovingTarget("End", 0, 4, "both", disabled)).toBe(2);
    expect(rovingTarget("Home", 2, 4, "both", (i) => i === 0)).toBe(1);
    expect(rovingTarget("ArrowRight", 0, 2, "both", () => true)).toBeNull();
  });
});

describe("tabStopIndex", () => {
  it("is the selected item, so the group is a single Tab stop", () => {
    expect(tabStopIndex(2, 4)).toBe(2);
  });
  it("falls back to the first usable item when nothing is selected or the selection is disabled", () => {
    expect(tabStopIndex(-1, 4)).toBe(0);
    expect(tabStopIndex(9, 4)).toBe(0);
    expect(tabStopIndex(0, 4, (i) => i === 0)).toBe(1);
    expect(tabStopIndex(-1, 0)).toBe(-1);
  });
});
