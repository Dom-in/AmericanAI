import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { plansNotFor, providerNote } from "./providerNotes";

afterEach(() => setLocale("en"));

describe("what an AI service is", () => {
  it("is told in the chosen language, and an untranslated one as the catalogue has it", async () => {
    await setLocale("pl");
    expect(providerNote({ kind: "ollama", notes: "Local models served by Ollama." })).toContain("na tym komputerze");
    expect(providerNote({ kind: "new_service", notes: "Hosts {open} models." })).toBe("Hosts {open} models.");
    expect(plansNotFor({ kind: "zai", plans_not_to_use: "GLM Coding Plan keys" })).toContain("tylko dla oficjalnie");
    expect(plansNotFor({ kind: "zai", plans_not_to_use: null })).toBeNull();
  });
});
