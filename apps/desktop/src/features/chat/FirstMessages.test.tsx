import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";
import conversation from "./Conversation.tsx?raw";
import { FirstMessages } from "./FirstMessages";
import { FIRST_MESSAGES, FIRST_MESSAGE_SETS, firstMessageSet, withChoice } from "./openers";

describe("which first messages suit a job", () => {
  it.each([
    ["Head Writer", "write"],
    ["API Documentation Writer", "write"],
    ["Marketing Specialist", "write"],
    ["Test Writer", "test"],
    ["Security Auditor", "test"],
    ["Code Reviewer", "code"],
    ["Lua & Resource Scripter", "code"],
    ["Graphics Programmer", "code"],
    ["DevOps Engineer", "code"],
    ["UX Researcher", "research"],
    ["Peer Reviewer", "research"],
    ["UI Designer", "design"],
    ["Data Scientist", "numbers"],
    ["Market Analyst", "research"],
    ["Chief Executive Officer", "lead"],
    ["Director of Design", "lead"],
    ["Shop Manager", "customers"],
    ["Customer Care Lead", "customers"],
    ["Study Coach", "study"],
    ["Composer", "general"],
    ["Juggler", "general"],
    ["", "general"],
    ["Kierowniczka projektu", "lead"],
    ["Obsługa klienta", "customers"],
    ["Księgowa", "numbers"],
    ["ksiegowy", "numbers"],
    ["Inżynier oprogramowania", "code"],
    ["Geschäftsführung", "lead"],
    ["Diseñadora", "design"],
    ["Rédactrice", "write"],
    ["Дизайнер", "design"],
    ["Керівник проєкту", "lead"],
  ])("%s: %s", (title, set) => expect(firstMessageSet(title)).toBe(set));

  it("matches the start of words only", () => {
    expect(firstMessageSet("Contest Judge")).toBe("general");
    expect(firstMessageSet("Building Caretaker")).toBe("general");
  });
});

describe("the message box after a choice", () => {
  it("is filled, never replacing what the owner typed", () => {
    expect(withChoice("", "One", null)).toBe("One");
    expect(withChoice("  \n", "One", null)).toBe("One");
    expect(withChoice("My words", "One", null)).toBe("My words\n\nOne");
    expect(withChoice("One and more", "Two", "One")).toBe("One and more\n\nTwo");
    expect(withChoice("One", "Two", "One"), "an unchanged choice gives way").toBe("Two");
  });
});

describe("FirstMessages", () => {
  it("shows three real buttons and says that nothing is sent", () => {
    const html = renderToStaticMarkup(<FirstMessages title="Copywriter" onChoose={() => {}} />);
    expect(html.match(/<button type="button"/g)).toHaveLength(3);
    expect(html).toContain("Write a short post about our company");
    expect(html).toContain("You press Send");
  });

  it("has every message in every language, each one different", async () => {
    for (const { code } of LOCALES) {
      await loadLocale(code);
      const texts = FIRST_MESSAGE_SETS.flatMap((set) => FIRST_MESSAGES.map((n) => messagesOf(code).get(`firstMessages.${set}.${n}`)));
      expect(new Set(texts).size, code).toBe(FIRST_MESSAGE_SETS.length * FIRST_MESSAGES.length);
      expect(texts, code).not.toContain(undefined);
    }
  });

  it("asks for nothing that needs a right, a folder or an account", async () => {
    for (const { code } of LOCALES) {
      const texts = FIRST_MESSAGE_SETS.flatMap((set) => FIRST_MESSAGES.map((n) => messagesOf(code).get(`firstMessages.${set}.${n}`))).join(" ");
      expect(texts, code).not.toMatch(/repositor|github|pull request|internet|https?:|e-?mail/i);
    }
  });

  it("choosing never sends, and the guided start keeps its own set", () => {
    const choose = /const choose = [\s\S]*?\n {2}};/.exec(conversation)?.[0] ?? "";
    expect(choose).toContain("setDraft(");
    expect(choose).not.toMatch(/submit|send/);
    expect(conversation).toMatch(/starter \? <FirstJobs[^:]*: <Opening/);
  });
});
