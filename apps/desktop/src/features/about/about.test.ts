import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { SystemInfo } from "@/lib/api";
import { AboutPanel } from "./AboutPanel";
import { NoticesView } from "./NoticesDialog";
import { logoRulesUrl, sourceUrl } from "./links";
import { filterPackages, loadLicence, type NoticePackage } from "./notices";

const render = (el: ReactElement) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, el));
const system = { app_version: "9.8.7", tauri_version: "2", os: "windows", arch: "x86_64", debug_build: false } as SystemInfo;
const pkg = (name: string, licence: string): NoticePackage => ({ from: "Rust", name, version: "1.0.0", licence, authors: [], url: `https://crates.io/crates/${name}/1.0.0`, texts: [0] });

describe("Settings > About", () => {
  it("shows what the AGPL asks for, and the source code of this very version", () => {
    const html = render(createElement(AboutPanel, { system }));
    expect(html).toContain("Version 9.8.7");
    expect(html).toContain("Copyright © 2026 Dom-in");
    expect(html).toContain("GNU Affero General Public License, version 3 (AGPL-3.0-only)");
    expect(html).toContain("None, as far as the law allows.");
    expect(html).toContain('href="https://github.com/Domin-Studio/RivoBot/tree/v9.8.7"');
    expect(html).toContain('href="https://github.com/Domin-Studio/RivoBot/blob/main/LICENSING.md"');
  });

  it("keeps the legal lines and the links while the version is not known", () => {
    const html = render(createElement(AboutPanel, { system: undefined }));
    expect(html).toContain("Copyright © 2026 Dom-in");
    expect(html).toContain("AGPL-3.0-only");
    expect(html).toContain('href="https://github.com/Domin-Studio/RivoBot"');
  });

  it("opens every web page outside the app", () => {
    const html = render(createElement(AboutPanel, { system })) + render(createElement(NoticesView, { notices: null, logoRules: logoRulesUrl("1.0.0", false) }));
    const links = html.match(/<a [^>]*>/g) ?? [];
    expect(links).toHaveLength(3);
    for (const link of links) expect(link).toMatch(/href="https:.*target="_blank"|target="_blank".*href="https:/);
  });

  it("does not point a development build at a tag that does not exist", () => {
    expect(sourceUrl("9.8.7", true)).toBe("https://github.com/Domin-Studio/RivoBot");
    expect(logoRulesUrl("9.8.7", true)).toContain("/blob/main/");
  });

  it("carries the whole licence inside the app", async () => {
    const text = await loadLicence();
    expect(text).toContain("GNU AFFERO GENERAL PUBLIC LICENSE");
    expect(text).toContain("END OF TERMS AND CONDITIONS");
  });
});

describe("licences of other software", () => {
  const packages = [pkg("serde", "MIT OR Apache-2.0"), pkg("cssparser", "MPL-2.0")];

  it("finds packages by name or licence", () => {
    expect(filterPackages(packages, " ").length).toBe(2);
    expect(filterPackages(packages, "mpl").map((p) => p.name)).toEqual(["cssparser"]);
    expect(filterPackages(packages, "apache SERDE").map((p) => p.name)).toEqual(["serde"]);
    expect(filterPackages(packages, "nothing")).toEqual([]);
  });

  it("lists the packages without putting a megabyte of texts on the page", () => {
    const html = render(createElement(NoticesView, { notices: { packages, texts: ["the long text"] }, logoRules: "https://example.com" }));
    expect(html).toContain("2 packages");
    expect(html).toContain("cssparser");
    expect(html).not.toContain("the long text");
  });

  it("says so when the build has no list, and still names what our licence does not cover", () => {
    const html = render(createElement(NoticesView, { notices: null, logoRules: "https://example.com" }));
    expect(html).toContain("The list is not in this development build");
    expect(html).toContain("pnpm notices");
    expect(html).toContain("Marketplace");
  });
});
