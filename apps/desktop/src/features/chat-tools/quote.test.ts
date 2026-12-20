import { describe, expect, it } from "vitest";
import { QUOTE_MAX_CHARS, quoteText, splitQuote } from "./quote";

const message = (body: string, messages: string[] = ["m1"]) => ({ body, references: { tasks: [], mentions: [], messages } });

describe("quoteText", () => {
  it("trims and keeps one empty line between paragraphs", () => {
    expect(quoteText("  one\r\n\r\n\r\n\r\ntwo \n")).toBe("one\n\ntwo");
    expect(quoteText(" \n ")).toBe("");
  });

  it("cuts by characters, never through one", () => {
    const full = "😀".repeat(QUOTE_MAX_CHARS);
    expect(quoteText(full)).toBe(full);
    const cut = Array.from(quoteText(`${full}x`));
    expect(cut).toHaveLength(QUOTE_MAX_CHARS);
    expect(cut.at(-1)).toBe("…");
    expect(cut.at(-2)).toBe("😀");
  });
});

describe("splitQuote", () => {
  it("separates the passage from the answer", () => {
    expect(splitQuote(message("> one\n>\n> > two\n\nUse dev.\n\n> mine"))).toEqual({ quote: "one\n\n> two", text: "Use dev.\n\n> mine" });
  });

  it("leaves a message alone that quotes nothing", () => {
    expect(splitQuote(message("> typed by hand\n\nhello", []))).toEqual({ quote: null, text: "> typed by hand\n\nhello" });
    expect(splitQuote(message("hello"))).toEqual({ quote: null, text: "hello" });
    expect(splitQuote(message("> no answer below"))).toEqual({ quote: null, text: "> no answer below" });
  });
});
