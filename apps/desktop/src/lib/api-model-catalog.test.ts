import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { modelCatalogApi } from "./api-model-catalog";
import { withInvalidation } from "@/features/model-catalog/ModelCatalogPage";

const key = { scope: { kind: "account" as const, id: "a1", provider: "groq" }, model_id: "m" };

describe("model catalogue adapter", () => {
  beforeEach(() => {
    invoke.mockReset();
  });

  it("sends the argument names the Rust commands take", async () => {
    invoke.mockResolvedValue({});
    await modelCatalogApi.search({ text: "llama", limit: 50 });
    expect(invoke).toHaveBeenLastCalledWith("catalog_search", { query: { text: "llama", limit: 50 } });
    await modelCatalogApi.setFavourite(key, true);
    expect(invoke).toHaveBeenLastCalledWith("catalog_set_settings", { key, patch: { favourite: true } });
    await modelCatalogApi.setEnabled(key, false);
    expect(invoke).toHaveBeenLastCalledWith("catalog_set_settings", { key, patch: { enabled: false } });
    await modelCatalogApi.setLimits(key, { max_tokens_per_request: null, priority: 3 });
    expect(invoke).toHaveBeenLastCalledWith("catalog_set_settings", { key, patch: { max_tokens_per_request: null, priority: 3 } });
    await modelCatalogApi.addManualModel(key.scope, { model_id: "x", display_name: null, context_window: null, max_output_tokens: null, capabilities: [] });
    expect(invoke).toHaveBeenLastCalledWith("catalog_add_manual", expect.objectContaining({ scope: key.scope }));
    await modelCatalogApi.editManualModel(key, { context_window: null });
    expect(invoke).toHaveBeenLastCalledWith("catalog_edit", { key, patch: { context_window: null } });
    await modelCatalogApi.removeManualModel(key);
    expect(invoke).toHaveBeenLastCalledWith("catalog_remove_manual", { key });
    await modelCatalogApi.refresh();
    expect(invoke).toHaveBeenLastCalledWith("catalog_refresh", undefined);
    await modelCatalogApi.listingStatus();
    expect(invoke).toHaveBeenLastCalledWith("catalog_listing_status", undefined);
  });

  it("maps accounts and companies to names", async () => {
    invoke.mockResolvedValueOnce([{ id: "a1", provider: "groq", display_name: "Groq key" }]);
    expect(await modelCatalogApi.listAccounts!()).toEqual([{ id: "a1", provider: "groq", name: "Groq key" }]);
    invoke.mockResolvedValueOnce([{ id: "c1", name: "Acme", description: "" }]);
    expect(await modelCatalogApi.listCompanies!()).toEqual([{ id: "c1", name: "Acme" }]);
  });

  it("invalidates other model views after a change, not after a read or a failure", async () => {
    const invalidate = vi.fn();
    const wrapped = withInvalidation(modelCatalogApi, invalidate);
    invoke.mockResolvedValue({ outcomes: [] });
    await wrapped.refresh();
    expect(invalidate).toHaveBeenCalledTimes(1);
    await wrapped.search({});
    expect(invalidate).toHaveBeenCalledTimes(1);
    invoke.mockRejectedValueOnce("boom");
    await expect(wrapped.setFavourite(key, true)).rejects.toBeTruthy();
    expect(invalidate).toHaveBeenCalledTimes(1);
  });
});
