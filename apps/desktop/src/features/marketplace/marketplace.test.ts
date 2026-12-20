/**
 * The Marketplace shell, rendered to static markup (vitest runs in node
 * without a DOM library).
 */
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { HUBS, NAV_AREAS, areaForPath, areasOfHub, hubById, hubLanding } from "@/app/nav";
import { filterCommands } from "@/lib/palette";
import { DetailHeader, InfoBlock, MarketCard } from "./components";
import { LANDING_TAB, MarketplaceShell } from "./MarketplacePage";
import { MARKETPLACE_TABS, marketplacePath, matchesQuery, sortTabs, type MarketplaceListProps, type MarketplaceTab } from "./registry";

function text(el: ReactElement): string {
  return renderToStaticMarkup(createElement(MemoryRouter, null, el))
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/\s+/g, " ")
    .trim();
}

const seen: MarketplaceListProps[] = [];
const fakeTab = (id: string, order: number): MarketplaceTab => ({
  id,
  order,
  label: () => `Tab ${id}`,
  categories: () => [
    { id: "coding", label: "Coding" },
    { id: "data", label: "Data" },
  ],
  List: (props: MarketplaceListProps) => {
    seen.push(props);
    return createElement("p", null, `list of ${id} for "${props.query}" in ${props.category ?? "all"}`);
  },
  Detail: ({ itemId }: { itemId: string }) => createElement("p", null, `detail of ${itemId}`),
});

const shell = (over: Partial<Parameters<typeof MarketplaceShell>[0]>) =>
  createElement(MarketplaceShell, {
    tabs: [fakeTab("apps", 2), fakeTab("skills", 1)],
    activeId: "apps",
    itemId: null,
    query: "",
    category: null,
    onQuery: () => {},
    onCategory: () => {},
    ...over,
  });

describe("Marketplace shell", () => {
  it("shows one search box, the tabs, the categories and the active tab's list", () => {
    const out = text(shell({ query: "git", category: "coding" }));
    expect(out).toContain("Tab apps");
    expect(out).toContain("Tab skills");
    expect(out).toContain("All categories Coding Data");
    expect(renderToStaticMarkup(createElement(MemoryRouter, null, shell({}))).match(/type="search"/g)).toHaveLength(1);
    expect(out).toContain('list of apps for "git" in coding');
  });

  it("keeps the search on every tab and says how many items match there", () => {
    const tabs = [{ ...fakeTab("apps", 1), useMatches: () => 3 }, { ...fakeTab("skills", 2), useMatches: () => null }];
    const html = renderToStaticMarkup(createElement(MemoryRouter, null, shell({ tabs, query: "git hub" })));
    expect(html).toContain('href="/marketplace/skills?q=git+hub"');
    expect(text(shell({ tabs, query: "git hub" }))).toContain("Tab apps 3 Tab skills All categories");
    expect(text(shell({ tabs, query: "" }))).toContain("Tab apps Tab skills");
  });

  it("lands on Agents, then Skills, then Apps", () => {
    expect(LANDING_TAB).toBe("agents");
    expect(MARKETPLACE_TABS.map((t) => t.id)).toEqual(["agents", "skills", "apps"]);
    for (const t of MARKETPLACE_TABS) expect(t.hint?.()).toBeTruthy();
  });

  it("ignores a category the tab does not have", () => {
    expect(text(shell({ category: "nope" }))).toContain("list of apps for \"\" in all");
  });

  it("opens an item's page", () => {
    const out = text(shell({ itemId: "github" }));
    expect(out).toContain("detail of github");
    expect(out).not.toContain("list of apps");
  });

  it("explains an unknown section and an empty build", () => {
    expect(text(shell({ activeId: "agents" }))).toContain("This section does not exist");
    expect(text(shell({ tabs: [], activeId: "skills" }))).toContain("Nothing to browse in this build");
  });

  it("orders tabs and builds paths", () => {
    expect(sortTabs([fakeTab("apps", 2), fakeTab("skills", 1)]).map((t) => t.id)).toEqual(["skills", "apps"]);
    expect(marketplacePath("apps", "a b")).toBe("/marketplace/apps/a%20b");
  });

  it("matches every word of the search", () => {
    expect(matchesQuery("", "x")).toBe(true);
    expect(matchesQuery("git issues", "GitHub", "Issues and pull requests")).toBe(true);
    expect(matchesQuery("git slack", "GitHub")).toBe(false);
  });
});

describe("shared parts", () => {
  it("cards show publisher and provenance, the item's page also the version, nothing invented", () => {
    const item = { name: "GitHub", publisher: "GitHub", provenance: "official" as const, summary: "Repos." };
    const out = text(createElement(MarketCard, { to: "/x", ...item }));
    expect(text(createElement(DetailHeader, { ...item, version: "hosted" }))).toContain("hosted");
    expect(out).toContain("Official");
    expect(text(createElement(MarketCard, { to: "/x", ...item, provenance: "unverified" }))).toContain("Unverified");
    expect(out).toContain("by GitHub");
    expect(out).not.toMatch(/\d+ (installs|downloads|stars)/i);
  });

  it("says when a fact is not published", () => {
    const out = text(createElement(InfoBlock, { rows: [{ label: "Privacy policy", value: null }, { label: "License", value: "MIT" }] }));
    expect(out).toContain("Privacy policy Not published");
    expect(out).toContain("License MIT");
  });
});

describe("navigation", () => {
  it("has its own rail icon, landing on Agents", () => {
    const ids = HUBS.map((h) => h.id);
    expect(ids.indexOf("marketplace")).toBe(ids.indexOf("resources") + 1);
    expect(ids.indexOf("insight")).toBe(ids.indexOf("marketplace") + 1);
    expect(areasOfHub("marketplace").map((a) => a.path)).toEqual(["/marketplace/agents", "/marketplace/skills", "/marketplace/apps"]);
    expect(hubLanding("marketplace").path).toBe("/marketplace/agents");
    expect(areaForPath("/marketplace/apps/github")?.id).toBe("marketplaceApps");
  });

  it("is found by the palette words", () => {
    const commands = NAV_AREAS.map((a) => ({ title: a.label, keywords: a.keywords, hint: hubById(a.hub).label, section: "Go to", path: a.path }));
    for (const word of ["marketplace", "plugins", "skills", "apps"]) {
      expect(filterCommands(commands, word).some((c) => c.path.startsWith("/marketplace"))).toBe(true);
    }
  });
});
