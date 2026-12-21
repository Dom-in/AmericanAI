import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { modelReason } from "./modelReasons";

describe("why a model was proposed or refused", () => {
  afterEach(() => setLocale("en"));

  it("says a proposal's reasons in plain words, part by part", () => {
    expect(modelReason("Unrated tier; on this computer, Ollama; runs locally, no per-token charge")).toBe("Not rated yet; on this computer, Ollama; runs here, no charge for use");
    expect(modelReason("Strong tier; any of 2 openai accounts; $0.50 in / $1.50 out per million tokens; same provider as step 1")).toBe(
      "Strong model; any openai account (2 connected); $0.50 for reading and $1.50 for writing a million tokens; same AI service as step 1",
    );
  });

  it("keeps the last line whole, and leaves eligibility to its own texts", () => {
    expect(modelReason("if every block above fails, Ada waits and asks you; never a weaker model")).toBe("If every step above fails, Ada waits and asks you; never a weaker model.");
    expect(modelReason("m/x is Light; a ceo needs Frontier or better")).toBe("You rated it Light; this position needs at least Frontier.");
    expect(modelReason("the connection is not ready (needs sign in); m/x is Light; a ceo needs Frontier or better; this job needs a strong model or better; this one is Light")).toBe(
      "The account is not ready. You rated it Light; this position needs at least Frontier. This job needs a Strong model or better; this one is rated Light",
    );
  });

  it("recognises every sentence the program can write", async () => {
    await setLocale("pl");
    const all = [
      "Frontier tier (allowed by your override)",
      "Unrated tier (allowed by your override)",
      "account Work",
      "42 of 50 reviewed tasks accepted first time (84%), 6 change requests, 2 failures",
      "only 3 reviews so far",
      "free tier",
      "included in your subscription",
      "price unknown (not counted as free)",
      "a different provider from the steps above",
      "local model, kept last for a director",
      "No connected model is eligible for this manager; Ada will wait and ask you rather than use a weaker model.",
      "1 model across 1 provider, best quality first; ends by asking you.",
      "3 models across 2 providers, lowest cost first; ends by asking you.",
      "openai/gpt is Light; a ceo needs Strong or better",
      "openai/gpt is not offered by any connected account",
      "Ada uses tools, and openai/gpt failed the tool-use probe",
      "Ada uses tools, and the catalogue reports no tool use for openai/gpt",
      "a ceo plans work, and openai/gpt failed the structured-output probe",
      "Ada needs image input, and the catalogue does not report it for openai/gpt",
      "openai/gpt lost the start of a 32000-token prompt in the probe (usable: 8000); a ceo needs 32000",
      "openai/gpt has a 8000-token context window; a ceo needs 32000",
      "no context window is reported for openai/gpt; a ceo needs 32000 tokens",
      "this account is not connected any more; pick another one",
      "this account is not on this computer; use a normal Try block",
      "the connection is not ready (needs sign in)",
      "this job needs a strong model or better; this one is Unrated",
      "The sign-in or key is missing or was rejected.",
      "The usage limit or credit is used up for now.",
      "The model is not in the latest listing, or the service is down.",
      "The connection is turned off.",
    ];
    for (const s of all) expect(modelReason(s), s).not.toMatch(/\b(tier|provider|the|model or better|connected|reviews)\b/);
  });

  it("shows text it does not know as it is", () => {
    expect(modelReason("Something new; account Work")).toBe("Something new; account Work");
  });
});
