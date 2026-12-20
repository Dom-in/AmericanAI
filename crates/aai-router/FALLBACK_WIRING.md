# Wiring the universal fallback (aai-router → aai-workforce / aai-app)

`aai-router` now owns failover decisions for employee runs: account rotation,
per-employee chains, circuit breakers, switch-back and the "right model for
the position" hook. Nothing outside `crates/aai-router` (and migration
`0035_router_fallback.sql`) was changed. This note lists what the other
crates must call. Module docs: `crates/aai-router/src/fallback/mod.rs`.

## Status (v0.1.1)

Wired in `aai-app/src/run_hooks/models.rs` (`GuardedModels`, the engine's
`ModelClient`): steps 1 to 4 below. The employee id reaches `select` through
the run's model policy (`run_context.employee_id`, stamped by
`ContextDirectory`); runs started before that use `RoutedModels`. Chain
precedence: the employee's own order, then `router.default_fallback_chain`,
then the workforce's `routing.fallback_order` (AI Resources saves both).
`Stop` from the step rules (a kind the step may not move on from) makes the
next choice for that employee wait instead of taking the next option. Not
wired: `with_candidate_filter` (aai-staffing) and `with_cost_catalog`
(aai-models).

## What already works without wiring

- `Router::chat` / `chat_stream` (app chat, assistant): failures count against
  circuit breakers; after an account-level failure (rate limit, usage limit,
  auth, outage, network) the same model on another account of the same
  provider is tried before any other model; half-open breakers admit one real
  trial; a success closes the breakers.
- `Router::explain` (used by `RoutedModels::select` today) already hides
  options whose breaker is open (`ExclusionReason::CircuitOpen`).

## aai-workforce (`src/models.rs`, `RoutedModels`)

1. **Choose** with the router instead of re-sorting `explain` output:

   ```rust
   let chain = router.effective_chain(employee_chain.as_ref()).await?; // supplied chain, else global default
   let d = router.choose_for_employee(employee_id, &chain, &routing_request, &exclude_as_router_refs).await?;
   // d.choice.candidate -> runtime ModelRef; d.choice.rules -> step rules; d.state -> UI
   ```

   Convert today's `AgentModelPolicy.fallback_order` (`FallbackEntry
   { account_id, model_id: Option }`) to `FallbackChain`:
   `ChainEntry { target: ChainTarget { account_id: Some(a), model_id, provider: None }, rules: Default }`
   (the router fills in the provider from the account). `only_listed` maps
   one-to-one. The owner's global default moves from the workforce key
   `routing.fallback_order` to `Router::set_default_fallback_chain`
   (settings key `router.default_fallback_chain`); migrate once, then read
   only the router's.

2. **Report every provider call** made through the gateway directly:

   ```rust
   Err(GatewayError::Provider(e)) => { router.record_failure(&model_ref, &FailureReport::from(&e)).await?; }
   Ok(_) => { router.record_success(Some(employee_id), &model_ref).await?; }
   ```

   `record_success` returns `Some(FallbackState)` when the employee just
   returned to its preferred option (an event is already published).
   Workforce `ModelFailure` can be mapped with
   `FailureReport::new(kind, message).with_retry_after(..)`.

3. **Retry vs. move on**: replace the fixed `RetryConfig` loop with
   `fallback::after_failure(&d.choice.rules, &report, attempts_on_step, &StepDefaults::default())`:
   `RetrySame { after_ms }` → sleep and resend; `NextOption` → return the
   failure so the runtime writes the handover and calls `select` again with
   the failed model in `exclude`; `Stop { reason }` → fail/wait for the owner.

4. **Errors to surface** from `choose_for_employee`:
   - `RouterError::OptionsExhausted` → `FailureKind::NoRoute`; the message
     lists each option and why it is out. The runtime's existing "wait and
     resume when an account recovers" applies.
   - `RouterError::NoEligibleOption` → a *blocked / waiting for the owner*
     status, **not** a retry with a weaker model (maps to
     `CoreError::ApprovalRequired`).

5. **Handover**: unchanged. The runtime already persists a `HandoverReport`
   before calling `select` again; the router never duplicates it. Every
   switch the router decides publishes `EventKind::ModelFallback` with
   `phase` = `entered` | `switched` | `recovered`, `from`, `to`, `reason`,
   `since`, `employee_id`, `automatic: true`, summary
   "Switched from X to Y because Z".

## aai-staffing (new crate) hooks

- `Router::with_candidate_filter(Arc<dyn CandidateFilter>)`: implement
  `check(employee, &Candidate) -> Result<Eligibility, String>` from the
  `EligibilityPolicy` (`Eligible` / `NotEligible { reasons }`). Default is
  `AllowAll`.
- Per-employee chains: build a `FallbackChain` whose `ChainEntry` steps carry
  `target` (provider and/or account, optional model) and `rules: StepRules
  { advance_on: Vec<FailureKind>, max_attempts, backoff_ms }`; pass it to
  `effective_chain(Some(&chain))`. It replaces the default ordering whenever
  it has steps.

## aai-models (catalogue) hook

`Router::with_cost_catalog(Arc<dyn CostCatalog>)`: implement
`facts(provider, model_id) -> Option<CostFacts { free_tier, input_per_mtok, output_per_mtok }>`.
Only known facts are used; unknown stays unknown (never free).

## aai-app (Tauri commands / UI)

- Employee page: `router.fallback_status(employee) -> Option<FallbackState
  { preferred, current, since, reason }>` → "On fallback since {since}: {reason}".
- AI Resources: `router.breakers()` (open and half-open breakers, with scope,
  reason, `until`, `needs_owner`).
- When the owner saves a new key or tops up an account, call
  `router.clear_account_breakers(account)` next to `gateway.reset_health`.
  Auth breakers never re-open by themselves; an `AccountHealthChanged`
  event with `needs_owner: true` / `source: "router_breaker"` tells the owner.
- Settings: edit the global chain with `default_fallback_chain` /
  `set_default_fallback_chain`.
- New `ExclusionReason` variants (serde `kind`): `circuit_open`,
  `already_failed`, `not_in_fallback_chain`, `not_eligible`. A TypeScript
  switch over exclusion kinds needs these cases.
- New `RouterError` variants `OptionsExhausted` and `NoEligibleOption`;
  `chat.rs`'s `classify_routing` falls into its `other =>` arm today, which
  is acceptable because `Router::chat` never returns them.

## Not done here (by design)

- No probe requests: recovery is a real turn on a half-open breaker.
- Gateway account health stays authoritative for the gateway; router
  breakers are an additional, finer layer. A candidate is skipped while
  either says so.
