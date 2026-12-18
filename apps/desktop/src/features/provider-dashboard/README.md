# Agents tab (provider dashboard)

The one place where the owner connects everything they have: AI vendors, aggregators and local runtimes. Each **connection** is one of three kinds:

- **API key**: a key from the vendor's developer console, billed there.
- **Sign in with your account** (`ConnectionKind` `subscription`, as in `aai-staffing`): the owner's own subscription, used through the vendor's official app or CLI (Claude Code, Antigravity and others; see `docs/integrations/MUST_SUPPORT.md`). The owner signs in on the vendor's website. AmericanAI never sees the password or the login token. Where the vendor's terms do not allow it, the option is shown but disabled, with the reason. This is not a gateway account: it is an `aai-extagent` spec in `vendor_login` mode.
- **Local model**: a server on this computer or the network.

One vendor can have a key and a sign-in as separate connections.

The screen is not mounted anywhere yet. It never calls Tauri itself: everything goes through the `ProviderDashboardApi` prop, and only a loading or error state shows until that adapter answers. There is no sample data.

## What it shows

- Vendors grouped as **Cloud providers**, **Aggregators** and **Local**, with search (matches names, kinds, notes and connection names). Each card shows the connection status, the number of connections, the status-page link, and the documented free or paid facts (each with its source link and the date it was checked).
- A warning banner where the descriptor note says that a subscription or plan can't be used with an API key. Where sign-in is allowed, it points to "Sign in with your account" instead. A page-level explainer says "An API key, not your chat subscription".
- Per connection: priority (drag the grip or use the arrows; the connections keep the priority numbers they already hold, so their place relative to other vendors does not change), health (OK, rate limited until 14:05, out of credits, sign-in problem, provider down, recent errors, not checked yet, disabled), enable/disable, test connection (always says whether the test costs money, for example "This sends a 1-token request"), edit, remove with confirmation, free or paid facts, remaining credits (only where `balance_api` is true, otherwise "Not available from this provider"), rate limits (otherwise "Not published"), the monthly spending cap with a bar (not for sign-in connections, which the subscription bills), and per-model enable/disable plus a max-tokens-per-request limit.
- "Add connection": first the kind, then only the fields that kind and vendor need: API key, base URL (only where needed), region or site picker, Cloudflare account id, spending cap. Every field shown is saved: a region or site and a Cloudflare account id are saved as the account's `base_url`. Azure deployment names have no gateway field yet, so the form shows "not stored yet" and asks to add them as models after saving. "Add connection" is disabled where the gateway has no adapter (`adapter_ready` false) and no sign-in is allowed. A sign-in connection shows the vendor app's status (Signed in, Not signed in, App not installed, Not allowed, Unknown), a **Sign in** button and, when the app is missing, **Install app**. "Sign in" only opens the vendor's window; the status is then asked again every 3 seconds for up to 5 minutes.
- A "Fallback order per employee" button when `onOpenFallback` is passed.

## API keys

The key is typed into an uncontrolled `type="password"` field. At submit it is read once from the field, the field is cleared at the same moment, and the key goes to `addAccount` or `updateAccount`. It is never put in React state, never logged and never shown again. If the save fails, the owner types it again. When editing, the field is empty and only a newly typed key is sent. Moving a connection with a saved key to another address asks for the key again, as `AccountPatch` in the gateway requires.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Data types (mirroring `aai-gateway` where it has them) and the `ProviderDashboardApi` adapter interface |
| `logic.ts` | Pure logic: grouping and search, health and status wording, subscription banners, connection kinds, billing, test cost, balance and limit text, spending cap, token limits, priority reordering, form validation and payloads |
| `ProviderDashboard.tsx` | `ProviderDashboard` (loads through the adapter) and `DashboardBody` (the screen once data is in) |
| `ProviderCard.tsx`, `AccountDetails.tsx`, `AccountDialog.tsx`, `BillingFacts.tsx` | Vendor card, opened connection, add/edit dialog, documented billing list |
| `provider-dashboard.css` | Styles, tokens only; imported by `ProviderDashboard.tsx` |
| `logic.test.ts`, `ProviderDashboard.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (fixtures are never imported by the screen) |

## Wiring steps

The command table is in `docs/development/INTEGRATION_PLAN.md` §3.2; the type rows are §7.5 (P1-P10).

1. **Map existing commands** in a new `lib/api-provider-dashboard.ts` that exports one module-level `providerDashboardApi: ProviderDashboardApi` (keep its identity stable; the screen reloads when `api` changes). Use the typed `call<T>()` wrappers in `lib/api.ts`:
   - `listProviders`: `provider_catalog`. `regions` (with `base_url`), `base_url_template`, `adapter_ready` and `plans_not_to_use` come straight from `ProviderDescriptor`. `test_billing` is `plannedTestBilling(descriptor)` from `lib/api-connection.ts`, the same rule as the gateway's `ConnectionTestPlan` ("not_billed" for local, "billed" for `minimal_chat`, otherwise "unknown"; never "free"). Add the fields marked "NOT IN BACKEND YET" in `types.ts`.
   - `listAccounts`: `accounts_list` joined with `models_list` (`enabled = !overrides.disabled`, `provider_max_output_tokens = info.max_output_tokens`), `max_tokens_per_request` from the model catalogue (`catalog_search { account }`), and this month's spend (`usage_summary { since: start of the UTC month, accountId }.known_cost_usd`). Append one row per `ext_agents_list` spec in `vendor_login` mode, with `connection: "subscription"`, `id` = spec id, `auth_method: "none"`, no base URL, cap or models.
   - `addAccount` / `updateAccount` / `removeAccount`: `account_add` / `account_update` / `account_remove`. The request types carry exactly the gateway's fields: pass them through unchanged. For a subscription id, `updateAccount` maps to `ext_agent_save` (name) / `ext_agent_set_enabled`, and `removeAccount` to `ext_agent_remove`.
   - `addSubscription`: `ext_agent_save` with the vendor's spec template (from `MUST_SUPPORT.md`) in `vendor_login` mode. Never `account_add`: the gateway refuses an account without a key ("requires an API key").
   - `testConnection`: `models_discover`, mapping `DiscoveryReport.models_found`, with `billing = listingTestBilling(provider)` (a model listing sends no chat request). Once src-tauri exposes the gateway's `test_connection`, map its `ConnectionTestReport` through `normalizeTestReport` (accepts the old `billed: bool` shape too). Time the call for `latency_ms`. On error, `failure_kind = ApiError.provider_kind` and `message = ApiError.message`.
   - `setPriority`: one `account_update { priority }` per update (or a new batch command). Subscription rows have no gateway priority; skip them.
   - `setModelEnabled`: `model_set_overrides` replaces the whole overrides object, so read the model's current `ModelEntry.overrides` and send it back with only `disabled` changed.
   - `setModelLimits`: `catalog_set_settings { key: { scope: { kind: "account", id, provider }, model_id }, patch: { max_tokens_per_request } }` (`null` clears).
   - `setSpendCap`: `account_update { monthly_limit_usd }`. This is the account's own cap; company and employee caps stay in `aai-budget`.
   - `getBalance`: return `{ kind: "not_available" }`, and `getRateLimits`: `{ source: "none", windows: [], observed_at: null, source_url: null }`. No commands exist for either.
   - `listExternalAgents`: `ext_agents_list`, mapping `Detection` and `ConnectionStatus`. The spec has no provider: map spec id to kind (`claude-code` → `anthropic`, `antigravity` → `gemini`).
   - `vendorLoginStatus(agentId)`: `ext_agent_status`. Map `cli_missing` → `app_not_installed` (message `looked_for`), `not_allowed_by_vendor_terms` → `not_allowed` (message `reason`), `unknown` → `unknown` (message `reason`); set `checked_at` to now.
   - `startVendorLogin(agentId)`: `ext_agent_open_login`. It resolves as soon as the window is open.
2. **Backend fields still missing.** Until they exist, the adapter returns the stated defaults:
   - on `ProviderDescriptor`: `group` (default: `local` → "local", OpenRouter, Hugging Face, Vercel, LiteLLM, Cloudflare, Replicate, Baseten → "aggregator", otherwise "cloud"), `status_page_url`, `setup`, `balance_api` (default false), `billing` (default `[]`, which shows "Not documented"), `connection_kinds` (default `["api_key"]`, or `["local"]` for local; add `"subscription"` where MUST_SUPPORT.md allows it), `vendor_login` (from the vendor's extagent spec: `agent_id`, `display_name`, `auth.vendor_login`, `auth.terms_source`; null when there is none). Fill them from `docs/integrations/providers/*.md` and `MUST_SUPPORT.md`. Never fill `billing` with anything those pages don't source.
   - Azure deployment names: no gateway field. Once one exists (or a command that removes a manual model, so deployments can be diffed), the dialog can offer an input again.
3. **Register commands** as the others are: `src-tauri/src/commands/`, `lib.rs`, `commands.list`, `capabilities/default.json`.
4. **Mount it** at **`/connections`** (label "Agents"; `/agents` is the runs page) in `app/routes.tsx`, and redirect `/accounts` there:
   ```tsx
   <ProviderDashboard
     api={providerDashboardApi}
     onOpenFallback={() => navigate("/employees")}
     onInstallPrereq={(kind, appName) => askEmployeeToInstall(kind, appName)}
     onChanged={() => queryClient.invalidateQueries({ queryKey: ["accounts"] })}
   />
   ```
   `onInstallPrereq` can open the same "missing tool" flow that asks the boss agent or an employee to install it. Without it, the "Install app" button is hidden.
5. **Navigation**: in `app/nav.ts`, the area `{ id: "connections", path: "/connections", label: "Agents", hub: "resources" }` replaces `accounts`; the existing `agents` area (runs) is relabelled "Runs". Add the command-palette entry.
6. **External links** use `<a target="_blank" rel="noreferrer noopener">`. If the webview does not open them in the browser, route them through the opener plugin.
