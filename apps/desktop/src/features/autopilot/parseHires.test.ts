import { describe, expect, it } from "vitest";
import { parseHires } from "./AutopilotPanel";

describe("parseHires", () => {
  it("takes what was typed, from 0 to the ceiling", () => {
    expect(parseHires("0")).toBe(0);
    expect(parseHires("5")).toBe(5);
    expect(parseHires(" 10 ")).toBe(10);
  });

  it("refuses an empty box, more than the ceiling and anything but a whole number", () => {
    for (const text of ["", "11", "15", "-1", "2.5", "abc"]) expect(parseHires(text)).toBeNull();
  });
});
