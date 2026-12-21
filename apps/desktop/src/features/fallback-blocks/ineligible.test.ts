import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { ineligibleText } from "./ineligible";

afterEach(() => setLocale("en"));

// As aai-staffing's eligibility.rs writes them, joined by check.rs.
const LOCAL =
  "lm_studio/qwen has no tier yet; a ceo needs a rated model of at least Frontier (or your explicit override); New ceo uses tools, and the catalogue does not report tool use for lm_studio/qwen; a ceo plans work, and the catalogue does not report structured output for lm_studio/qwen; no context window is reported for lm_studio/qwen; a ceo needs 64000 tokens";

describe("ineligibleText", () => {
  it("says every reason in the owner's language and where to enter what is not known", async () => {
    await setLocale("pl");
    const text = ineligibleText(LOCAL);
    expect(text).toBe(
      "Nie ma jeszcze twojej oceny. Nie wiadomo, czy umie używać narzędzi, a to stanowisko tego wymaga. Nie wiadomo, czy umie odpowiadać w ustalonym formacie, a wymaga tego planowanie. Nie wiadomo, ile tekstu czyta naraz; to stanowisko wymaga 64\u00a0000 tokenów. Jeśli wiesz, co ten model potrafi, wpisz to na stronie Modele AI.",
    );
  });

  it("does not send the owner to AI Models for what is known", () => {
    expect(ineligibleText("m/x is Light; a ceo needs Frontier or better; m/x has a 8000-token context window; a ceo needs 64000")).toBe("You rated it Light; this position needs at least Frontier. It can read 8,000 tokens at once; this position needs 64,000.");
    expect(ineligibleText("m/x failed the tool-use probe and more")).not.toContain("AI Models");
  });

  it("leaves a reason it does not know as it is", () => {
    expect(ineligibleText("sign in again")).toBe("sign in again");
  });
});
