import { describe, expect, it } from "vitest";
import { E0, E1, E2, ENTRIES, NOW, STATUSES, entry } from "./fixtures.test-data";
import {
  DEFAULT_FILTERS,
  activeFilterCount,
  capabilityChips,
  clearFilters,
  clipBytes,
  entryKey,
  failedListings,
  formatMoney,
  formatTokens,
  freeIsStated,
  isNew,
  lastSynced,
  limitsFormFrom,
  manualFormFrom,
  pageInfo,
  resultsLiveText,
  patchFilters,
  priceView,
  queryKey,
  refreshSummary,
  relativeTime,
  replaceEntry,
  safeUrl,
  tierView,
  toLimitsPatch,
  toManualModel,
  toManualPatch,
  toQuery,
  toggleCapability,
  unavailableLabel,
  validateLimits,
  validateManual,
} from "./logic";
import type { TierInfo } from "./types";

describe("filters and query", () => {
  it("sends only active filters", () => {
    const q = toQuery(DEFAULT_FILTERS, NOW);
    expect(q).toEqual({ sort: "name", limit: 50, offset: 0 });
  });

  it("maps every filter, and 'only' toggles only when on", () => {
    const f = { ...DEFAULT_FILTERS, text: "  claude ", provider: "anthropic" as const, family: " big ", capabilities: ["tools" as const, "vision" as const], tier: "paid" as const, localOnly: true, availableOnly: true, favouritesOnly: true, enabledOnly: true, newOnly: true, sort: "input_price" as const, page: 2 };
    const q = toQuery(f, NOW, 20);
    expect(q).toMatchObject({ text: "claude", provider: "anthropic", family: "big", capabilities: ["tools", "vision"], tier: "paid", local: true, available: true, favourite: true, enabled: true, sort: "input_price", limit: 20, offset: 40 });
    expect(q.new_since).toBe("2026-12-11T12:00:00.000Z");
  });

  it("goes back to the first page on any change except paging", () => {
    const f = patchFilters(DEFAULT_FILTERS, { page: 3 });
    expect(f.page).toBe(3);
    expect(patchFilters(f, { sort: "newest" }).page).toBe(0);
    expect(toggleCapability(f, "tools").page).toBe(0);
  });

  it("toggles capabilities and counts active filters", () => {
    let f = toggleCapability(DEFAULT_FILTERS, "tools");
    f = toggleCapability(f, "vision");
    expect(f.capabilities).toEqual(["tools", "vision"]);
    f = toggleCapability(f, "tools");
    expect(f.capabilities).toEqual(["vision"]);
    f = patchFilters(f, { favouritesOnly: true, text: "x", sort: "context" });
    expect(activeFilterCount(f)).toBe(3);
    const cleared = clearFilters(f);
    expect(activeFilterCount(cleared)).toBe(0);
    expect(cleared.sort).toBe("context");
  });

  it("clips search text to the backend's byte limit", () => {
    expect(clipBytes("é".repeat(150), 200)).toHaveLength(100);
    expect(toQuery({ ...DEFAULT_FILTERS, text: "a".repeat(300) }, NOW).text).toHaveLength(200);
  });

  it("keys queries stably within a minute", () => {
    const f = { ...DEFAULT_FILTERS, newOnly: true };
    expect(queryKey(toQuery(f, NOW))).toBe(queryKey(toQuery(f, new Date(NOW.getTime() + 20_000))));
  });

  it("describes pages", () => {
    expect(pageInfo({ total: 120, offset: 50, items: new Array(50), has_more: true })).toEqual({ label: "51–100 of 120", canPrev: true, canNext: true });
    expect(pageInfo({ total: 0, offset: 0, items: [], has_more: false })).toEqual({ label: "No models", canPrev: false, canNext: false });
  });
});

describe("keys", () => {
  it("builds account and provider-wide keys", () => {
    expect(entryKey(E0)).toEqual({ scope: { kind: "account", id: "acc-1", provider: "anthropic" }, model_id: "big-1" });
    expect(entryKey(E2)).toEqual({ scope: { kind: "provider", provider: "mistral" }, model_id: "euro-3" });
  });
  it("replaces one entry", () => {
    const updated = { ...E1, display_name: "Renamed" };
    const out = replaceEntry(ENTRIES, updated);
    expect(out[1]?.display_name).toBe("Renamed");
    expect(out[0]).toBe(E0);
  });
});

describe("formatting", () => {
  it("formats token counts", () => {
    expect(formatTokens(200_000)).toBe("200K");
    expect(formatTokens(1_048_576)).toBe("1.05M");
    expect(formatTokens(128_500)).toBe("128.5K");
    expect(formatTokens(512)).toBe("512");
    expect(formatTokens(null)).toBe("Unknown");
    expect(formatTokens(0)).toBe("Unknown");
  });
  it("formats money in its own currency", () => {
    expect(formatMoney(3, "USD")).toBe("$3.00");
    expect(formatMoney(2, "eur")).toBe("2.00 EUR");
    expect(formatMoney(0.0015, "USD")).toBe("$0.0015");
    expect(formatMoney(0, "USD")).toBe("$0.00");
  });
  it("gives relative times", () => {
    expect(relativeTime("2026-12-18T11:59:50Z", NOW)).toBe("just now");
    expect(relativeTime("2026-12-18T11:55:00Z", NOW)).toBe("5 minutes ago");
    expect(relativeTime("2026-12-18T10:00:00Z", NOW)).toBe("2 hours ago");
    expect(relativeTime("2026-12-15T12:00:00Z", NOW)).toBe("3 days ago");
    expect(relativeTime(null, NOW)).toBeNull();
  });
  it("accepts only http(s) links", () => {
    expect(safeUrl("https://example.com/p")).toBe("https://example.com/p");
    expect(safeUrl("javascript:alert(1)")).toBeNull();
    expect(safeUrl("not a url")).toBeNull();
  });
});

describe("price rules", () => {
  it("shows a missing price as Unknown, never free", () => {
    const v = priceView(null);
    expect(v.known).toBe(false);
    expect(v.text).toBe("Unknown");
    expect(JSON.stringify(v)).not.toMatch(/free|\$0/i);
  });
  it("shows price per million with source and checked date", () => {
    const v = priceView(E0.pricing);
    expect(v.text).toBe("$3.00 in · $15.00 out");
    expect(v.unit).toBe("per million tokens");
    expect(v.cached).toBe("$0.30 cached input");
    expect(v.source).toBe("from the AI service");
    expect(v.checked).toBe("checked 2026-12-01");
    expect(v.currencyNote).toBeNull();
  });
  it("keeps the original currency when not USD", () => {
    const v = priceView(E2.pricing);
    expect(v.text).toBe("2.00 EUR in · 6.00 EUR out");
    expect(v.currencyNote).toBe("Price in EUR, as the AI service lists it");
    expect(v.source).toBe("set by you");
    expect(v.sourceUrl).toBe("https://example.com/pricing");
  });
  it("says a zero local price is local, not free", () => {
    const v = priceView({ input_per_mtok: 0, output_per_mtok: 0, cached_input_per_mtok: null, currency: "USD", source: "local", source_url: null, as_of: "2026-12-01T00:00:00Z" });
    expect(v.text).toBe("$0.00 in · $0.00 out");
    expect(v.source).toContain("runs on this computer");
    expect(v.text).not.toMatch(/free/i);
  });
});

describe("tier rules", () => {
  const tier = (over: Partial<TierInfo>): TierInfo => ({ tier: "unknown", limit_text: null, source: null, source_url: null, as_of: null, ...over });

  it("never calls an unknown tier free", () => {
    const v = tierView(tier({}));
    expect(v.label).toBe("Access unknown");
    expect(v.label).not.toMatch(/free/i);
  });
  it("shows Free with limit and source when the provider states it", () => {
    const v = tierView(E1.access);
    expect(v.label).toBe("Free, daily limit");
    expect(v.limit).toBe("1,000 requests per day");
    expect(v.source).toBe("from the AI service");
    expect(v.sourceUrl).toBe("https://example.com/limits");
    expect(v.unverified).toBe(false);
  });
  it("does not say Free for an owner-entered free tier without the provider's page", () => {
    expect(freeIsStated(tier({ tier: "free_monthly_limit", source: "manual" }))).toBe(false);
    const v = tierView(tier({ tier: "free_monthly_limit", source: "manual", limit_text: "1M tokens" }));
    expect(v.label).not.toMatch(/free/i);
    expect(v.unverified).toBe(true);
    expect(v.tone).toBe("warn");
    expect(tierView(tier({ tier: "free_monthly_limit", source: "manual", source_url: "https://p.example/free" })).label).toBe("Free, monthly limit");
    expect(tierView(tier({ tier: "free_unlimited_claimed", source: "inferred_from_name" })).label).not.toMatch(/free/i);
    expect(tierView(tier({ tier: "free_trial", source: null })).label).not.toMatch(/free/i);
  });
  it("marks promotions and trials as able to end", () => {
    expect(tierView(E2.access).caveat).toBe("promotion, can end");
    expect(tierView(tier({ tier: "free_trial", source: "provider_api" })).caveat).toBe("trial, can end");
    expect(tierView(tier({ tier: "paid", source: "provider_api" })).caveat).toBeNull();
  });
  it("labels local", () => {
    expect(tierView(tier({ tier: "local", source: "local" })).label).toBe("Local");
  });
});

describe("badges and chips", () => {
  it("marks models first seen in the last 7 days as new", () => {
    expect(isNew(E1, NOW)).toBe(true);
    expect(isNew(E0, NOW)).toBe(false);
    expect(isNew(entry({ first_seen_at: "2026-12-11T12:00:00Z" }), NOW)).toBe(true);
    expect(isNew(entry({ first_seen_at: "2026-12-11T11:59:00Z" }), NOW)).toBe(false);
  });
  it("labels unavailable models with their date", () => {
    expect(unavailableLabel(E2)).toBe("Unavailable since 2026-12-02");
    expect(unavailableLabel(entry({ available: false, unavailable_since: null }))).toBe("Unavailable");
    expect(unavailableLabel(E0)).toBeNull();
  });
  it("distinguishes yes, no, unknown and inferred", () => {
    const chips = capabilityChips(E0, ["tools", "vision", "embeddings", "rerank"]);
    expect(chips.map((c) => [c.support, c.inferred, c.note])).toEqual([
      ["yes", false, null],
      ["yes", true, "inferred from name"],
      ["no", false, null],
      ["unknown", false, null],
    ]);
  });
});

describe("listing status", () => {
  it("finds the latest successful sync and failed listings", () => {
    expect(lastSynced(STATUSES)).toBe("2026-12-18T11:55:00Z");
    expect(lastSynced([])).toBeNull();
    expect(failedListings(STATUSES).map((s) => s.scope.kind === "account" && s.scope.id)).toEqual(["acc-2"]);
  });
  it("summarises a refresh", () => {
    expect(
      refreshSummary({
        outcomes: [{ outcome: { outcome: "applied", added: ["a", "b"], marked_unavailable: ["c"] } }, { outcome: { outcome: "listing_failed" } }],
      }),
    ).toBe("1 of 2 accounts refreshed, 2 new models, 1 no longer listed, 1 failed.");
    expect(refreshSummary({ outcomes: [] })).toBe("No accounts to refresh.");
  });
});

describe("manual model form", () => {
  it("validates the id and numbers", () => {
    expect(validateManual({ model_id: " ", display_name: "", context_window: "", max_output_tokens: "", capabilities: {} }).model_id).toBeDefined();
    expect(validateManual({ model_id: "a\nb", display_name: "", context_window: "", max_output_tokens: "", capabilities: {} }).model_id).toBeDefined();
    const e = validateManual({ model_id: "m", display_name: "", context_window: "12.5", max_output_tokens: "0", capabilities: {} });
    expect(e.context_window).toBe("Enter a whole number.");
    expect(e.max_output_tokens).toBe("Must be more than 0.");
    expect(validateManual({ model_id: "m", display_name: "", context_window: "128,000", max_output_tokens: "", capabilities: {} })).toEqual({});
  });
  it("builds a manual model; 'not sure' capabilities stay out", () => {
    expect(toManualModel({ model_id: " my-model ", display_name: "", context_window: "128,000", max_output_tokens: "", capabilities: { tools: "yes", vision: "unknown", rerank: "no" } })).toEqual({
      model_id: "my-model",
      display_name: null,
      context_window: 128000,
      max_output_tokens: null,
      capabilities: [
        ["tools", "yes"],
        ["rerank", "no"],
      ],
    });
  });
  it("patches only what changed, with null for a cleared number", () => {
    const before = E2;
    const form = manualFormFrom(before);
    expect(toManualPatch(before, form)).toEqual({});
    expect(toManualPatch(before, { ...form, context_window: "", display_name: "Euro 3" })).toEqual({ display_name: "Euro 3", context_window: null });
  });
});

describe("limits form", () => {
  it("validates and patches", () => {
    const before = E1;
    const form = limitsFormFrom(before);
    expect(form).toEqual({ max_tokens: "4096", priority: "5", companies: null });
    expect(toLimitsPatch(before, form)).toEqual({});
    expect(toLimitsPatch(before, { ...form, max_tokens: "", priority: "10", companies: ["c1"] })).toEqual({ max_tokens_per_request: null, priority: 10, allowed_companies: ["c1"] });
    expect(validateLimits({ ...form, priority: "1.5" }).priority).toBeDefined();
    expect(validateLimits({ ...form, priority: "2000000" }).priority).toBeDefined();
    expect(validateLimits({ ...form, companies: [] }).companies).toBeDefined();
    expect(validateLimits(form)).toEqual({});
  });
});

describe("resultsLiveText", () => {
  const none = pageInfo({ total: 0, offset: 0, items: [], has_more: false });
  it("says no models match when filters leave nothing", () => {
    expect(resultsLiveText(none, 0, true)).toBe("No models match these filters");
    expect(resultsLiveText(none, 0, false)).toBe("No models");
  });
  it("otherwise gives the page range", () => {
    const some = pageInfo({ total: 120, offset: 50, items: new Array(50), has_more: true });
    expect(resultsLiveText(some, 120, true)).toBe("51–100 of 120");
  });
});
