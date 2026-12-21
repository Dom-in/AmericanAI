import { describe, expect, it } from "vitest";
import base from "@/styles/base.css?raw";
import marketplace from "@/features/marketplace/marketplace.css?raw";

// Every stylesheet in the app, as text.
const sheets = import.meta.glob(["/src/**/*.css"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;

/** Selectors of rules that underline links at rest (not only on hover or focus). */
function restingUnderlines(css: string): string[] {
  const out: string[] = [];
  const clean = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of clean.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!/text-decoration(-line)?:\s*underline/.test(m[2]!)) continue;
    for (const sel of m[1]!.split(",").map((s) => s.trim())) {
      if (!/:hover|:focus|@media/.test(sel)) out.push(sel);
    }
  }
  return out;
}

describe("link underlines", () => {
  it("found the stylesheets", () => {
    expect(Object.keys(sheets).length).toBeGreaterThan(5);
    expect(base.length).toBeGreaterThan(1000);
  });

  it("underlines links in running text: paragraphs, Markdown and .prose", () => {
    const sel = restingUnderlines(base);
    expect(sel).toContain("p a:not(.btn)");
    expect(sel).toContain(".prose a:not(.btn)");
    expect(sel).toContain(".md a");
    expect(sel).toContain(".prose-link");
  });

  it("never underlines link lists, cards, rows, meta or table cells at rest", () => {
    // These links are the item itself (Today panel, board cards, feeds, rows): underline on hover and focus only.
    const control = /(^|\s|>)(li|dd|dt|td|th)\s+(a|\.link-btn)\b|(^|\s)(li|dd|td)\s*>\s*a\b/;
    for (const [file, css] of Object.entries(sheets)) {
      for (const sel of restingUnderlines(css)) expect(`${file}: ${sel}`).not.toMatch(control);
    }
  });

  it("still underlines every link on hover and on keyboard focus", () => {
    expect(base).toMatch(/a:where\(:hover\)\s*\{\s*text-decoration:\s*underline/);
    // A plain `a:hover` would beat every single class that says "no underline" (tabs, cards, rail).
    expect(base).not.toMatch(/(^|\s)a:hover/);
    expect(base).toMatch(/a:focus-visible,\s*\.link-btn:focus-visible\s*\{\s*text-decoration:\s*underline/);
  });

  it("does not underline the Marketplace's tabs, cards and Back link on hover", () => {
    // One class loses against a:hover, so the selectors must keep the element name.
    const rule = /([^{}]*)\{\s*text-decoration:\s*none;\s*\}/g;
    const quiet = [...marketplace.matchAll(rule)].map((m) => m[1]!).join();
    for (const sel of ["a.market-tab:hover", "a.market-card-link:hover", "a.market-back:hover"]) expect(quiet).toContain(sel);
  });
});
