/**
 * The Skills marketplace (aai-skills service/market.rs, aai-app
 * extensions/skill_market.rs). Everything a source lists — names,
 * descriptions, publishers, categories, declared permissions — is the
 * publisher's claim and is shown as such. "Official" is decided by the app
 * (built into AmericanAI), never by a listing.
 */
import { call, type IsoDateTime, type Uuid } from "@/lib/api";
import type { SkillPackageDiff, SkillPermissions, SkillReview } from "@/lib/api-extensions";

export type SourceId = Uuid;
export type SourceKind = "local_folder" | "archive" | "git" | "http_index";

export interface SkillSource {
  id: SourceId;
  name: string;
  kind: SourceKind;
  location: string;
  enabled: boolean;
  last_refreshed_at: IsoDateTime | null;
  last_error: string | null;
  created_at: IsoDateTime;
}

export type TrustState =
  | { state: "official" }
  | { state: "trusted"; publisher: string }
  | { state: "unknown_key"; public_key: string | null }
  | { state: "unsigned" }
  | { state: "invalid"; reason: string }
  | { state: "not_checked"; publisher_key: string | null };

export type MarketOrigin = { kind: "built_in" } | { kind: "source"; source_id: SourceId; name: string; location: string };

export type MarketState = { state: "available" } | { state: "in_review"; version: string } | { state: "added" };

export interface MarketUpdate {
  version: string;
  permissions_added: SkillPermissions | null;
  hosts_added: string[];
}

export interface MarketItem {
  key: string;
  package_id: string;
  skill: string | null;
  name: string;
  summary: string;
  description: string;
  category: string;
  publisher: string;
  official: boolean;
  impersonation: boolean;
  featured: boolean;
  never: string | null;
  requires_apps: string[];
  permissions: SkillPermissions | null;
  network_hosts: string[];
  skills: string[];
  /** Agent profile files in the package (contents.role_templates); shown on the Agents tab. */
  agents: string[];
  version: string;
  updated: string | null;
  origin: MarketOrigin;
  trust: TrustState;
  state: MarketState;
  update: MarketUpdate | null;
  /** Requested network hosts are in `permissions_added.network_hosts`. */
  pending_diff: SkillPackageDiff | null;
}

export interface EssentialsPack {
  package_id: string;
  version: string | null;
  skills: string[];
  added: number;
}

export interface Marketplace {
  essentials: EssentialsPack;
  items: MarketItem[];
  sources: SkillSource[];
}

export interface SuggestedSource {
  name: string;
  kind: SourceKind;
  location: string;
  license: string;
  publisher: string;
}

export interface RefreshReport {
  source_id: SourceId;
  available: unknown[];
  updates: unknown[];
  problems: string[];
}

export type MarketAdd = { outcome: "enabled"; skill: string } | { outcome: "in_review"; review: SkillReview };

export const skillMarketApi = {
  marketplace: () => call<Marketplace>("skill_marketplace"),
  suggestedSources: () => call<SuggestedSource[]>("skill_suggested_sources"),
  addSource: (name: string, kind: SourceKind, location: string) => call<SkillSource>("skill_source_add", { name, kind, location }),
  removeSource: (id: SourceId) => call<null>("skill_source_remove", { id }),
  setSourceEnabled: (id: SourceId, enabled: boolean) => call<SkillSource>("skill_source_set_enabled", { id, enabled }),
  refreshSource: (id: SourceId) => call<RefreshReport>("skill_source_refresh", { id }),
  add: (key: string) => call<MarketAdd>("skill_market_add", { key }),
  removeBuiltin: (skill: string) => call<null>("skill_market_remove_builtin", { skill }),
  addEssentials: () => call<string[]>("skill_essentials_add"),
};

/** Query keys under `extensions`, so every skills change refreshes them. */
export const marketKeys = {
  marketplace: ["extensions", "skills", "marketplace"] as const,
  suggested: ["extensions", "skills", "suggested-sources"] as const,
};
