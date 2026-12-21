import { describe, expect, it } from "vitest";
import css from "./chatgpt-sign-in.css?raw";

/** The declarations of the rule whose selector list is exactly `selector`. */
function rule(selector: string): string | undefined {
  const clean = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of clean.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1]!.trim() === selector) return m[2]!.replace(/\s+/g, " ").trim();
  }
  return undefined;
}

describe("the ChatGPT sign-in button", () => {
  it("changes on hover, as its neighbours do", () => {
    const rest = rule(".chatgpt-continue.btn");
    const hover = rule('.chatgpt-continue.btn:hover:not(:disabled, [aria-disabled="true"])');
    expect(rest).toBeDefined();
    expect(hover).toMatch(/background:/);
    expect(hover).not.toBe(rest);
  });
});
