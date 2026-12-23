/** Pure helpers for the Apps tab: filtering, grouping and wording choices. */
import type { AppAccess, AppCard, AppCategory, AppConnectionView, AppEntry, AppTool } from "@/lib/api-apps";
import type { Tone } from "@/components/ui";
import { t } from "@/lib/i18n";
import { localSummary } from "../localized";
import { matchesQuery } from "../registry";

export const APP_CATEGORIES: readonly AppCategory[] = ["productivity", "documents", "design", "research", "data", "automation", "coding", "hosting", "communication", "customers", "marketing", "finance", "other"];

/** An app whose name was typed comes before apps that only mention the word. */
function nameRank(name: string, query: string): number {
  const q = query.trim().toLowerCase();
  const n = name.toLowerCase();
  if (!q || n === q) return 0;
  if (n.startsWith(q)) return 1;
  return n.includes(q) ? 2 : 3;
}

export function filterApps(cards: readonly AppCard[], query: string, category: string | null): AppCard[] {
  return cards
    .filter((c) => !category || c.app.category === category)
    .filter((c) => matchesQuery(query, c.app.name, c.app.publisher, c.app.summary, localSummary(c.app), c.app.description, ...c.app.capabilities.map((k) => k.group)))
    .sort((a, b) => nameRank(a.app.name, query) - nameRank(b.app.name, query) || Number(notReady(a)) - Number(notReady(b)) || a.app.name.localeCompare(b.app.name));
}

/** The featured row: entries flagged in the curated data, only when nothing is being searched. */
export function featuredApps(cards: readonly AppCard[], query: string, category: string | null): AppCard[] {
  if (query.trim() || category) return [];
  return cards.filter((c) => c.app.featured).sort((a, b) => a.app.name.localeCompare(b.app.name));
}

/** Listed, but this version cannot connect it. */
export function notReady(card: AppCard): boolean {
  return card.support === "oauth_not_supported" && !card.connection;
}

/** "local" (a program on this computer), "remote" (hosted by the publisher) or "builtin". */
export function connectKind(app: AppEntry): "local" | "remote" | "builtin" {
  return app.connect.kind;
}

/** What the owner has to provide, for the card: the strongest kind first. */
export function needsSummary(app: AppEntry): "oauth" | "bot_token" | "api_token" | "setting" | "none" {
  const kinds = new Set(app.needs.map((n) => n.kind));
  for (const k of ["oauth", "bot_token", "api_token", "setting"] as const) if (kinds.has(k)) return k;
  return "none";
}

export function capabilitiesByAccess(app: AppEntry): Record<AppAccess, string[]> {
  const out: Record<AppAccess, string[]> = { read: [], write: [], destructive: [] };
  for (const c of app.capabilities) out[c.access].push(c.group);
  return out;
}

/** The exact command a local app runs, as the owner approves it. */
export function commandLine(app: AppEntry): string | null {
  return app.connect.kind === "local" ? [app.connect.command, ...app.connect.args].join(" ") : null;
}

/** What a local app needs installed before it can start. */
export function runtimeOf(app: AppEntry): "node" | "uv" | "docker" | "binary" | null {
  return app.connect.kind === "local" ? app.connect.runtime : null;
}

export type ConnectionStage = "remove_needed" | "approve_launch" | "test" | "review_tools" | "approve_for_employees" | "ready";

/** The next thing the owner has to do with a connected app. */
export function connectionStage(c: AppConnectionView): ConnectionStage {
  if (!c.server_present) return "remove_needed";
  if (c.launch && c.launch.required && !c.launch.approved) return "approve_launch";
  if (c.tools.length === 0) return "test";
  if (c.needs_review) return "review_tools";
  if (!c.open_to_employees) return "approve_for_employees";
  return "ready";
}

export function writingTools(tools: readonly AppTool[]): AppTool[] {
  return tools.filter((t) => t.access !== "read");
}

export const ACCESS_TONE: Record<AppAccess | "unknown", Tone> = { read: "neutral", write: "warn", destructive: "danger", unknown: "warn" };

/**
 * The version beside an app's name. A built-in app has none of its own (it is part of RivoBot); a
 * hosted service is said in words. `mono`: a real version number, shown as one.
 */
export function appVersion(version: string | null | undefined): { text: string; mono: boolean } | null {
  const v = version?.trim();
  if (!v || v === "built in") return null;
  if (v === "hosted") return { text: t("marketplaceApps.versionHosted"), mono: false };
  return { text: v, mono: true };
}

/**
 * The licence as the owner reads it. The catalogue writes two kinds in English sentences; those are
 * said in the owner's language. Licence ids (MIT, Apache-2.0) stay as they are; anything else is
 * shown as written, in English (`english`).
 */
export function appLicence(raw: string | null): { text: string | null; english: boolean } {
  const v = raw?.trim() ?? null;
  if (!v) return { text: null, english: false };
  const part = /^Part of RivoBot \(([^)]+)\)$/.exec(v);
  if (part) return { text: t("marketplaceApps.licencePartOf", { licence: part[1]! }), english: false };
  const hosted = /^Proprietary hosted service \((.+) terms\)$/.exec(v);
  if (hosted) return { text: t("marketplaceApps.licenceHosted", { owner: hosted[1]! }), english: false };
  return { text: v, english: /\s/.test(v) };
}
