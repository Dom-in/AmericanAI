/** Pure helpers for the Skills tab: filtering, grouping, labels. Tested in skills.test.ts. */
import { localSummary } from "../localized";
import { matchesQuery } from "../registry";
import type { Provenance } from "../components";
import type { SkillPermissions } from "@/lib/api-extensions";
import type { MarketItem, Marketplace, TrustState } from "./api";

/** Category ids in display order (aai-skills market.rs `CATEGORIES`), then "other". */
export const SKILL_CATEGORIES = ["productivity", "documents", "design", "research", "data-analytics", "automation", "coding", "marketing-sales", "support", "business-admin", "education", "community", "other"] as const;

/** Item id the Essentials pack uses in the URL. */
export const ESSENTIALS_ID = "essentials";

/** A package that carries only agent profiles belongs on the Agents tab, not here. */
export function isAgentOnly(item: MarketItem): boolean {
  return item.skills.length === 0 && (item.agents ?? []).length > 0;
}

export function filterItems(items: readonly MarketItem[], query: string, category: string | null): MarketItem[] {
  return items.filter((i) => !isAgentOnly(i)).filter((i) => (category === null || i.category === category) && matchesQuery(query, i.name, i.summary, localSummary(i), i.description, i.publisher, i.skills.join(" ")));
}

/** Featured: only built-ins can be featured (the backend refuses anything else; this repeats it). */
export function featuredItems(items: readonly MarketItem[]): MarketItem[] {
  return items.filter((i) => i.featured && i.official && i.origin.kind === "built_in");
}

/** Items grouped by category, in display order, empty categories left out. */
export function byCategory(items: readonly MarketItem[]): { category: string; items: MarketItem[] }[] {
  const known = new Set<string>(SKILL_CATEGORIES);
  return SKILL_CATEGORIES.map((category) => ({
    category,
    items: items.filter((i) => (known.has(i.category) ? i.category : "other") === category).sort((a, b) => a.name.localeCompare(b.name)),
  })).filter((g) => g.items.length > 0);
}

/** Downloaded from this project and checked against the list inside the app. */
export function isOfficialDownload(item: MarketItem): boolean {
  return item.official && item.origin.kind === "official";
}

/** Ids only the app itself can give a package (aai-skills official.rs). */
export function isOfficialPackage(packageId: string): boolean {
  return packageId.startsWith("americanai.");
}

/** The shell's badge. Official is never a source's to claim; anything claiming the name otherwise is unverified. */
export function provenanceOf(item: MarketItem): Provenance {
  if (item.official && item.origin.kind !== "source" && !item.impersonation) return "official";
  if (item.impersonation) return "unverified";
  return item.trust.state === "trusted" ? "community" : "unverified";
}

/** Key of the trust text for the detail page (`marketplaceSkills.trust.<key>`). */
export function trustKey(trust: TrustState): string {
  return trust.state;
}

export function isAdded(item: MarketItem): boolean {
  return item.state.state === "added";
}

/** Whether an offered update (or a version in review) asks for more than what is installed. */
export function widens(item: MarketItem): boolean {
  const u = item.update;
  const fromUpdate = !!u && (u.hosts_added.length > 0 || !isEmptyPermissions(u.permissions_added));
  const d = item.pending_diff;
  const fromDiff = !!d && !isEmptyPermissions(d.permissions_added);
  return fromUpdate || fromDiff;
}

export function isEmptyPermissions(p: SkillPermissions | null | undefined): boolean {
  return !p || (p.tools.length === 0 && p.network_hosts.length === 0 && p.filesystem.length === 0 && !p.scripts);
}

/** Find the item a URL names, or null. */
export function findItem(market: Marketplace | undefined, id: string): MarketItem | null {
  return market?.items.find((i) => i.key === id) ?? null;
}

/** The built-in items of the Essentials pack, in the pack's order. */
export function essentialsItems(market: Marketplace): MarketItem[] {
  const byName = new Map(market.items.filter((i) => i.origin.kind === "built_in" && i.skill).map((i) => [i.skill as string, i]));
  return market.essentials.skills.map((s) => byName.get(s)).filter((i): i is MarketItem => !!i);
}
