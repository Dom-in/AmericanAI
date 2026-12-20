/**
 * Contrast of the colour tokens, read from styles/tokens.css itself so a changed value is
 * checked the moment it changes. WCAG 2.2: text 4.5:1 (1.4.3), graphics 3:1 (1.4.11).
 */
import { describe, expect, it } from "vitest";
import { ACCENTS } from "@/lib/api";
import css from "@/styles/tokens.css?raw";

/** The hex custom properties declared in the first block whose selector list contains `selector`. */
function block(selector: string): Record<string, string> {
  const re = /([^{}]+)\{([^{}]*)\}/g;
  for (const m of css.matchAll(re)) {
    const selectors = (m[1] ?? "").replace(/\/\*[\s\S]*?\*\//g, "").split(",").map((s: string) => s.trim());
    if (!selectors.includes(selector)) continue;
    const vars: Record<string, string> = {};
    for (const d of (m[2] ?? "").matchAll(/(--[\w-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) vars[d[1]!] = d[2]!.toLowerCase();
    return vars;
  }
  throw new Error(`no block for ${selector}`);
}

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
}

const themes = { dark: block('[data-theme="dark"]'), light: block('[data-theme="light"]') };
const surfaces = ["--bg-chrome", "--bg-app", "--bg-surface", "--bg-raised", "--bg-hover", "--bg-selected"] as const;

describe.each(Object.entries(themes))("%s theme", (_name, t) => {
  it.each(["--text", "--text-muted", "--text-faint", "--info", "--ok", "--warn", "--danger"])("%s reads at 4.5:1 on every surface", (token) => {
    for (const bg of surfaces) expect(contrast(t[token]!, t[bg]!), `${token} on ${bg}`).toBeGreaterThanOrEqual(4.5);
  });

  it("keeps muted and faint text visibly apart", () => {
    const ratio = contrast(t["--text-muted"]!, t["--bg-surface"]!) / contrast(t["--text-faint"]!, t["--bg-surface"]!);
    expect(ratio).toBeGreaterThan(1.4);
  });

  it("gives input edges 3:1 against the surface", () => {
    expect(contrast(t["--border-input"]!, t["--bg-surface"]!)).toBeGreaterThanOrEqual(3);
  });
});

describe("accents", () => {
  const accents = [...new Set([...css.matchAll(/^\[data-accent="(\w+)"\]/gm)].map((m) => m[1]!))];

  it("lists every accent", () => expect(accents).toEqual([...ACCENTS]));

  describe.each(accents)("%s", (accent) => {
    const base = block(`[data-accent="${accent}"]`);
    const light = { ...base, ...block(`[data-theme="light"][data-accent="${accent}"]`) };
    it.each([
      ["dark", themes.dark, base],
      ["light", themes.light, light],
    ] as const)("%s: text on fills and bubbles, and accent text hold 4.5:1", (_name, t, a) => {
      expect(contrast(a["--accent"]!, a["--on-accent"]!), "on accent").toBeGreaterThanOrEqual(4.5);
      expect(contrast(a["--accent-hover"]!, a["--on-accent"]!), "on accent hover").toBeGreaterThanOrEqual(4.5);
      expect(contrast(a["--bubble-own"] ?? a["--accent"]!, a["--on-bubble-own"] ?? a["--on-accent"]!), "own bubble").toBeGreaterThanOrEqual(4.5);
      // The fill is also a graphic: switch tracks, selected marks (1.4.11).
      expect(contrast(a["--accent"]!, t["--bg-surface"]!), "fill").toBeGreaterThanOrEqual(3);
      for (const bg of surfaces) expect(contrast(a["--accent-text"]!, t[bg]!), `accent text on ${bg}`).toBeGreaterThanOrEqual(4.5);
    });
  });
});

describe("chat tokens", () => {
  it.each(Object.entries(themes))("%s: every text tier reads on an employee's bubble", (_name, t) => {
    for (const text of ["--text", "--text-muted", "--text-faint"]) expect(contrast(t[text]!, t["--bubble-peer"]!), text).toBeGreaterThanOrEqual(4.5);
  });
});

describe.each([
  ["dark", '[data-contrast="more"]'],
  ["light", '[data-theme="light"][data-contrast="more"]'],
] as const)("more contrast, %s", (name, selector) => {
  const t = { ...themes[name], ...block(selector) };
  it("puts every text tier at 7:1 (WCAG AAA) on every surface", () => {
    for (const token of ["--text", "--text-muted", "--text-faint"])
      for (const bg of surfaces) expect(contrast(t[token]!, t[bg]!), `${token} on ${bg}`).toBeGreaterThanOrEqual(7);
  });
  it("gives borders and input edges 3:1 against the surface", () => {
    expect(contrast(t["--border-input"]!, t["--bg-surface"]!)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(t["--border"]!, t["--bg-surface"]!)).toBeGreaterThanOrEqual(3);
  });
});

describe("light theme elevation", () => {
  it("never draws raised surfaces darker than the surface, and hover differs from sunken", () => {
    const t = themes.light;
    expect(luminance(t["--bg-raised"]!)).toBeGreaterThanOrEqual(luminance(t["--bg-surface"]!));
    expect(t["--bg-hover"]).not.toBe(t["--bg-sunken"]);
  });
});

describe("monogram tiles", () => {
  const root = block(":root");
  const tiles = Object.entries(root).filter(([k]) => k.startsWith("--tile-"));
  const accents = new Set(css.match(/--accent:\s*#[0-9a-fA-F]{6}/g)?.map((d: string) => d.slice(-7).toLowerCase()));

  it("hold 4.5:1 under white initials and never equal an accent", () => {
    expect(tiles).toHaveLength(6);
    for (const [name, hex] of tiles) {
      expect(contrast(hex, "#ffffff"), name).toBeGreaterThanOrEqual(4.5);
      expect(accents.has(hex), `${name} equals an accent`).toBe(false);
    }
  });
});
