import { afterEach, describe, expect, it } from "vitest";
import { messagesOf, setLocale } from "@/lib/i18n";
import { localTemplate, templateText } from "./templateText";

const files = import.meta.glob<string>("../../../../crates/aai-org/src/templates/**/*.rs", { query: "?raw", import: "default", eager: true });
const sources = Object.entries(files)
  .filter(([path]) => !path.endsWith("/tests.rs"))
  .map(([, text]) => text);
const mine = [...messagesOf("en")].filter(([key]) => key.startsWith("companyTemplates."));

describe("company templates in the chosen language", () => {
  afterEach(() => setLocale("en"));

  it("the English messages are the program's own words, so they are recognised", () => {
    // Every string literal of the built-in templates, with Rust's line continuations joined.
    const rust = new Set(sources.flatMap((text) => [...text.matchAll(/"((?:[^"\\]|\\[\s\S])*)"/g)].map((m) => (m[1] ?? "").replace(/\\\r?\n\s*/g, "").replace(/\\"/g, '"'))));
    expect(mine.length).toBeGreaterThan(90);
    expect(mine.filter(([, text]) => !rust.has(text as string))).toEqual([]);
  });

  it("every built-in template and department has its text here", () => {
    const known = new Set(mine.map(([, text]) => text));
    const names = sources.flatMap((text) => [...text.matchAll(/^\s*name: "([^"]+)"/gm)].map((m) => m[1] ?? ""));
    expect(names.length).toBeGreaterThan(20);
    expect(names.filter((name) => !known.has(name))).toEqual([]);
  });

  it("translates the template's text and leaves a person's own alone", async () => {
    await setLocale("pl");
    expect(templateText("Quality Assurance")).toBe("Kontrola jakości");
    expect(templateText("Quality assurance team")).toBe("Quality assurance team");
    expect(localTemplate({ name: "Game Studio", description: "Mine", departments: ["Art", "Lore"] })).toEqual({ name: "Studio gier", description: "Mine", departments: ["Grafika", "Lore"] });
  });
});
