/** Test fixtures only. Never imported by the screen itself. */
import type { CatalogEntry, ModelCatalogApi, ModelPage, ScopeListingStatus } from "./types";

export const NOW = new Date("2026-12-18T12:00:00Z");

export function entry(over: Partial<CatalogEntry> = {}): CatalogEntry {
  return {
    id: 1,
    provider: "anthropic",
    account_id: "acc-1",
    model_id: "big-1",
    family: "big",
    display_name: "Big One",
    context_window: 200_000,
    max_output_tokens: 64_000,
    local: false,
    origin: "discovered",
    details_manual: false,
    capabilities: {
      tools: { support: "yes", source: "provider_api" },
      vision: { support: "yes", source: "inferred_from_name" },
      embeddings: { support: "no", source: "provider_api" },
    },
    pricing: { input_per_mtok: 3, output_per_mtok: 15, cached_input_per_mtok: 0.3, currency: "USD", source: "provider_api", source_url: null, as_of: "2026-12-01T00:00:00Z" },
    access: { tier: "paid", limit_text: null, source: "provider_api", source_url: null, as_of: "2026-12-01T00:00:00Z" },
    settings: { enabled: true, favourite: false, max_tokens_per_request: null, allowed_companies: null, priority: 100 },
    available: true,
    unavailable_since: null,
    first_seen_at: "2026-10-01T00:00:00Z",
    last_seen_at: "2026-12-18T00:00:00Z",
    updated_at: "2026-12-18T00:00:00Z",
    ...over,
  };
}

export const E0: CatalogEntry = entry();

export const E1: CatalogEntry = entry({
  id: 2,
  provider: "groq",
  account_id: "acc-2",
  model_id: "fast-2",
  family: "fast",
  display_name: "Fast Two",
  context_window: null,
  max_output_tokens: null,
  capabilities: {},
  pricing: null,
  access: { tier: "free_daily_limit", limit_text: "1,000 requests per day", source: "provider_api", source_url: "https://example.com/limits", as_of: "2026-12-10T00:00:00Z" },
  settings: { enabled: false, favourite: true, max_tokens_per_request: 4096, allowed_companies: null, priority: 5 },
  first_seen_at: "2026-12-15T00:00:00Z",
});

export const E2: CatalogEntry = entry({
  id: 3,
  provider: "mistral",
  account_id: null,
  model_id: "euro-3",
  family: "euro",
  display_name: "Euro Three",
  origin: "manual",
  details_manual: true,
  pricing: { input_per_mtok: 2, output_per_mtok: 6, cached_input_per_mtok: null, currency: "EUR", source: "manual", source_url: "https://example.com/pricing", as_of: "2026-11-20T00:00:00Z" },
  access: { tier: "promo_credits", limit_text: "€10 of credits", source: "manual", source_url: null, as_of: "2026-11-20T00:00:00Z" },
  available: false,
  unavailable_since: "2026-12-02T08:00:00Z",
});

export const ENTRIES: CatalogEntry[] = [E0, E1, E2];

export const PAGE: ModelPage = { items: ENTRIES, total: 120, limit: 50, offset: 0, has_more: true };
export const EMPTY_PAGE: ModelPage = { items: [], total: 0, limit: 50, offset: 0, has_more: false };

export const STATUSES: ScopeListingStatus[] = [
  {
    scope: { kind: "account", id: "acc-1", provider: "anthropic" },
    status: { last_attempt_at: "2026-12-18T11:55:00Z", last_success_at: "2026-12-18T11:55:00Z", last_failure_at: null, last_error: null, consecutive_failures: 0, last_count: 12 },
  },
  {
    scope: { kind: "account", id: "acc-2", provider: "groq" },
    status: { last_attempt_at: "2026-12-18T11:58:00Z", last_success_at: "2026-12-17T09:00:00Z", last_failure_at: "2026-12-18T11:58:00Z", last_error: "401 invalid key", consecutive_failures: 2, last_count: 30 },
  },
];

const never = <T,>(): Promise<T> => new Promise<T>(() => {});

/** An adapter whose calls never settle, for rendering tests. */
export const pendingApi: ModelCatalogApi = {
  search: never,
  setFavourite: never,
  setEnabled: never,
  setLimits: never,
  addManualModel: never,
  editManualModel: never,
  removeManualModel: never,
  refresh: never,
  listingStatus: never,
};
