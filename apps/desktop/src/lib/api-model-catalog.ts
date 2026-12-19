/**
 * The model catalogue (src-tauri commands/model_catalog.rs over aai-models).
 * Implements the screen's `ModelCatalogApi` adapter; the types are mirrored in
 * features/model-catalog/types.ts. Module-level so its identity is stable
 * (the screen reloads when its `api` prop changes).
 */
import type {
  AccountOption,
  CatalogEntry,
  CompanyOption,
  LimitsPatch,
  ManualModel,
  ManualPatch,
  ModelCatalogApi,
  ModelKey,
  ModelPage,
  ModelQuery,
  RefreshResult,
  Scope,
  ScopeListingStatus,
} from "@/features/model-catalog/types";
import { api, call } from "./api";

const settings = (key: ModelKey, patch: Record<string, unknown>) => call<CatalogEntry>("catalog_set_settings", { key, patch });

export const modelCatalogApi: ModelCatalogApi = {
  search: (query: ModelQuery) => call<ModelPage>("catalog_search", { query }),
  setFavourite: (key, favourite) => settings(key, { favourite }),
  setEnabled: (key, enabled) => settings(key, { enabled }),
  // `null` in the patch clears a limit (tristate on the Rust side): passed through unchanged.
  setLimits: (key, patch: LimitsPatch) => settings(key, { ...patch }),
  addManualModel: (scope: Scope, model: ManualModel) => call<CatalogEntry>("catalog_add_manual", { scope, model }),
  editManualModel: (key, patch: ManualPatch) => call<CatalogEntry>("catalog_edit", { key, patch }),
  removeManualModel: async (key) => {
    await call<null>("catalog_remove_manual", { key });
  },
  refresh: () => call<RefreshResult>("catalog_refresh"),
  listingStatus: () => call<ScopeListingStatus[]>("catalog_listing_status"),
  listAccounts: async (): Promise<AccountOption[]> =>
    (await api.accountsList()).map((a) => ({ id: a.id, provider: a.provider, name: a.display_name })),
  listCompanies: async (): Promise<CompanyOption[]> => (await api.companiesList()).map((c) => ({ id: c.id, name: c.name })),
};
