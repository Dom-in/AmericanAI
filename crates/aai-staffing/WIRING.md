# Wiring aai-staffing into the app

`aai-staffing` depends only on `aai-core`, `aai-storage` and `aai-security`.
It does not depend on the router, gateway, organisation, model catalogue or
task crates; the app (`aai-app` / the Tauri commands) adapts them through the
small types and traits below. Migration: `0042_staffing.sql`.

## 1. Inputs the app supplies

### Employees: loaded by id, never supplied

Every service call takes employee **ids** and loads the employee from the
organisation's `employees` table (`StaffingStore::load_subject`), so a caller
cannot claim another company or a higher position. What is read:

| `StaffingSubject` field | From the `employees` row |
|----------------|------|
| `employee_id`, `company_id`, `name` | columns of the same name |
| `position`     | `role_kind` (`ceo`, `director`, `manager`, `specialist`) |
| `uses_tools`   | `profile.tool_permissions` not empty, or `profile.model_policy.requires_tools` (default true, as in `aai_org::ModelPolicy`) |
| `needs_vision` | `profile.model_policy.requires_vision` (default false) |

An unknown id is `NotFound`. The pure functions (`eligible`,
`validate_chain`, `propose_chain`) still take a `StaffingSubject` for tests
and the router's snapshot, which the service builds from these rows
(`snapshot(&[EmployeeId], catalogue)`).

### Connected models: `ModelCatalogue`

`fn available_models(&self) -> Vec<AvailableModel>`: one row per (account,
model) that is connected, enabled and available now. Use `CatalogueSnapshot`
for a loaded list. Where the data comes from:

| `AvailableModel` / `ModelFacts` field | `aai-models` (`CatalogEntry`) | gateway `ModelInfo` fallback |
|---|---|---|
| `account_id`, `account_name`, `provider_name` | `account_id` (skip provider-wide rows without an account), account display name, provider descriptor name | `provider_accounts` |
| `facts.key` | `ModelKey::new(provider.as_str(), model_id)` (snake_case provider kind) | same |
| `facts.local` | `local` | provider descriptor `local` |
| `facts.capabilities` | `capabilities` (`Yes`/`No`/`Unknown` per capability; an *inferred* capability should be mapped to `Unknown` unless the owner confirmed it) | `Capabilities` (`Support`) |
| `facts.context_window` | `context_window` | `context_window` |
| `facts.price` | `access.tier` free → `Price::FreeTier`; `local` → `Price::Local`; `pricing` → `Price::paid(in, out)` (USD only; another currency → `Price::Unknown`); nothing → `Price::Unknown` | `pricing` (`is_free()` → `FreeTier`) |

Include only entries with `available && settings.enabled` (and, when
`settings.allowed_companies` is set, only for subjects of those companies:
filter the list per company before calling). An unknown price must stay
`Price::Unknown`; it is never free.

### Probe results: `ModelFacts::probe`

For local models the owner probed, `AppCore::connected_pool` (aai-app
`staffing/pool.rs`) sets `facts.probe` from the latest probe of that
account's model. Measured beats reported: a failed tool check makes the model
ineligible for any employee that uses tools (`failed_tool_probe`), a failed
JSON check for planners (`failed_json_probe`), and a context limit seen by
the probe caps the usable window (`context_too_small`). A check with no
usable answer leaves the catalogue's value. A failed tool probe also caps the
tier suggestion at Light.

### Measured reviews: `ReviewStatsSource`

`fn review_stats(&self, model: &ModelKey) -> Option<ModelReviewStats>`, from
the app's own records only (`ReviewSnapshot` for a loaded map):

- `reviewed` / `accepted`: tasks whose first review decision (the
  `task_status_history` rows `aai-workforce::LessonRecorder::review_stats`
  already reads) followed work done by this model, attributed through
  `model_usage (task_id, account_id, model_id)` joined to the account's
  provider. A task worked by several models counts for the model of its last
  successful request before the review.
- `change_requests`: send-back decisions on those tasks.
- `failures`: runs on the model that ended failed (`agent_runs` with the
  model in `state`, or `model_usage.success = 0` grouped per run).
- `since`: the oldest decision counted.

Never estimate or import benchmark numbers here. When nothing is recorded,
return `None`.

## 2. Router: chain and eligibility

The router's fallback module (`aai_router::fallback`) has the hooks:

- **Eligibility** goes through `aai_router::fallback::CandidateFilter`. The app
  implements it with a `PolicySnapshot` (from `StaffingService::snapshot(&employee_ids, catalogue)`):

  ```rust
  struct StaffingFilter(Arc<aai_staffing::PolicySnapshot>);

  #[async_trait]
  impl CandidateFilter for StaffingFilter {
      async fn check(&self, employee: EmployeeId, c: &Candidate) -> Result<router::Eligibility, String> {
          let key = ModelKey::new(c.provider.as_str(), &c.model_id);
          Ok(match aai_staffing::EligibilityPolicy::check(&*self.0, employee, &key) {
              aai_staffing::Eligibility::Eligible { .. } => router::Eligibility::Eligible,
              aai_staffing::Eligibility::NotEligible { reasons } => router::Eligibility::NotEligible {
                  reasons: reasons.into_iter().map(|r| r.message).collect(),
              },
          })
      }
  }
  ```

  Every candidate passes it: chain steps *and* the router's own ranking, so
  a boss never silently falls back to a weak model. When nothing passes, the
  router returns its `NoEligibleOption` ("waiting for the owner"), the same
  outcome as `aai_staffing::RouteDecision::WaitForOwner` from
  `filter_candidates`. Rebuild the snapshot when tiers, requirements,
  overrides, employees or connected models change (or per turn; it is a
  handful of small queries). A snapshot fails closed: an employee missing
  from it is not eligible for anything.

- **The chain**: `StaffingService::chain(employee)` returns the stored
  `Chain` (or `None`: use the router's default chain). Convert it to the
  router's `FallbackChain` passed to `Router::effective_chain(Some(..))`:

  | staffing block | router |
  |---|---|
  | `try` / `provider` | `ChainEntry::model(model_id).on_provider(ProviderKind)` |
  | `try` / `account` or `local` | `ChainEntry::model(model_id).on_account(account_id)` |
  | `max_attempts` | `StepRules.max_attempts` |
  | `on_failure` | `StepRules.advance_on`: the router `FailureKind`s whose `FailureCondition::for_failure_kind` intersects the block's list (`any` = every kind except `invalid_request`) |
  | `wait` | `StepRules.backoff_ms` of the *following* step's first attempt, or the runtime sleeps `seconds` before choosing again |
  | `ask_owner` | `only_listed = true` and, when the chain is exhausted, pause the work and notify the owner |
  | `stop` | `only_listed = true` and mark the work failed when exhausted |

  A staffing chain is always exclusive (`only_listed = true`): after the last
  block the router must not fall back to its own ranking. Before each run the
  app should also run `validate_chain` again (tiers may have changed since
  the save); a block that became ineligible is skipped by the filter anyway.
- **Moving on**: the runtime asks `TryStep::moves_on_kind(failure_kind)` (or
  the router's `after_failure` with the converted rules). A kind with no
  condition never moves on.

## 3. App commands for the UI

All take the acting session's `Actor`; writes refuse non-human actors.
Errors map to the usual command error (`StaffingError::ChainRejected` carries
per-block `ChainProblem { step, step_id, message }` for the editor).

| Command (suggested name) | Service call | Returns |
|---|---|---|
| `staffing_list_tiers` | `list_tiers()` | `TierAssignment[]` (unlisted models are unrated) |
| `staffing_set_tier { provider, model_id, tier, note }` | `set_tier(actor, key, tier, note)` (owner/admin; `unrated` clears) | `TierChange` |
| `staffing_tier_history { provider, model_id }` | `tier_history(key)` | `TierChange[]` |
| `staffing_suggest_tiers` | `suggest_tiers(catalogue, reviews)` | `SuggestionRow[]` with `label` "suggested from: ..."; accepting one is a `set_tier` with the label as note |
| `staffing_get_requirements` / `staffing_set_requirements` | `requirements()` / `set_requirements(actor, reqs)` | `Requirements` |
| `staffing_get_family_hints` / `staffing_set_family_hints` | `family_hints()` / `set_family_hints(actor, hints)` | `FamilyHint[]` (empty by default) |
| `staffing_get_suggest_rules` / `staffing_set_suggest_rules` | `suggest_rules()` / `set_suggest_rules(actor, rules)` | `SuggestRules` |
| `staffing_eligibility { employee_id }` | `eligibility_for(employee_id, catalogue)` | `ModelEligibility[]` (every connected model, verdict and reasons) |
| `staffing_grant_override { employee_id, provider, model_id, reason }` | `grant_override(actor, employee_id, key, reason)` | `UnratedOverride` (who, session, when, why) |
| `staffing_revoke_override { employee_id, override_id, reason }` | `revoke_override(...)` | `()` |
| `staffing_list_overrides { employee_id }` | `overrides_of(employee)` | `UnratedOverride[]`, revoked included |

Block editor (`FallbackChainApi` in `fallback-blocks/types.ts`):

| Editor call | Service call |
|---|---|
| `getChain(employeeId)` | `chain(employee)` → `{ employee: { id, name, role_label }, chain: stored?.chain ?? null }`; keep `stored.version` for the next save |
| `saveChain(id, chain, "employee")` | `save_chain(actor, employee_id, chain, expected_version, note, catalogue)` → `{ saved: 1, skipped: [] }`, or `skipped` with the error text on `ChainRejected` / `Conflict` |
| `saveChain(id, chain, "company")` | `save_chain_for_many(actor, &employee_ids, chain, note, catalogue)` → `SaveResult` |
| `proposeChain(id)` | `propose_chain(employee_id, catalogue, reviews, prefs)` → `ChainProposal` (never saved by itself) |
| `listModels()` | `model_options(catalogue)` → `ModelOption[]` (tier from staffing) |
| `checkEligibility(id, chain)` | `eligibility_report(employee_id, chain, catalogue)` → `EligibilityReport` |

Also worth exposing: `chain_history(employee)` and `revert_chain(actor,
employee_id, to_version, expected_version, catalogue)` for undo, and
`propose_for_company(&employee_ids, ...)` for a company-wide auto-setup.

Owner actions here (tier changes, overrides, chain saves) should also be
appended to the security audit log by the command layer, like other owner
actions; the staffing tables already keep who, session, when and why.

## 4. Where `aai-models` plugs in

- It is the preferred source for `ModelCatalogue` (table in section 1). Its
  `family` label may feed `FamilyHint` matching only as data the owner sees;
  staffing never treats a family as proof of quality, and ships no hints.
- Its owner settings (`enabled`, `allowed_companies`) filter the list before
  staffing sees it.
- The registry's 1-5 `tier` override and `Candidate.tier` are a separate,
  older rating. Staffing tiers (`staffing_model_tiers`) are what eligibility
  uses; the UI should show and edit those.

## 5. The Agents pool and boss set-up

### Building the pool

`ConnectedPool` is the one list of everything the owner connected; build it
per decision and pass it wherever a `ModelCatalogue` is asked for (it
implements the trait with its `ready` entries only).

| Connection | `kind` | `connection_id` | `status` from | `facts.price` |
|---|---|---|---|---|
| API-key account (gateway) | `api_key` | account id | account enabled + health + model listed | catalogue price, else `Unknown` |
| Subscription sign-in through a vendor CLI (`aai-extagent`, in progress) | `subscription` | the id the CLI connection is registered under (an `AccountId`, so chains can name it) | signed in / usage limit / CLI present | `Subscription` |
| Local model | `local` | the local account id | server reachable + model listed | `Local` |

Capabilities of CLI-driven models come from what the CLI or the catalogue
reports; unknown stays `Unknown` (and fails tool or structured-output
requirements until known). Fill the display `tier` with
`pool.with_tiers(&svc.tier_book().await?)`; eligibility never reads it.

Running a CLI-backed step is the router's/runtime's job: a chain block
naming a subscription connection must be routed to the extagent runner
instead of the HTTP gateway. Until that exists the router should treat such
blocks as unavailable (move to the next block), never as "any model".

### Company creation

1. UI: owner picks the CEO's model and chain from `model_options(pool)` (or
   accepts `propose_chain(ceo_id, pool, ...)`), then `save_chain(owner, ceo_id,
   chain, None, note, pool)`. CEO chains are owner-only; no boss path writes one.
2. UI: the company setting `set_boss_setup_mode(owner, company, mode)`
   (default `ask_me`).

### Boss tool for its hires

Expose one tool to boss employees, e.g. `set_up_hire_models(hire_id,
chain, reason)`, implemented by the app as:

```rust
let outcome = staffing.submit_boss_assignment(
    &Actor::Employee(boss_id),   // the running boss, never a human actor
    boss_id,                     // boss and hire are loaded from the database
    &BossAssignment { hire_id, chain, reason },
    &pool,
).await?;
// Return `outcome` (JSON) to the boss as the tool result.
```

Give the boss `model_options(pool)` and its hire's `eligibility_for(hire_id,
pool)` (or `propose_chain(hire_id, pool, ...)` as a starting point) as
read-only tools so it can choose well. Rejected outcomes carry the reasons;
`retry_limit_reached` and `off` mean stop and tell the owner.

### Owner commands

| Command | Service call |
|---|---|
| `staffing_get_boss_setup` / `staffing_set_boss_setup { company_id, mode }` | `boss_setup_mode(company)` / `set_boss_setup_mode(actor, company, mode)` |
| `staffing_list_boss_proposals { company_id }` | `boss_proposals(company)` (newest first; filter `pending` for the inbox) |
| `staffing_decide_boss_proposal { proposal_id, approve, note }` | `decide_boss_proposal(actor, proposal_id, approve, note, pool)` (the pending check, chain save and decision run in one `BEGIN IMMEDIATE` transaction) |
| `staffing_reset_boss_retries { employee_id }` | `reset_boss_retries(actor, hire_id)` |

Pending proposals belong in the owner's inbox/notifications; applied ones in
the activity feed and the audit log (who: the boss; rule: auto within rules).
