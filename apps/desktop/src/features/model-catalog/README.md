# Model catalogue

A screen listing every model the owner's providers offer, backed by
`crates/aai-models`. Search, filters, sort and paging run in the backend
(`CatalogStore::search`); this screen only builds the query.

Not mounted anywhere yet. It never calls Tauri itself: everything goes through
the `ModelCatalogApi` prop, and only a loading or error state is shown until
the adapter answers.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Mirror of the `aai-models` serde types (snake_case) and the `ModelCatalogApi` adapter interface |
| `logic.ts` | Pure logic: filter state and `toQuery`, labels, formatting, price / tier / badge rules, form validation and patches |
| `ModelCatalog.tsx` | `ModelCatalog` (loads through the adapter) and `ModelCatalogBody` (the screen once data is in) |
| `FilterBar.tsx`, `ModelRow.tsx`, `ManualModelDialog.tsx`, `LimitsDialog.tsx` | Filters, one model, "Add model manually" / edit, per-model limits |
| `model-catalog.css` | Styles, tokens only; imported by `ModelCatalog.tsx` |
| `logic.test.ts`, `ModelCatalog.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (never imported by the screen) |

## What it shows

- Search (model id, name, family), filters for provider, family, capability (vision, tools, structured output, reasoning, streaming, embeddings, rerank: each must be a known "yes"), access tier, and "only" toggles for favourites, enabled, available, local and new this week. Sort by name, context size, input price, newest, priority. 50 per page.
- Each model: context window and max output ("Unknown" when not reported); capability chips for yes / no / unknown, with "inferred from name" and "set by you" marked; price per million tokens with currency, source and checked date, "Unknown" when there is no price (never "Free" or "$0"), and a note when the currency is not USD; access tier with limit text, source and link.
- "Free" appears only when the provider states it: the tier came from the provider's API, or the owner entered it with the provider's page as the source URL. Otherwise the tier is shown as "not confirmed". Promotional credits say "promotion, can end"; trials say "trial, can end". An unknown tier is "Access unknown".
- "New" when first seen in the last 7 days; "Unavailable since <date>" for models missing from the latest listing (they keep their star).
- Star, enable switch and a limits dialog (max tokens per request, priority, which companies may use it). Manual models can be edited and removed; discovered ones can only be disabled.
- "Refresh from providers" with the last successful sync time, and a notice for listings that failed (the list stays as it was).

## Wiring steps

1. **Tauri commands** (Rust, one module such as `apps/desktop/src-tauri/src/commands/model_catalog.rs`, registered in `lib.rs`, listed in `commands.list` and allowed in `capabilities/default.json` like the other commands). Each is a thin call into `CatalogStore` (see `crates/aai-models/WIRING.md`, section 3):
   - `catalog_search { query: ModelQuery } -> ModelPage`
   - `catalog_set_settings { key: ModelKey, patch: SettingsPatch } -> CatalogEntry` (serves favourite, enabled and limits)
   - `catalog_add_manual { scope: Scope, model: ManualModel } -> CatalogEntry`
   - `catalog_edit { key: ModelKey, patch: ManualPatch } -> CatalogEntry`
   - `catalog_remove_manual { key: ModelKey }`
   - `catalog_refresh -> RefreshResult`: for each enabled account, run `Gateway::discover_models` then `CatalogStore::sync(scope, listing)` (from `aai-app`, as WIRING.md section 1 says), and return `{ outcomes: [{ scope, outcome: SyncOutcome }] }`. `RefreshResult` has no Rust type yet: add the struct in `aai-app`.
   - `catalog_listing_status -> ScopeListingStatus[]`: one call to `CatalogStore::listing_statuses()` (not `listing_status(scope)` per scope). `status` is never null; scopes never listed are simply absent.
2. **Clearing values.** `ManualPatch` and `LimitsPatch` use `null` for "clear" (`context_window`, `max_output_tokens`, `max_tokens_per_request`, `allowed_companies`). The Rust fields already use the `tristate` deserializer (`aai-models/src/types.rs`), so JSON `null` arrives as "clear" and the adapter passes patches through unchanged. Absent fields mean "leave alone" on both sides. (The note in `crates/aai-models/WIRING.md` section 3 saying otherwise predates `tristate`.)
3. **Write the adapter** in a new `lib/api-model-catalog.ts` (the other `api-*.ts` files show the pattern: typed `call<T>(command, args)` wrappers), exporting a module-level `modelCatalogApi: ModelCatalogApi` so its identity is stable (the screen reloads when `api` changes):
   - `setFavourite(key, v)` -> `catalog_set_settings { key, patch: { favourite: v } }`, `setEnabled` likewise with `enabled`, `setLimits(key, patch)` -> the same command with the limit fields.
   - Optional `listAccounts()`: map the existing provider-account list to `{ id, provider, name }` (the provider value must be the `ProviderKind` snake_case string). Gives account names on rows and an account choice in "Add model manually"; without it, manual models are added for every account of the provider.
   - Optional `listCompanies()`: map the companies list to `{ id, name }`. Without it, the company limit is shown but not editable.
4. **Mount it.** Add a route in `app/routes.tsx`, for example `/models/catalog`, rendering `<ModelCatalog api={modelCatalogApi} />`. Add a nav entry in `app/nav.ts` under the AI Resources hub ("Model catalogue"), and a command-palette entry if nav entries are not registered there automatically.
5. **Invalidate queries.** After a refresh or a settings change, invalidate any TanStack queries that show models elsewhere (the existing models screen, fallback-chain palette).
6. **Check the types** against the final Rust once it settles: `types.ts` mirrors `aai-models` as of 2026-12-18. `ProviderKind` is an open `string`: serde snake_case of the Rust enum (`open_ai`, `deep_seek`, `hugging_face`, ...), except the explicit renames `deepinfra`, `sambanova`, `siliconflow`, `minimax`, `litellm`, `gpt4all`. `PROVIDER_KINDS` and `PROVIDER_LABEL` list the 45 kinds of `ProviderKind::ALL`; an unknown kind is shown by `providerLabel()` from its id.

## Known limits

- Family suggestions come from models seen on loaded pages; there is no facet query yet.
- The edit dialog can set a capability to yes or no but cannot reset it to unknown (`reset_capability` has no adapter call yet).
- Prices and tiers are not editable here yet (`set_price`, `set_access_tier`); the provider dashboard is the planned place for them.
