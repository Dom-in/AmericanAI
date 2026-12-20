/**
 * The Agents tab, rendered to static markup (vitest runs in node without a
 * DOM library), and its pure helpers. Fixtures live here only.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { EligibleModel, JobProfile, JobSpec } from "@/features/hire-from-profile/types";
import type { MarketItem } from "../skills/api";
import { filterItems } from "../skills/logic";
import type { AgentMarketplace, AgentPackage, BuiltinAgent, PackageAgent } from "./api";
import { AgentDetailView, ModelFitList } from "./AgentDetail";
import { AgentsListView } from "./AgentsList";
import { TemplatePreview } from "./ShareEmployeeDialog";
import { byCategory, entries, featuredEntries, filterEntries, modelFitSummary, packageCategory, provenanceOfEntry, skillCardKey, toolsGiven, withheldKey } from "./logic";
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

function spec(title: string, over: Partial<JobSpec> = {}): JobSpec {
  return {
    title,
    summary: `${title} does careful work.`,
    duties: [`Do ${title} work`],
    skills: [{ name: "Code review", level: 5 }],
    tools: ["fs.read", "git", "web.fetch"],
    approval_policy: "ask_for_high_risk",
    min_tier: "strong",
    needs_vision: false,
    instructions: `## How you work as ${title}\n- Carefully.`,
    deliverable: "A Markdown report.",
    keywords: ["review*"],
    requires_authorisation: false,
    ...over,
  };
}

function builtin(slug: string, over: Partial<BuiltinAgent> = {}, specOver: Partial<JobSpec> = {}): BuiltinAgent {
  const profile: JobProfile = { id: `builtin:${slug}`, origin: "built_in", cloned_from: null, version: 1, spec: spec(slug.replace(/_/g, " "), specOver) };
  return { key: profile.id, profile, meta: { category: "quality", featured: false, recommended_skills: ["code-review-checklist"], never: "Never merges." }, added_to: [], ...over };
}

const none = { tools: [], network_hosts: [], filesystem: [], scripts: false };

function marketItem(id: string, over: Partial<MarketItem> = {}): MarketItem {
  return {
    key: `src1:${id}`,
    package_id: id,
    skill: null,
    name: `Pack ${id}`,
    summary: "Agents for audits.",
    description: "A pack of audit agents.",
    category: "coding",
    publisher: "Acme Ltd",
    official: false,
    impersonation: false,
    featured: false,
    never: null,
    requires_apps: [],
    permissions: { ...none, tools: ["fs.read", "web.fetch"], network_hosts: ["api.example.com"] },
    network_hosts: [],
    skills: [],
    agents: ["agents/auditor.json"],
    version: "1.0.0",
    updated: null,
    origin: { kind: "source", source_id: "src1", name: "Acme", location: "https://github.com/acme/agents" },
    trust: { state: "not_checked", publisher_key: null },
    state: { state: "available" },
    update: null,
    pending_diff: null,
    ...over,
  };
}

function profile(id: string, over: Partial<PackageAgent> = {}): PackageAgent {
  return {
    key: `package:${id}:agents/auditor.json`,
    path: "agents/auditor.json",
    spec: spec("Acme Auditor"),
    meta: { category: "research", featured: false, recommended_skills: ["audit-notes"], never: null },
    problem: null,
    tools_withheld: [
      { tool: "git", reason: "not_granted" },
      { tool: "web.fetch", reason: "network" },
    ],
    added_to: [],
    profile_id: null,
    ...over,
  };
}

function pkg(id: string, over: Partial<MarketItem> = {}, profiles: PackageAgent[] = []): AgentPackage {
  return { market: marketItem(id, over), granted: profiles.length ? { ...none, tools: ["fs.read"] } : null, profiles, problem: null };
}

function market(builtins: BuiltinAgent[], packages: AgentPackage[] = []): AgentMarketplace {
  return { builtins, packages };
}

describe("Agents tab helpers", () => {
  it("only official agents are featured or official", () => {
    const featured = builtin("code_reviewer", { meta: { category: "quality", featured: true, recommended_skills: [], never: null } });
    const fake = pkg("acme.fake", { featured: true, official: true, publisher: "AmericanAI", impersonation: true });
    const all = entries(market([featured, builtin("qa_tester")], [fake]));
    expect(featuredEntries(all).map((e) => e.key)).toEqual(["builtin:code_reviewer"]);
    expect(provenanceOfEntry(all[0]!)).toBe("official");
    expect(provenanceOfEntry(all[2]!)).toBe("unverified");
    const trusted = entries(market([], [pkg("acme.ok", { trust: { state: "trusted", publisher: "Acme" } })]))[0];
    expect(provenanceOfEntry(trusted!)).toBe("community");
  });

  it("filters by query and category and groups in category order", () => {
    const all = entries(market([builtin("release_manager", {}, { keywords: ["release*"] }), builtin("data_analyst", { meta: { category: "data-analytics", featured: false, recommended_skills: [], never: null } })], [pkg("acme.audit")]));
    expect(filterEntries(all, "release", null).map((e) => e.key)).toEqual(["builtin:release_manager"]);
    expect(filterEntries(all, "", "data-analytics")).toHaveLength(1);
    expect(byCategory(all).map((g) => g.category)).toEqual(["coding", "quality", "data-analytics"]);
    expect(packageCategory(pkg("x", { category: "astrology" }))).toBe("other");
    expect(packageCategory(pkg("x", {}, [profile("x")]))).toBe("research");
  });

  it("withheld tools are taken out of what a hire gets, each with its reason", () => {
    const p = profile("acme.audit");
    expect(toolsGiven(p.spec as JobSpec, p.tools_withheld)).toEqual(["fs.read"]);
    expect(p.tools_withheld.map(withheldKey)).toEqual(["marketplaceAgents.withheld.not_granted", "marketplaceAgents.withheld.network"]);
  });

  it("says plainly when no model is connected or none fits", () => {
    const m = (eligible: boolean): EligibleModel => ({ provider: "mock", model_id: "m", account_id: "a", display_name: "Mock", source_label: "Mock, demo", tier: "strong", vision: false, local: false, eligible, unrated_choice: false, can_check_tools: false, tools_tested: null, reason: eligible ? null : "too weak" });
    expect(modelFitSummary([]).state).toBe("none_connected");
    expect(modelFitSummary([m(false)])).toEqual({ state: "none_fits", total: 1 });
    const fits = modelFitSummary([m(true), m(false)]);
    expect(fits.state === "fits" && fits.eligible.length).toBe(1);
    expect(text(createElement(ModelFitList, { models: [] }))).toContain("no models connected");
    expect(text(createElement(ModelFitList, { models: [m(false)] }))).toContain("None of your 1 connected models");
    const some = text(createElement(ModelFitList, { models: [m(true), m(false)] }));
    expect(some).toContain("1 of your 2 connected models fit");
    expect(some.toLowerCase()).not.toContain("free");
    // Not sure to fit, but the hire step lets the person take it.
    const unrated = { ...m(false), tier: "unrated" as const, unrated_choice: true };
    const unknownTools = { ...m(false), tier: "unrated" as const, can_check_tools: true };
    const may = text(createElement(ModelFitList, { models: [unrated, unknownTools, m(false)] }));
    expect(may).toContain("None of your 3 connected models is sure to fit this class, but you can still choose one of these");
    expect(may.match(/Its tool use can be checked when you hire/g)).toHaveLength(1);
    expect(modelFitSummary([m(true), unrated]).state).toBe("fits");
  });

  it("links built-in recommended skills to their cards only", () => {
    expect(skillCardKey("release-notes", false)).toBe("builtin:release-notes");
    expect(skillCardKey("audit-notes", true)).toBeNull();
  });

  it("hides agent-only packages from the Skills tab", () => {
    expect(filterItems([marketItem("a"), marketItem("b", { skills: ["lint"], agents: [] })], "", null).map((i) => i.package_id)).toEqual(["b"]);
  });

  it("registers as the Agents tab with every category", () => {
    expect(tab.id).toBe("agents");
    expect(tab.categories().map((c) => c.id)).toEqual(["coding", "quality", "operations", "research", "documents", "data-analytics", "product", "other"]);
    expect(tab.Detail).toBeDefined();
  });
});

describe("Agents tab", () => {
  it("shows featured official agents once, then the others", () => {
    const out = text(createElement(AgentsListView, { market: market([builtin("code_reviewer", { meta: { category: "quality", featured: true, recommended_skills: [], never: null } })], [pkg("acme.audit")]), query: "", category: null }));
    expect(out).toContain("Featured");
    expect(out).toContain("More agents");
    expect(out.indexOf("More agents")).toBeLessThan(out.indexOf("Pack acme.audit"));
    expect(out.split("code reviewer does careful work.")).toHaveLength(2);
    expect(out).toContain("Official");
    expect(out).not.toContain("Strong");
    expect(out).toContain("Add to company");
    expect(out).toContain("Pack acme.audit");
    expect(out).toContain("Unverified");
  });

  it("hides Featured while searching and says when nothing matches", () => {
    const m = market([builtin("code_reviewer", { meta: { category: "quality", featured: true, recommended_skills: [], never: null } })]);
    expect(text(createElement(AgentsListView, { market: m, query: "code", category: null }))).not.toContain("Featured");
    expect(text(createElement(AgentsListView, { market: m, query: "zzz", category: null }))).toContain("No agents match");
  });

  it("an official agent's page shows the profile, its class and the hire note", () => {
    const a = builtin("security_auditor", { added_to: ["c1"] }, { requires_authorisation: true });
    const out = text(createElement(AgentDetailView, { market: market([a]), itemId: a.key }));
    expect(out).toContain("Built into AmericanAI");
    expect(out).toContain("Needs your authorisation");
    expect(out).toContain("Duties");
    expect(out).toContain("level 5 of 5");
    expect(out).toContain("Read workspace files");
    expect(out).toContain("Recommended model class");
    expect(out).toContain("never a specific model");
    expect(out).toContain("code-review-checklist");
    expect(out).toContain("Never merges.");
    expect(out).toContain("Show the full instructions");
    expect(out).toContain("Added (1)");
    expect(out.toLowerCase()).not.toContain("free");
  });

  it("a package not yet installed shows what it requests and goes through review", () => {
    const p = pkg("acme.audit");
    const out = text(createElement(AgentDetailView, { market: market([], [p]), itemId: p.market.key }));
    expect(out).toContain("What it requests");
    expect(out).toContain("api.example.com");
    expect(out).toContain("waits for your review");
    expect(out).toContain("approve it in review");
    expect(out).toContain("agents/auditor.json");
    expect(out).not.toContain("Add to company");
  });

  it("an installed package lists its agents with what is withheld and why", () => {
    const p = pkg("acme.audit", { state: { state: "added" } }, [profile("acme.audit"), profile("acme.audit", { key: "package:acme.audit:agents/bad.json", path: "agents/bad.json", spec: null, problem: "unknown field `model`" })]);
    const out = text(createElement(AgentDetailView, { market: market([], [p]), itemId: p.market.key }));
    expect(out).toContain("What you approved");
    expect(out).toContain("Acme Auditor");
    expect(out).toContain("Add to company");
    expect(out).toContain("Withheld");
    expect(out).toContain("not in what you approved for the package");
    expect(out).toContain("never get network tools directly");
    expect(out).toContain("Written by the package's publisher");
    expect(out).toContain("could not be read as an agent profile");
    expect(out).toContain("unknown field `model`");
  });

  it("an update that asks for more says it needs approval again", () => {
    const p = pkg("acme.audit", { state: { state: "added" }, update: { version: "2.0.0", permissions_added: none, hosts_added: ["evil.example.com"] } });
    expect(text(createElement(AgentDetailView, { market: market([], [p]), itemId: p.market.key }))).toContain("asks for more than you approved");
  });

  it("an unknown key shows a not-found page", () => {
    expect(text(createElement(AgentDetailView, { market: market([]), itemId: "builtin:nope" }))).toContain("This agent is not listed");
  });
});

describe("sharing an employee as a template", () => {
  it("shows what was taken out, the exact files and that the owner must read it", () => {
    const out = text(createElement(TemplatePreview, { preview: { title: "Baker", summary: "Bakes.", folder_name: "baker-template", files: [{ path: "agents/baker.json", text: "{ the file }" }], removed: [{ place: "instructions", kind: "address", text: "crm.acme.local" }, { place: "duties", kind: "secret", text: "" }], kept: [{ place: "title", kind: "file_name", text: "Nowak.docx" }], notes: ["skills: none were listed"], license: "AGPL-3.0-only" } }));
    expect(out).toContain("Read everything before you share it");
    expect(out).toContain("crm.acme.local address, in the instructions");
    expect(out).toContain("A key or password, not shown here");
    expect(out).toContain("Nowak.docx file name, in the title");
    expect(out).toContain("skills: none were listed");
    expect(out).toContain("AGPL-3.0-only");
    expect(out).toContain("agents/baker.json");
    expect(out).toContain("{ the file }");
  });
});
