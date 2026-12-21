import { describe, expect, it } from "vitest";
import { failureCopy } from "./failures";

describe("failureCopy", () => {
  it("does not blame a saved key when OpenAI refuses the ChatGPT plan", () => {
    for (const said of ["cannot be used in other apps (subscription_sharing_user_not_eligible)", "OpenAI does not allow the ChatGPT plan here: region not supported"]) {
      const copy = failureCopy("auth", said);
      expect(copy.title).toContain("OpenAI does not let this ChatGPT account");
      expect(copy.advice).toContain("a free key");
    }
    expect(failureCopy("auth", "invalid key").advice).toContain("saved key");
  });

  it("never suggests another account when a ChatGPT plan is at its limit", () => {
    const copy = failureCopy("quota_exhausted", "OpenAI says a usage limit was reached (subscription_sharing_usage_limit_exceeded)");
    expect(copy.title).toBe("Usage limit reached");
    expect(copy.advice).toContain("does not allow switching accounts");
  });
});
