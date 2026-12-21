import { describe, expect, it } from "vitest";
import { t } from "@/lib/i18n";
import { cutOffAt } from "./logic";

describe("cutOffAt", () => {
  const cuts = [
    { step: 2, output_tokens: 8192 },
    { step: 5, output_tokens: null },
  ];
  it("finds the step's cut-off and nothing for other steps", () => {
    expect(cutOffAt(cuts, 2)).toEqual({ step: 2, output_tokens: 8192 });
    expect(cutOffAt(cuts, 5)?.output_tokens).toBeNull();
    expect(cutOffAt(cuts, 3)).toBeUndefined();
    expect(cutOffAt(undefined, 2)).toBeUndefined();
  });
  it("says it in plain words", () => {
    expect(t("cappedOutput.cutOffAt", { tokens: "8,192" })).toContain("8,192");
    expect(t("cappedOutput.cutOff")).not.toBe("cappedOutput.cutOff");
    expect(t("cappedOutput.mayBeIncomplete")).not.toBe("cappedOutput.mayBeIncomplete");
  });
});
