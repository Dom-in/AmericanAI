/** Bundled logos: every file is recorded, unchanged and harmless, and every app has a picture. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import catalogue from "../../../../../../crates/aai-app/data/apps.json";
import record from "../../../../../../docs/integrations/LOGOS.md?raw";
import artCss from "../art.css?raw";
import type { AppCategory } from "@/lib/api-apps";
import { AppLogo } from "./AppLogo";
import { appGlyph, LISTED_APPS } from "./glyphs";
import { logoOf, logosFrom, tileHue } from "./logos";

const files = import.meta.glob<string>("./logos/*", { query: "?raw", import: "default", eager: true });
const entries = Object.entries(files).map(([path, source]) => ({ name: path.split("/").pop() as string, source }));
const html = (id: string, name: string, category: AppCategory = "other") => renderToStaticMarkup(createElement(AppLogo, { id, name, category }));

async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** What an untrusted SVG must not contain. `xmlns` addresses are names, not links, so they are allowed. */
function problems(svg: string): string[] {
  const rules: [string, RegExp][] = [
    ["script", /<\s*script/i],
    ["event handler", /\son[a-z]+\s*=/i],
    ["embedded content", /<\s*(?:foreignObject|iframe|image|use|a|animate|set)\b/i],
    ["link", /\b(?:href|src)\s*=/i],
    ["style import", /@import/i],
    ["outside address", /url\(\s*["']?(?!#)/i],
    ["address", /(?:javascript|data|https?):/i],
    ["document type or entity", /<!\s*(?:DOCTYPE|ENTITY)/i],
  ];
  const body = svg.replace(/<!--[\s\S]*?-->/g, "").replace(/\sxmlns(?::xlink)?="http:\/\/www\.w3\.org\/[^"]*"/g, "");
  return rules.filter(([, re]) => re.test(body)).map(([name]) => name);
}

describe("bundled logo files", () => {
  it("has files, all SVG and small", () => {
    expect(entries.length).toBeGreaterThan(0);
    for (const { name, source } of entries) {
      expect(name).toMatch(/^[a-z0-9-]+(\.(light|dark))?\.svg$/);
      expect(source.length, name).toBeLessThan(40 * 1024);
    }
  });

  it("contain no scripts, style imports or links", () => {
    for (const { name, source } of entries) expect(problems(source), name).toEqual([]);
  });

  it("the check itself catches bad files", () => {
    expect(problems('<svg onload="x()"/>')).toEqual(["event handler"]);
    expect(problems("<svg><script>1</script></svg>")).toEqual(["script"]);
    expect(problems('<svg><image href="https://example.com/a.png"/></svg>')).toEqual(["embedded content", "link", "address"]);
    expect(problems('<svg><path fill="url(https://example.com/a)"/></svg>')).toEqual(["outside address", "address"]);
    expect(problems('<svg><style>@import "a.css";</style></svg>')).toEqual(["style import"]);
    expect(problems('<svg><path fill="url(#a)"/></svg>')).toEqual([]);
  });

  it("are recorded in LOGOS.md with the SHA-256 of the unchanged file", async () => {
    for (const { name, source } of entries) {
      const row = record.split("\n").find((l) => l.startsWith(`| \`${name}\``));
      expect(row, name).toBeDefined();
      expect(row, name).toContain(await sha256(source));
      expect(record, name).toContain(`| \`${name.split(".")[0]}\` |`);
    }
  });

  it("belong to an app in the catalogue and come as a whole pair", () => {
    const ids = new Set(catalogue.apps.map((a) => a.id));
    for (const { name } of entries) {
      const id = name.split(".")[0] as string;
      expect(ids.has(id), name).toBe(true);
      expect(logoOf(id), name).not.toBeNull();
    }
  });
});

describe("an app's picture", () => {
  it("every app in the catalogue has one", () => {
    for (const a of catalogue.apps) expect(html(a.id, a.name, a.category as AppCategory), a.id).toMatch(logoOf(a.id) ? /<img class="market-art/ : /market-tile[^>]*><svg/);
  });

  it("icons are listed only for apps that exist and have no logo", () => {
    const ids = new Set(catalogue.apps.map((a) => a.id));
    for (const id of LISTED_APPS) {
      expect(ids.has(id), id).toBe(true);
      expect(logoOf(id), id).toBeNull();
    }
  });

  it("an unknown app gets its category's icon, always in the same colour", () => {
    expect(appGlyph("brand-new-app", "finance")).toBe(appGlyph("another-new-app", "finance"));
    expect(appGlyph("brand-new-app", "finance")).not.toBe(appGlyph("brand-new-app", "coding"));
    expect(appGlyph("constructor", "not-a-category" as AppCategory)).toBe(appGlyph("x", "other"));
    expect(html("brand-new-app", "Newcomer")).toBe(html("brand-new-app", "Newcomer"));
    for (const id of ["a", "slack", "notion", "żółw"]) expect(tileHue(id)).toBeLessThan(6);
  });

  it("uses the owner's light and dark versions on the right theme", () => {
    const out = html("github", "GitHub");
    expect(out).toContain("market-logo-light");
    expect(out).toContain("market-logo-dark");
    expect(html("telegram", "Telegram").match(/<img/g)).toHaveLength(1);
    expect(artCss).toMatch(/\[data-theme="dark"\] \.market-logo-light,\s*\[data-theme="light"\] \.market-logo-dark \{\s*display: none/);
  });

  it("ignores half a pair", () => {
    expect(logosFrom({ "./logos/x.dark.svg": "d" }).size).toBe(0);
    expect(logosFrom({ "./logos/x.dark.svg": "d", "./logos/x.light.svg": "l" }).get("x")).toEqual({ dark: "d", light: "l" });
    expect(logosFrom({ "./logos/y.svg": "u" }).get("y")).toEqual({ dark: "u", light: "u" });
  });
});
