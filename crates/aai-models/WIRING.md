# Wiring aai-models

`aai-models` is a standalone catalogue. Nothing calls it yet. This file says
how to connect it to the gateway, the router and the desktop. None of these
steps has been done.

Tables: `model_catalog`, `model_capabilities` and `model_catalog_listings`
(migration `crates/aai-storage/migrations/0041_model_catalog.sql`). Catalogue
rows for an account are deleted with the account (`ON DELETE CASCADE` on
`provider_accounts`).

Construct one store per process:

```rust
let catalog = aai_models::CatalogStore::new(db.pool().clone());
```

## 1. Gateway discovery hook

`Gateway::discover_models(id)` in `crates/aai-gateway/src/gateway.rs` calls
`provider.list_models()` and then `ModelRepo::sync`. Feed the same result to
the catalogue, the failure as well as the success:

```rust
let listing = provider.list_models().await;
let scope = aai_models::Scope::account(a.id, a.provider);
match &listing {
    Ok(models) => { catalog.apply_listing(scope, models).await?; }
    Err(e) => { catalog.record_listing_failure(scope, &e.to_string()).await?; }
}
// or in one call: catalog.sync(scope, listing.as_deref()).await?
```

- The gateway must not depend on `aai-models` (that would make a cycle,
  because `aai-models` uses `aai_gateway::ModelInfo`). Make the call from the
  layer above, `aai-app`, after `discover_models` returns, or give the
  gateway a small "listing observer" callback that `aai-app` installs.
  If the call happens after `discover_models`, the failure path needs the
  error from `discover_models` (it already returns it).
- Never call `apply_listing` with an empty list as a stand-in for a failed
  request: an empty *successful* listing marks every discovered model of the
  account unavailable.
- `SyncReport` lists `added`, `returned`, `marked_unavailable`, `skipped`
  (invalid or duplicate ids) and `rejected_prices` (negative or NaN listed
  prices, stored as "no price"). Publish `added` as a "new models" event and
  show `skipped` / `rejected_prices` on the provider screen; they are not
  logged anywhere else.
- `Gateway::add_manual_model` should also call `catalog.add_manual(scope, ..)`.
  Manual entries are never marked unavailable by discovery.
- Provenance caveat: `ModelInfo` has no per-capability source, so everything
  the gateway reports is stored as `provider_api`, including two values the
  adapters assume rather than read (streaming = yes for all OpenAI-compatible
  and Anthropic models; tools = yes for Anthropic; embeddings = yes when an
  OpenAI-compatible id contains "embed"). Values `aai-models` itself guesses
  from the name are stored as `inferred_from_name`.
- Prices from the gateway are taken as USD per million tokens (the gateway
  converts OpenRouter's per-token prices). Local providers get price 0 with
  source `local` and tier `local`. Nothing else ever gets a free tier
  automatically.

## 2. Router

`aai-router` builds a `selection::Snapshot` before each selection. Add the
catalogue to it:

```rust
let hints = catalog.hints_snapshot().await?;   // HintsSnapshot: impl CatalogHints
```

`CatalogHints` is synchronous (selection is pure), keyed by
`(ProviderKind, Option<AccountId>, model_id)`. An account's entry wins; where
it says nothing (no price, unknown tier, unknown capability) the
provider-wide entry (scope `*`) fills in. A disabled provider-wide entry
disables the model on every account.

What the router should enforce (all stored here, none enforced yet):

| Setting | Router behaviour |
|---|---|
| `settings.enabled == false` | exclude (`ExclusionReason::ModelDisabled`) |
| `settings.allowed_companies` | exclude when the request's company is not listed (`OwnerSettings::allows_company`) |
| `settings.max_tokens_per_request` | clamp `ChatRequest::max_tokens` to it, or exclude when the caller needs more |
| `settings.priority` | tie-breaker within an account, lower first |
| `available == false` | exclude (`ModelUnavailable`) |
| `pricing` | prefer over `RegisteredModel.info.pricing` when present; `None` stays unknown, never zero |
| `access.tier` | `Unknown` must never be treated as free; only `Local` and owner-entered free tiers (which carry a source URL) may be |
| capabilities | `Support::Unknown` stays "maybe", as today; an `inferred_from_name` yes should rank below a provider-reported yes |

`CatalogHints` returns `OwnerSettings::default()` (enabled, no limits) for
models the catalogue does not know, so wiring it in changes nothing until
the owner sets something.

## 3. Provider dashboard screen (desktop)

Tauri commands to add in `apps/desktop/src-tauri/src/commands/` (one module,
e.g. `model_catalog.rs`), each a thin call into `CatalogStore`:

| Command | Store call |
|---|---|
| `catalog_search(query: ModelQuery)` | `search` -> `ModelPage` (max 200 per page; `has_more`) |
| `catalog_get(key)` | `get` |
| `catalog_listing_statuses()` | `listing_statuses` (per account: last success, failed listings) |
| `catalog_listing_status(scope)` | `listing_status` (one scope) |
| `catalog_add_manual(scope, ManualModel)` | `add_manual` |
| `catalog_edit(key, ManualPatch)` | `edit_model`; `unpin_details`; `reset_capability` |
| `catalog_remove_manual(key)` | `remove_manual` (refused for discovered models: offer "disable") |
| `catalog_settings(key, SettingsPatch)` | `update_settings` |
| `catalog_set_price(key, Option<PriceInput>)` | `set_price` |
| `catalog_set_tier(key, TierInput)` | `set_access_tier` |

Patch JSON (matches `apps/desktop/src/features/model-catalog/types.ts`):
in `SettingsPatch` (`max_tokens_per_request`, `allowed_companies`) and
`ManualPatch` (`context_window`, `max_output_tokens`) a **missing** field
means "leave alone", JSON **`null`** means "clear", and a value means "set".
These are `Option<Option<T>>` with `#[serde(default, deserialize_with =
"aai_models::tristate")]`, so the command layer can deserialize the screen's
JSON straight into the patch types. Tests: `tests/patch_json.rs`.

Listing status for the screen:

- `listing_statuses()` -> `Vec<ScopeListingStatus>`: every account (and
  provider-wide scope) that was ever listed, with `last_success_at` (last
  successful sync), `last_count`, and for a failed latest attempt
  `last_failure_at`, `last_error` and `consecutive_failures`
  (`ListingStatus::is_failing()`). Failing scopes come first. An account
  that was never listed has no row.
- `listing_status(scope)` -> the same for one scope.

Screen content:

- Filters: provider, account, family, capability chips, tier, local, enabled,
  favourites, available, "new this week" (`new_since = now - 7 days`), text.
  Sort: name, context, input price, newest, priority.
- Each capability shows yes / no / unknown; an inferred value is labelled
  "inferred from name"; a manual value "set by you".
- Price shows currency, "per million tokens", source and "as of" date. No
  price is shown as "unknown", never "$0".
- Tier shows the limit text and links the source URL. `Unknown` is shown
  as "unknown", never as free. Free tiers can only be entered with the
  provider's page as the source.
- Unavailable models show "unavailable since <date>" and keep their star.
- A failed listing (from `listing_status`) is shown on the account card;
  the model list stays as it was.

## 4. Capability probe (FG-08)

`probe::run_probe(provider, model_id, &ProbeConfig, listed_window)` checks a
local model through the account's own adapter: a fake-tool round trip, JSON
for a small schema, the largest prompt (doubling from 1024 up to
`context_bound`, capped by the listed window) after which it still recalls a
code given at the start, and end-to-end output tokens per second. Each check
is `passed`, `failed` (the model answered wrongly) or `error` (no usable
answer, which says nothing about the model). `CatalogStore::record_probe`
stores a run in `model_probes` (migration 0065) per account and exact model
id, keeping the last `KEEP_PER_MODEL`; `latest_probe` / `latest_probes` read
them.

Only loopback endpoints are probed: `aai_gateway::probe_allowed` refuses a
cloud provider (every request costs money) and a local or custom server on
another machine, and `Gateway::probe_provider` applies it before handing out
the adapter. `aai-app` (`model_probe.rs`) composes the two
(`AppCore::probe_model`, `probe_results`; the connected pool attaches the
latest probe to each entry); the desktop
calls `model_probe_run` (session-checked, audited as `model.probe.run`) and
`model_probe_results` from the Local AI screen.

The hire step's "Check it now" is separate and works for cloud models too:
after a person's click `AppCore::check_model_tools` (aai-app
`jobs/tool_check.rs`, command `job_check_tools`) sends the first question of
the tool round trip (`ToolQuestion`) once, through the gateway.
`CatalogStore::record_tool_check` keeps the latest answer per account and
model in `model_tool_checks` (migration 0112), apart from what the provider
reports. The newer of this and the lab's tool check counts. A request that
failed or was cut short is not stored.

## Family table

`FamilyTable::default()` is the built-in list. To extend it at runtime
(e.g. from a setting), deserialize a `FamilyTable` or call
`with_rules_first` and pass it to `CatalogStore::with_families`. Families are
recomputed on every listing. The family never decides whether a model can be
used.
