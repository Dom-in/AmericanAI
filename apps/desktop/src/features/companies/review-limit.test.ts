import { describe, expect, it } from "vitest";
import { parseReviewLimit } from "./review-limit";

describe("parseReviewLimit", () => {
  it("reads empty as off", () => {
    expect(parseReviewLimit("")).toBeNull();
    expect(parseReviewLimit("  ")).toBeNull();
  });
  it("accepts whole numbers from 1 to 50", () => {
    expect(parseReviewLimit("1")).toBe(1);
    expect(parseReviewLimit(" 50 ")).toBe(50);
  });
  it("refuses anything else", () => {
    for (const bad of ["0", "51", "-3", "2.5", "five", "1e1"]) expect(parseReviewLimit(bad)).toBe("invalid");
  });
});
