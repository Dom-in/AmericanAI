import { describe, expect, it } from "vitest";
import { detailsAreForeign, localSummary, ownSkillSummaries } from "./localized";

const app = { summary: "Search, read and send mail in Gmail.", summaries: { pl: "Wyszukiwanie, czytanie i wysyłanie poczty w Gmailu." } };

describe("marketplace text in the chosen language", () => {
  it("shows the translated summary, and English when there is none", () => {
    expect(localSummary(app, "pl")).toBe("Wyszukiwanie, czytanie i wysyłanie poczty w Gmailu.");
    expect(localSummary(app, "en")).toBe(app.summary);
    expect(localSummary(app, "de")).toBe(app.summary);
    expect(localSummary({ summary: "Only English." }, "pl")).toBe("Only English.");
    expect(localSummary({ summary: "Blank.", summaries: { pl: "  " } }, "pl")).toBe("Blank.");
  });

  it("notes that details are in English in every language but English", () => {
    expect(detailsAreForeign("en")).toBe(false);
    expect(detailsAreForeign("uk")).toBe(true);
  });

  it("maps AmericanAI's own skills to their translated summary", () => {
    const items = [
      { package_id: "americanai.builtin", skill: "email-draft", summary: "Use when…", summaries: { pl: "Gdy trzeba napisać e-mail." } },
      { package_id: "someone.pack", skill: "other", summary: "Use when…" },
      { package_id: "agents.pack", skill: null, summary: "Agents", summaries: { pl: "Agenci" } },
    ];
    expect([...ownSkillSummaries(items, "pl")]).toEqual([["americanai.builtin/email-draft", "Gdy trzeba napisać e-mail."]]);
    expect(ownSkillSummaries(items, "en").size).toBe(0);
  });
});
