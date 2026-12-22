# Backend error codes for translation

How errors from the Rust backend reach the UI, the stable codes the UI translates,
and the Rust change list that makes the backend send those codes directly.

- UI side: `apps/desktop/src/lib/i18n/errors.ts` (`errorText(err, t)`, `errorCode(err)`, `scrub`)
- Messages: `apps/desktop/src/lib/i18n/locales/<locale>/errors.ts`, used as `t("errors.<code>")`
- Locales: en, pl, sv, de, es, fr, uk, pt-BR (81 keys each: 65 error codes, 16 feature names)

## 1. How errors travel today

Every command returns `ApiResult<T>`; the rejection is `ApiError`
(`apps/desktop/src-tauri/src/error.rs:8`), serialised as

```json
{ "code": "permission_denied", "message": "permission denied: emergency stop is engaged",
  "provider_kind": null, "retry_after_secs": null }
```

- `code` is `CoreError::code()` (`crates/aai-core/src/error.rs:41`): one of nine generic codes,
  plus `not_connected` from `ApiError::not_connected` (`error.rs:191`).
- `message` is the `Display` text of whatever error was converted. It is English, and for
  storage, internal, decode and network errors it can contain paths, URLs or response text.
- `provider_kind` is `ProviderError::kind()` (`crates/aai-gateway/src/error.rs:89`).
- TS side: `toAppError` / `AppError` (`apps/desktop/src/lib/api.ts:57-94`); chat turns carry a
  separate `TurnError { kind, class, message, retry_after_secs }` (`api.ts:377`, built in
  `crates/aai-app/src/chat.rs:193-205, 470-490`).
- Existing English copy for provider kinds: `apps/desktop/src/lib/failures.ts` (`failureCopy`).

Until the backend sends specific codes, `errorText` recognises the current English messages
(table `LEGACY` in `errors.ts`) and maps them to the codes below. Each entry should be deleted
once the Rust side sends its `key`.

## 2. Code table

Params are filled as `{name}` in the message. "Generic" is the `code` the backend sends today.

### 2.1 Generic codes (`ApiError.code`)

| Code | English | Params | Source |
|---|---|---|---|
| `error.not_found` | That item could not be found. It may have been deleted. | – | `CoreError::NotFound` `aai-core/src/error.rs:7` |
| `error.invalid` | That input was not accepted. | – | `CoreError::Invalid` `:10` |
| `error.conflict` | This clashes with a change made elsewhere. Reload and try again. | – | `CoreError::Conflict` `:13` |
| `error.permission_denied` | You are not allowed to do this. | – | `CoreError::PermissionDenied` `:16` |
| `error.approval_required` | This needs approval before it can go ahead. | – | `CoreError::ApprovalRequired` `:19` |
| `error.storage` | Reading or saving data failed. The log file ... has the details. | – | `CoreError::Storage` `:22` (message never shown) |
| `error.provider` | The AI provider returned an error. | – | `CoreError::Provider` `:25` |
| `error.internal` | Something failed inside AmericanAI. The log file ... has the details. | – | `CoreError::Internal` `:28` (message never shown) |
| `error.not_connected` | This feature is not connected yet. | – | `ApiError::not_connected` `src-tauri/src/error.rs:191` |
| `error.not_connected_feature` | {feature} is not connected yet. | `feature` (a `feature.*` key) | same, with a known feature name |
| `error.unknown` | Something went wrong. | – | anything unrecognised (Tauri rejection, junk) |

For `invalid`, `conflict`, `permission_denied` and `approval_required` with no specific code,
`errorText` shows the scrubbed English message (it is specific and useful) before the generic
line. For `storage`, `internal`, `provider`, `not_found`, `not_connected` it shows only the
translated generic line.

### 2.2 Provider failures (`provider_kind`, `TurnError.kind`)

Source: `ProviderError` `crates/aai-gateway/src/error.rs:15-38`, `kind()` `:89-102`; extra kinds
from `crates/aai-app/src/chat.rs` (`credential_store` :193, `no_route` :481, `internal` :205).

| Code | English | Params | Rust |
|---|---|---|---|
| `gateway.rate_limited` | The provider is throttling this account. Wait and retry, ... | – | `RateLimited` `:16` |
| `gateway.rate_limited_retry` | ... Retry in {seconds} s, ... | `seconds` (from `retry_after_secs`) | `RateLimited { retry_after: Some }` |
| `gateway.quota_exhausted` | This account has no quota or credit left. ... | – | `QuotaExhausted` `:18` |
| `gateway.auth` | The provider rejected the stored key. Replace it in AI Accounts. | – | `Auth` `:20` |
| `gateway.model_not_found` | The provider does not offer this model on this account. ... | – | `ModelNotFound` `:22` |
| `gateway.context_too_long` | The conversation is too long for this model. ... | – | `ContextTooLong` `:24` |
| `gateway.invalid_request` | The provider rejected the request as invalid. ... | – | `InvalidRequest` `:26` |
| `gateway.server` | The provider had a server problem. ... | – | `Server { status, message }` `:28` |
| `gateway.network` | The provider could not be reached. ... | – | `Network` `:30` |
| `gateway.timeout` | The provider did not answer in time. ... | – | `Timeout` `:32` |
| `gateway.unsupported` | This model cannot handle this request. ... | – | `Unsupported` `:34` |
| `gateway.missing_credential` | This account needs an API key. Add one in AI Accounts. | – | `MissingCredential` `:36` |
| `gateway.decode` | The provider's answer could not be understood. ... | – | `Decode` `:38` |
| `gateway.credential_store` | The system credential store could not be read. ... | – | `SecretError` `aai-gateway/src/secrets.rs:14`, `aai-app/src/chat.rs:193` |
| `gateway.no_route` | No account that offers this model is usable right now ... | – | `RouterError::NoRoute` `aai-app/src/chat.rs:481` |
| `gateway.internal` | Something failed inside AmericanAI while calling the provider. ... | – | `aai-app/src/chat.rs:205` |

### 2.3 Security and sign-in (`SecurityError`, `crates/aai-security/src/error.rs`)

Today all of these become `permission_denied` / `approval_required` / `internal` through
`From<SecurityError> for CoreError` (`:83-101`).

| Code | English | Params | Rust |
|---|---|---|---|
| `security.invalid_credentials` | Sign-in failed. Check what you entered and try again. | – | `InvalidCredentials` `:33` |
| `security.reauth_required` | Enter your passphrase again to do this. | – | `RequiresReauth` `:28` |
| `security.locked_out` | Too many failed attempts. Try again after {until}. | `until` (RFC 3339) | `LockedOut { until }` `:36` |
| `security.session_invalid` | Your session has ended. Sign in again. | – | `SessionInvalid` `:40` |
| `security.requires_approval` | This needs approval from a {role} or higher. | `role` | `RequiresApproval { by, action }` `:24` |
| `security.denied` | You are not allowed to do this. | – | `Denied` `:20` (detail stays in `message`) |
| `security.audit_integrity` | The audit trail failed its integrity check. Nothing was changed. | – | `AuditIntegrity` `:44` |
| `security.key_store` | The key store could not be used. ... | – | `KeyStore` `:47` |
| `security.crypto` | An encryption step failed. ... | – | `Crypto` `:50` |

### 2.4 App lock and session (`apps/desktop/src-tauri/src/state.rs`)

| Code | English | Params | Rust |
|---|---|---|---|
| `session.locked` | AmericanAI is locked. Enter your passphrase to continue. | – | `locked_error()` `state.rs:525` |
| `session.unavailable` | No one is signed in in this window. Restart AmericanAI. | – | `authority()` `state.rs:282` |
| `session.no_passphrase` | Set a passphrase in Settings first; ... | – | `lock()` `state.rs:386` |
| `session.no_passphrase_user` | Nobody can sign in with a passphrase yet. | – | `single_candidate` `state.rs:518` |
| `session.choose_user` | Choose who is signing in. | – | `single_candidate` `state.rs:519` |

### 2.5 Policy refusals (several crates; generic code `permission_denied`)

| Code | English | Params | Rust (examples) |
|---|---|---|---|
| `policy.emergency_stop` | The emergency stop is on. Nothing runs until it is released. | – | `aai-app/src/lib.rs:669`, `aai-app/src/work.rs:128,609,633,949`, `aai-app/src/automations/mod.rs:564`, `aai-app/src/planner_adapters.rs:501`, `aai-bridge/src/error.rs:70`, `aai-workforce/src/mcp_tools.rs:502` |
| `policy.human_only` | Only a signed-in person can do this. | – | `aai-org/src/pause/mod.rs:138`, `aai-staffing/src/service.rs:32`, `aai-budget/src/authority.rs:38` |
| `policy.outside_scope` | This company is outside your access. | – | `aai-assistant/src/staff/service.rs:27`, `aai-jobs/src/gate.rs:63`, `aai-budget/src/authority.rs:44` |
| `policy.role_cannot` | A {role} cannot do this. | `role` | `aai-assistant/src/staff/service.rs:21`, `aai-jobs/src/gate.rs:57` |
| `policy.device_revoked` | The paired device "{device}" has been revoked. | `device` | `aai-workforce/src/bridge_work.rs:316` |
| `policy.device_not_allowed` | The paired device "{device}" is not allowed to run tasks. | `device` | `aai-workforce/src/bridge_work.rs:322` |

#### Refusals the owner can put right

`aai-core/src/refusal.rs` lists what can stop a person in ordinary work (stops, pauses, limits, no
AI, a missing decision). `CoreError::Refused` carries the code; the payload has

- `code`: the general category, as before;
- `key`: `refusal.<code>`, for example `refusal.employee_busy`;
- `params`: the facts the sentence names (short names and numbers);
- `about`: the ids of the task, employee or company it is about, never shown.

The text is `refusals.<code>.why` and `refusals.<code>.do` (`locales/<l>/refusals.ts`), and
`lib/refusals.ts` gives each code one button to the place where the owner decides. A button never
allows, spends or releases anything by itself. To add a code: the enum, `lib/refusal-codes.json`
(with the facts its text uses), the texts in all eight languages and a step. Tests on both sides
fail until all of them are there. `task_hold` returns the same refusal for a task nobody has
pressed Start on yet.

Other `PermissionDenied(format!(..))` refusals (about 40, in aai-comms, aai-org, aai-jobs,
aai-staffing, aai-workforce/learning.rs, aai-toolkit `PolicyDenied`) keep the generic code and
show their scrubbed English text until each gets its own key.

### 2.6 Command-specific (`apps/desktop/src-tauri/src/commands`)

| Code | English | Params | Rust |
|---|---|---|---|
| `backup.no_restore_staged` | No restore is staged, so there is nothing to apply. | – | `commands/backups.rs:105` |
| `bundle.preview_not_found` | That import preview has expired. Open the file again. | – | `commands/bundle.rs:53` |
| `bundle.human_only` | An import must be applied by a signed-in person. | – | `commands/bundle.rs:113` |
| `undo.files_changed` | The files of this work changed after you opened it, so nothing was restored. Look at the list again. | – | `commands/undo.rs` |
| `digest.bad_date` | "{date}" is not a date (YYYY-MM-DD). | `date` | `commands/digest.rs:43` |
| `planning.human_only` | Planning decisions are made by a signed-in person. | – | `crates/aai-app/src/planning.rs:237` |
| `ext_agent.owners_own` | Only the owner can do this. The agent app works on the owner's own account and plan, so ask the owner. | – | `crates/aai-app/src/ext_agents.rs` `OWNERS_OWN_ACCOUNT` |
| `ext_agent.owners_plan` | Only the owner can do this. It uses the owner's own ChatGPT plan, so ask the owner. | – | `crates/aai-app/src/ext_agents.rs` `OWNERS_OWN_PLAN` |

### 2.7 Updater (`apps/desktop/src-tauri/src/updater.rs`, `api_error` at `:195`)

| Code | English | Params | Rust |
|---|---|---|---|
| `update.not_configured` | Updates are not set up for this build. Install new versions by hand. | – | `NOT_CONFIGURED` `:27`, `problem()` `:63` |
| `update.bad_public_key` | The update key in this build is not valid, so updates are turned off. | – | `problem()` `:67` |
| `update.insecure_endpoint` | The update address {url} is not HTTPS, so updates are turned off. | `url` | `problem()` `:72` |
| `update.release_not_found` | The update server did not return a valid release file. ... | – | `network_error` `:233` |
| `update.no_platform_entry` | The release has no download for this system ({target}). | `target` | `network_error` `:237` |
| `update.check_failed` | Checking for updates failed. Check the connection and retry. | – | `network_error` `:241` (detail dropped) |
| `update.start_failed` | The updater could not start. | – | `:274` |
| `update.check_first` | Check for updates first. | – | `:304` |
| `update.download_first` | Download the update first. | – | `:370` |
| `update.download_superseded` | Another update check ran during the download. Download again. | – | `:328` |
| `update.recheck_failed` | The update server could not be asked whether this version is still offered. Nothing was installed. | – | `confirm_offered` |
| `update.withdrawn` | This version is no longer offered. Nothing was installed. | – | `refusal` |
| `update.replaced` | Another package is offered now. Nothing was installed. Download it again. | – | `refusal` |
| `update.dev_build` | This is a development build. Updates can be checked but not installed. | – | `:360` |
| `update.signature_mismatch` | The downloaded update no longer matches its signature and was discarded. | – | `:378` |
| `update.installer_failed` | The installer could not be started. | – | `:386` |

### 2.8 Feature names for `error.not_connected_feature`

`ApiError::not_connected(feature)` call sites (English name -> key):

| Key | English | Rust |
|---|---|---|
| `feature.assistant_staff_proposal` | Carrying out an accepted staff proposal | `commands/assistant.rs:164` |
| `feature.checkup_fix` | Applying a setup fix | `commands/checkup.rs:35` |
| `feature.ci_watch` | CI watching | `commands/ci_watch.rs:8` (FEATURE) |
| `feature.ext_agent_signin` | Signing in to an agent with a subscription | `commands/ext_agents.rs:10` |
| `feature.git_connect` | Connecting a repository | `commands/git.rs:22` |
| `feature.grant_from_approval` | Turning an approval into a grant | `commands/grants.rs:17` |
| `feature.jobs_hiring` | Hiring from a job profile | `commands/jobs.rs:17` |
| `feature.model_catalog_refresh` | Refreshing the model catalogue | `commands/model_catalog.rs:37` |
| `feature.notify` | Desktop notifications | `commands/notify.rs:8` |
| `feature.ownerlink` | Telegram phone approvals | `commands/ownerlink.rs:8` |
| `feature.prereqs_install` | Installing missing tools | `commands/prereqs.rs:8` |
| `feature.project_setup` | Project setup | `commands/project_setup.rs:8` |
| `feature.repo_sync` | Repository sync | `commands/repo_sync.rs:9` |
| `feature.company_wizard` | Creating a company with the wizard | `commands/staffing.rs:417` |
| `feature.staffing_pool` | Staffing with the connected model pool | `commands/staffing.rs:26` (POOL) |
| `feature.skill_from_run` | Saving a run as a skill | `commands/skill_proposals.rs:112` |

Line numbers are as of 2026-12-18; several of these files were being edited at the time.

## 3. Proposed wire shape

```json
{ "code": "provider", "key": "gateway.rate_limited", "params": { "seconds": 20 },
  "message": "rate limited (retry after 20s)",
  "provider_kind": "rate_limited", "retry_after_secs": 20 }
```

The brief proposed `{ code: "gateway.rate_limited", params, message }`. The dotted code goes in a
**new `key` field** instead of replacing `code`, because the UI branches on the generic code:
`ErrorCode` union (`api.ts:19`), `features/repositories/logic.ts:656` (`conflict`),
`features/workspace/WorkspacePage.tsx:359` (`permission_denied`), the `not_connected` handling,
and `failures.ts` `errorReference`. `errorText` accepts both forms (a dotted `code` with no `key`
works too), so the director can still choose to overload `code` later.

Rules:
- `key` is stable once shipped; never reuse a key for a different meaning.
- `params` values are short, user-facing, and secret-free (names, roles, seconds, dates). Never
  ids, paths, URLs with query strings, response bodies or keys. The UI scrubs them anyway.
- `message` stays English and is the fallback when a locale lacks the key. For `storage` and
  `internal` the UI never shows it.

## 4. Rust change list (for the director; not done here)

1. `apps/desktop/src-tauri/src/error.rs` `ApiError` (`:8`): add
   ```rust
   /// Stable dotted code the UI translates (docs/i18n/ERROR_CODES.md). None = generic only.
   #[serde(skip_serializing_if = "Option::is_none")]
   pub key: Option<Cow<'static, str>>,
   #[serde(skip_serializing_if = "serde_json::Map::is_empty", default)]
   pub params: serde_json::Map<String, serde_json::Value>,
   ```
   and a builder `fn with_key(mut self, key: &'static str) -> Self` /
   `fn param(mut self, name: &str, v: impl Into<Value>) -> Self`.
   Initialise `key: None, params: Map::new()` in every struct literal: `From<CoreError>` (`:22`),
   `From<GatewayError>` provider arm (`:35`), `not_connected` (`:191`), and `updater.rs:198`.
2. `From<GatewayError>` provider arm (`error.rs:35`): `key = format!("gateway.{}", p.kind())`;
   when `RateLimited { retry_after: Some(d) }`, use `gateway.rate_limited_retry` and
   `params.seconds = d.as_secs()`.
3. `ApiError::not_connected(feature)` (`error.rs:189`): change the parameter to
   `(feature_key: &'static str, english: &str)`, set `key = "error.not_connected_feature"`,
   `params.feature = "feature.<feature_key>"`; update the 16 call sites in §2.8 (each `const FEATURE`
   gets a key beside its English name).
4. `aai-core` `CoreError` (`crates/aai-core/src/error.rs`): to carry keys through the `via_core!`
   bridge without touching every crate, add one variant-agnostic wrapper:
   `Keyed { inner: Box<CoreError>, key: &'static str, params: Vec<(&'static str, String)> }` with
   `code()` delegating to `inner` and `Display` = `inner`'s. `From<CoreError> for ApiError`
   (`error.rs:20`) unwraps it into `key`/`params`. Alternative with less churn: only the
   desktop-layer refusals in steps 5-7 set keys, and crate refusals keep the legacy matcher.
5. `apps/desktop/src-tauri/src/state.rs`: `locked_error` `:525` -> `session.locked`;
   `authority()` `:282` -> `session.unavailable`; `lock()` `:385` -> `session.no_passphrase`;
   `single_candidate` `:518` -> `session.no_passphrase_user`, `:519` -> `session.choose_user`.
6. `From<SecurityError> for CoreError` (`crates/aai-security/src/error.rs:83`): with step 4, wrap
   `InvalidCredentials` -> `security.invalid_credentials`, `RequiresReauth` ->
   `security.reauth_required`, `LockedOut { until }` -> `security.locked_out` + `until`,
   `SessionInvalid` -> `security.session_invalid`, `RequiresApproval { by }` ->
   `security.requires_approval` + `role = by.as_str()`, `AuditIntegrity` / `KeyStore` / `Crypto` ->
   `security.audit_integrity` / `security.key_store` / `security.crypto`.
7. Commands: `backups.rs:105` -> `backup.no_restore_staged`; `bundle.rs:53` ->
   `bundle.preview_not_found`; `bundle.rs:113` -> `bundle.human_only`; `digest.rs:43` ->
   `digest.bad_date` + `date`; `aai-app/src/planning.rs:237` -> `planning.human_only`.
8. `updater.rs`: give `api_error` (`:195`) a `key` argument and pass the keys in §2.7;
   `problem()` (`:61`) returns `(key, english)` (`update.insecure_endpoint` with `url`);
   `TargetNotFound(t)` passes `target`. Keep the error detail in the log only
   (`check_failed`, `start_failed`, `signature_mismatch`, `installer_failed`).
9. Emergency stop (`aai-app/src/lib.rs:669`, `work.rs`, `automations/mod.rs:564`,
   `planner_adapters.rs:501`, `aai-bridge/src/error.rs:70`) -> `policy.emergency_stop`.
   The other policy keys in §2.5 follow when step 4 lands.
10. Tests: extend `error.rs` tests (`provider_failures_keep_their_classification`) to assert
    `json["key"] == "gateway.rate_limited_retry"` and `json["params"]["seconds"] == 20`, and that a
    plain `CoreError::Invalid` serialises with no `key`.

TS follow-up (outside this change, `api.ts`): add `key?: string; params?: Record<string, string | number>`
to `ApiErrorPayload` and `AppError`, copied in `toAppError`. `errorText` already reads both.
When a key is sent by Rust, delete its line from `LEGACY` in `errors.ts`.
