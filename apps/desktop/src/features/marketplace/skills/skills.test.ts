/**
 * The Skills tab, rendered to static markup (vitest runs in node without a
 * DOM library), and its pure helpers.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { MarketItem, Marketplace } from "./api";
import { byCategory, featuredItems, filterItems, provenanceOf, widens } from "./logic";
import { SkillDetailView } from "./SkillDetail";
import { SkillsListView } from "./SkillsList";
import { PlacementList } from "./WhoHasIt";
import { tab } from "./tab";

function text(el: ReactElement): string {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false } } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, el)))
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}

const none = { tools: [], network_hosts: [], filesystem: [], scripts: false };

function builtin(skill: string, over: Partial<MarketItem> = {}): MarketItem {
  return {
    key: `builtin:${skill}`,
    package_id: "americanai.starter-skills",
    skill,
    name: skill.replace(/-/g, " "),
    summary: `Use when you need ${skill}.`,
    description: `Does ${skill}. Use when you need ${skill}.`,
    category: "productivity",
    publisher: "AmericanAI",
    official: true,
    impersonation: false,
    featured: false,
    never: "Never sends anything.",
    requires_apps: [],
    permissions: none,
    network_hosts: [],
    skills: [skill],
    agents: [],
    version: "1.1.0",
    updated: null,
    origin: { kind: "built_in" },
    trust: { state: "official" },
    state: { state: "available" },
    update: null,
    pending_diff: null,
    ...over,
  };
}

function listed(id: string, over: Partial<MarketItem> = {}): MarketItem {
  return builtin(id, {
    key: `src:${id}`,
    package_id: id,
    skill: null,
    publisher: "Acme Ltd",
    official: false,
    category: "coding",
    permissions: null,
    origin: { kind: "source", source_id: "s1", name: "Acme", location: "https://github.com/acme/skills" },
    trust: { state: "not_checked", publisher_key: null },
    ...over,
  });
}

/** An official skill that is downloaded on request. */
function official(skill: string, over: Partial<MarketItem> = {}): MarketItem {
  return builtin(skill, {
    key: `official:${skill}`,
    package_id: `americanai.market.${skill}`,
    origin: { kind: "official", url: `https://github.com/Dom-in/AmericanAI/tree/abc/marketplace/skills/${skill}` },
    ...over,
  });
}

function market(items: MarketItem[]): Marketplace {
  const builtins = items.filter((i) => i.origin.kind === "built_in");
  return {
    essentials: { package_id: "americanai.starter-skills", version: "1.1.0", skills: builtins.map((i) => i.skill as string), added: builtins.filter((i) => i.state.state === "added").length },
    items,
    sources: [],
  };
}

describe("Skills tab helpers", () => {
  it("only built-ins are featured or official", () => {
    const fake = listed("acme.fake", { featured: true, official: true, publisher: "AmericanAI", impersonation: true });
    const official = builtin("meeting-actions", { featured: true });
    const items = [official, builtin("runbook"), fake];
    expect(featuredItems(items).map((i) => i.key)).toEqual(["builtin:meeting-actions"]);
    expect(provenanceOf(official)).toBe("official");
    expect(provenanceOf(fake)).toBe("unverified");
    expect(provenanceOf(listed("acme.tools", { trust: { state: "trusted", publisher: "Acme" } }))).toBe("community");
  });

  it("filters by query and category and groups in category order", () => {
    const items = [builtin("weekly-report"), listed("acme.lint"), builtin("test-plan", { category: "coding" })];
    expect(filterItems(items, "weekly", null).map((i) => i.key)).toEqual(["builtin:weekly-report"]);
    expect(filterItems(items, "", "coding")).toHaveLength(2);
    expect(byCategory(items).map((g) => g.category)).toEqual(["productivity", "coding"]);
    expect(byCategory([listed("x", { category: "astrology" })]).map((g) => g.category)).toEqual(["other"]);
  });

  it("an update that names new hosts or permissions widens", () => {
    expect(widens(listed("a", { update: { version: "2.0.0", permissions_added: none, hosts_added: [] } }))).toBe(false);
    expect(widens(listed("a", { update: { version: "2.0.0", permissions_added: none, hosts_added: ["api.example.com"] } }))).toBe(true);
    expect(widens(listed("a", { update: { version: "2.0.0", permissions_added: { ...none, tools: ["fs.write"] }, hosts_added: [] } }))).toBe(true);
  });

  it("registers as the Skills tab with every category", () => {
    expect(tab.id).toBe("skills");
    expect(tab.categories().map((c) => c.id)).toContain("data-analytics");
    expect(tab.Detail).toBeDefined();
  });
});

describe("Skills tab", () => {
  it("shows the Essentials pack and featured built-ins, then the others", () => {
    const out = text(createElement(SkillsListView, { market: market([builtin("meeting-actions", { featured: true }), builtin("release-notes", { category: "documents", requires_apps: ["github"] })]), query: "", category: null }));
    expect(out).toContain("Featured");
    expect(out).toContain("AmericanAI Essentials");
    expect(out).toContain("Add all");
    expect(out.indexOf("More skills")).toBeGreaterThan(out.indexOf("Featured"));
    expect(out.indexOf("More skills")).toBeLessThan(out.indexOf("Needs the GitHub app"));
    expect(out).toContain("Needs the GitHub app");
    expect(out).toContain("by AmericanAI");
    expect(out).toContain("Official");
    expect(out).not.toMatch(/install(s|ed)? count|rating|downloads/i);
  });

  it("shows the empty state when there is nothing", () => {
    const out = text(createElement(SkillsListView, { market: market([]), query: "", category: null }));
    expect(out).toContain("No skills to show");
    expect(out).not.toContain("AmericanAI Essentials");
    expect(out).toContain("No sources yet");
  });

  it("says when nothing matches a search", () => {
    const out = text(createElement(SkillsListView, { market: market([builtin("runbook")]), query: "zzz", category: null }));
    expect(out).toContain("No skills match");
    expect(out).not.toContain("Featured");
  });

  it("marks added and in-review items", () => {
    const out = text(createElement(SkillsListView, { market: market([builtin("runbook", { state: { state: "added" } }), listed("acme.tools", { state: { state: "in_review", version: "1.0.0" } })]), query: "", category: null }));
    expect(out).toContain("Added");
    expect(out).toContain("In review");
  });

  it("a detail page shows what it never does, the trust state and the source", () => {
    const out = text(createElement(SkillDetailView, { market: market([listed("acme.tools", { never: "Never deletes files.", network_hosts: ["api.example.com"], trust: { state: "unknown_key", public_key: "ab" } })]), itemId: "src:acme.tools" }));
    expect(out).toContain("Never deletes files.");
    expect(out).toContain("api.example.com");
    expect(out).toContain("Valid signature from a key you have not marked as trusted");
    expect(out).toContain("Acme (https://github.com/acme/skills)");
    expect(out).toContain("Not listed.");
  });

  it("a widening update asks for approval again", () => {
    const item = listed("acme.tools", { state: { state: "added" }, update: { version: "2.0.0", permissions_added: none, hosts_added: ["api.example.com"] } });
    const out = text(createElement(SkillDetailView, { market: market([item]), itemId: item.key }));
    expect(out).toContain("Update to 2.0.0");
    expect(out).toContain("needs your review and approval again");
    expect(out).toContain("New host: api.example.com");
  });

  it("a package that only claims to be AmericanAI is flagged", () => {
    const out = text(createElement(SkillDetailView, { market: market([listed("acme.fake", { publisher: "AmericanAI", impersonation: true })]), itemId: "src:acme.fake" }));
    expect(out).toContain("Not from AmericanAI");
    expect(out).toContain("Unverified");
    expect(out).not.toContain("Official:");
  });

  it("the Essentials page lists what it contains", () => {
    const out = text(createElement(SkillDetailView, { market: market([builtin("meeting-actions"), builtin("runbook", { state: { state: "added" } })]), itemId: "essentials" }));
    expect(out).toContain("AmericanAI Essentials");
    expect(out).toContain("meeting actions");
    expect(out).toContain("runbook");
    expect(out).toContain("How it works");
  });
});

describe("official downloads", () => {
  const list = (item: MarketItem) => text(createElement(SkillsListView, { market: market([item]), query: "", category: null }));
  const page = (item: MarketItem) => text(createElement(SkillDetailView, { market: market([item]), itemId: item.key }));

  it("are offered for download, marked official and not called built in", () => {
    const item = official("cold-email", { category: "marketing-sales", network_hosts: ["example.com"] });
    expect(provenanceOf(item)).toBe("official");
    expect(provenanceOf({ ...item, origin: { kind: "source", source_id: "s", name: "x", location: "y" } })).toBe("unverified");
    const out = list(item);
    expect(filterItems([item], "", "marketing-sales")).toEqual([item]);
    expect(out).toContain("Download");
    expect(out).not.toContain("Downloaded");
    expect(out).not.toContain("AmericanAI Essentials");
    const detail = page(item);
    expect(detail).toContain("It is not part of the app");
    expect(detail).toContain("Files on GitHub");
    expect(detail).toContain("Websites it expects to use");
    expect(detail).not.toContain("built into AmericanAI");
    expect(detail).not.toContain("Who has it");
  });

  it("once downloaded, can be given to someone, updated and removed", () => {
    const item = official("cold-email", { state: { state: "added" } });
    expect(list(item)).toContain("Downloaded");
    expect(list(item)).toContain("Add to…");
    const detail = page(item);
    expect(detail).toContain("Who has it");
    expect(detail).toContain("Remove");
    const newer = { ...item, update: { version: "1.1.0", permissions_added: none, hosts_added: [] } };
    expect(list(newer)).toContain("Update 1.1.0");
    expect(page(newer)).toContain("Who has it");
  });

  it("the list of who has it names people and those still without", () => {
    const render = (placements: Parameters<typeof PlacementList>[0]["placements"]) =>
      text(createElement(PlacementList, { name: "Cold email", placements, busy: false, onTake: () => {}, onAddRest: () => {} }));
    expect(render([])).toContain("Nobody yet");
    const some = { company_id: "c", company_name: "Acme", whole_company: true, employees: [{ id: "e", name: "Ada" }], total_employees: 2 };
    expect(render([some])).toContain("1 of 2 employees");
    expect(render([some])).toContain("Ada");
    expect(render([some])).toContain("Add for new employees");
    expect(render([{ ...some, whole_company: false }])).not.toContain("Add for new employees");
  });
});
