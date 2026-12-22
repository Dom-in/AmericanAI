/** Pure helpers for the Agents tab: one card per entry, filtering, grouping, labels. Tested in agents.test.ts. */
import { matchesQuery } from "../registry";
import type { Provenance } from "../components";
import { provenanceOf as skillProvenance } from "../skills/logic";
import type { EligibleModel, JobSpec } from "@/features/hire-from-profile/types";
import type { AgentMarketplace, AgentPackage, BuiltinAgent, PackageAgent, WithheldTool } from "./api";

/** Agent categories in display order (aai-jobs market metadata), then "other". */
export const AGENT_CATEGORIES = ["coding", "quality", "operations", "research", "documents", "data-analytics", "product", "other"] as const;

/** One card: an official agent, or a package of agents. */
export type AgentEntry =
  | { kind: "builtin"; key: string; name: string; summary: string; category: string; featured: boolean; agent: BuiltinAgent }
  | { kind: "package"; key: string; name: string; summary: string; category: string; featured: false; pkg: AgentPackage };

const KNOWN = new Set<string>(AGENT_CATEGORIES);

function categoryOf(raw: string | null | undefined): string {
  return raw && KNOWN.has(raw) ? raw : "other";
}

/** A package's category: its first readable agent's, else the listing's when it is an agent category. */
export function packageCategory(pkg: AgentPackage): string {
  const fromProfile = pkg.profiles.find((p) => p.spec)?.meta.category;
  return categoryOf(fromProfile ?? pkg.market.category);
}

export function entries(market: AgentMarketplace): AgentEntry[] {
  const builtins: AgentEntry[] = market.builtins.map((a) => ({
    kind: "builtin",
    key: a.key,
    name: a.profile.spec.title,
    summary: a.profile.spec.summary,
    category: categoryOf(a.meta.category),
    featured: a.meta.featured,
    agent: a,
  }));
  const packages: AgentEntry[] = market.packages.map((p) => ({
    kind: "package",
    key: p.market.key,
    name: p.market.name,
    summary: p.market.summary,
    category: packageCategory(p),
    featured: false,
    pkg: p,
  }));
  return [...builtins, ...packages];
}

function searchText(e: AgentEntry): string[] {
  if (e.kind === "builtin") {
    const s = e.agent.profile.spec;
    return [e.name, e.summary, s.duties.join(" "), s.skills.map((k) => k.name).join(" "), s.keywords.join(" "), e.agent.meta.recommended_skills.join(" ")];
  }
  const titles = e.pkg.profiles.map((p) => p.spec?.title ?? "").join(" ");
  return [e.name, e.summary, e.pkg.market.description, e.pkg.market.publisher, e.pkg.market.agents.join(" "), titles];
}

export function filterEntries(list: readonly AgentEntry[], query: string, category: string | null): AgentEntry[] {
  return list.filter((e) => (category === null || e.category === category) && matchesQuery(query, ...searchText(e)));
}

/** Featured: only official agents can be (the backend never marks a package; this repeats it). */
export function featuredEntries(list: readonly AgentEntry[]): AgentEntry[] {
  return list.filter((e) => e.kind === "builtin" && e.featured && e.agent.profile.origin === "built_in");
}

export function byCategory(list: readonly AgentEntry[]): { category: string; entries: AgentEntry[] }[] {
  return AGENT_CATEGORIES.map((category) => ({
    category,
    entries: list.filter((e) => e.category === category).sort((a, b) => a.name.localeCompare(b.name)),
  })).filter((g) => g.entries.length > 0);
}

/** Official only for built-in profiles; packages follow the skills rules (impersonation is unverified). */
export function provenanceOfEntry(e: AgentEntry): Provenance {
  if (e.kind === "builtin") return e.agent.profile.origin === "built_in" ? "official" : "unverified";
  // A package can never be official, whatever its listing says.
  const p = skillProvenance(e.pkg.market);
  return p === "official" ? "unverified" : p;
}

export function findEntry(market: AgentMarketplace | undefined, key: string): AgentEntry | null {
  if (!market) return null;
  return entries(market).find((e) => e.key === key) ?? null;
}

/** The tools a hire from this agent gets: the profile's tools minus what is withheld. */
export function toolsGiven(spec: JobSpec, withheld: readonly WithheldTool[]): string[] {
  const out = new Set(withheld.map((w) => w.tool));
  return spec.tools.filter((t) => !out.has(t));
}

/** Key of the withheld reason text (`marketplaceAgents.withheld.<reason>`). */
export function withheldKey(w: WithheldTool): string {
  return `marketplaceAgents.withheld.${w.reason}`;
}

/** What the "your connected models" section says. */
export type ModelFitSummary = { state: "none_connected" } | { state: "none_fits"; total: number } | { state: "may_choose"; models: EligibleModel[]; total: number } | { state: "fits"; eligible: EligibleModel[]; total: number };

export function modelFitSummary(models: readonly EligibleModel[]): ModelFitSummary {
  if (models.length === 0) return { state: "none_connected" };
  const eligible = models.filter((m) => m.eligible);
  if (eligible.length === 0) {
    // The hire step lets the person take these: not rated yet, only warned about, or tool use to be checked there.
    const may = models.filter((m) => m.unrated_choice || m.warning_choice === true || m.can_check_tools);
    return may.length ? { state: "may_choose", models: may, total: models.length } : { state: "none_fits", total: models.length };
  }
  return { state: "fits", eligible, total: models.length };
}

/** A recommended skill links to its built-in card. Package skills have no card of their own. */
export function skillCardKey(skill: string, fromPackage: boolean): string | null {
  return fromPackage ? null : `builtin:${skill}`;
}

export function isInstalled(pkg: AgentPackage): boolean {
  return pkg.market.state.state === "added";
}

/** Readable agents of an installed package. */
export function readableProfiles(pkg: AgentPackage): (PackageAgent & { spec: JobSpec })[] {
  return pkg.profiles.filter((p): p is PackageAgent & { spec: JobSpec } => p.spec !== null);
}
