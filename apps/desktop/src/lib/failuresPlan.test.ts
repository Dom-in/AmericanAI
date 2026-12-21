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
});
