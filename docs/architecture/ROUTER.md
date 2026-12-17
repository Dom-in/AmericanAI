# Router

`aai-router` decides which account and model should serve a request, explains
that decision, and (through `Router::chat`) retries and falls back when the
chosen model fails. It sits above the gateway, which only ever makes one
attempt through one named account.

**Status: Built and tested; not wired into the application.** Tests:
[crates/aai-router/tests/routing.rs](../../crates/aai-router/tests/routing.rs)
(10), [fallback.rs](../../crates/aai-router/tests/fallback.rs) (15),
[streaming.rs](../../crates/aai-router/tests/streaming.rs) (6) and unit tests
in [src/selection/tests.rs](../../crates/aai-router/src/selection/tests.rs).
The desktop chat does not use the router: the user picks an account and model
per message. Agent runs use only `Router::explain` (selection); see
[WORKFORCE.md](WORKFORCE.md).

## Model

```rust
pub struct RoutingRequest {
    pub chat: ChatRequest, pub task_kind: ..., pub complexity: Complexity,
    pub objective: Objective, pub extra_capabilities: ..., pub min_context_tokens: ...,
    pub reserved_output_tokens: ..., pub allow_context_fitting: bool,
    pub preferences: ModelPreferences, pub ctx: CallContext,
}
```

Source: [src/request.rs](../../crates/aai-router/src/request.rs).

| Type | Values |
|------|--------|
| `Complexity` | `Trivial`, ... `Frontier`; mapped to tiers 1 to 5 |
| `Objective` | `Cheapest`, `Balanced`, `Best`, `Fastest` |
| `Capability` | `Tools`, `Vision`, `StructuredOutput`, `Streaming`, `Reasoning`, `AudioInput`, `Embeddings` |
| `ModelPreferences` | `pinned_account`, `pinned_model`, `preferred_models`, `excluded_providers`, `excluded_accounts`, `excluded_models`, `local_only`, `account_group`, `max_cost_per_request_usd`, `require_known_pricing`, `max_tier`; combined with `merged_with` |
| `ModelRef` | `account_id`, `model_id`. Not the same type as `aai_runtime::ModelRef` |

## Selection

Selection is a pure function over a snapshot of accounts, models and stats
([src/selection.rs](../../crates/aai-router/src/selection.rs),
[src/scoring.rs](../../crates/aai-router/src/scoring.rs)):

1. **Exclude** every candidate that cannot serve the request, recording an
   `ExclusionReason` (missing or disabled account, monthly limit reached, cooling down, missing
   capability, context too small, excluded by preference, over the cost cap,
   unknown price when `require_known_pricing`, and so on).
2. **Score** the remainder with `ScoringWeights`. Balanced defaults:
   capability 1, tier fit 2, cost 1.5, speed 1, reliability 2, account
   priority 1, strengths 1.5, health 1, preferred 3. Each objective has its own
   weights.
3. **Order** by score. `Router::explain` returns the ordered candidates with
   their score parts and every exclusion with its reason.

Details that affect results:

- A model with unknown pricing gets a fixed cost score
  (`UNKNOWN_PRICE_SCORE = 0.4`); it is not treated as free.
- An account's `default_model` gets a bonus (`ACCOUNT_DEFAULT_SCORE = 0.8`),
  not a pin.
- Observed reliability and speed come from `router_model_stats`, blended with
  a prior until `SelectionConfig::min_samples` (5) samples exist.

## Execution

`Router::chat` and `Router::chat_stream` walk the ordered candidates.
`RouterConfig` defaults ([src/router.rs](../../crates/aai-router/src/router.rs)):

| Setting | Default |
|---------|---------|
| `max_attempts` | 8 |
| `max_retries_per_candidate` | 2 |
| `base_backoff` / `max_backoff` | 500 ms / 8 s, jitter 0.2 |
| `max_retry_after` | 10 s |
| `deadline` | 120 s |
| `context_shrink_factor` | 0.75 |

Behaviour by the gateway's failure class:

| Class | Router action |
|-------|---------------|
| Transient | Retry the same candidate with backoff, honouring `retry_after` up to `max_retry_after`; then move on |
| AccountUnavailable | Move to the next candidate; skip other models of that account |
| ModelIncompatible | Move on; for a context overflow, fit the context first when allowed |
| Fatal | Stop and return `RouterError::Fatal`; another model would fail the same way |

Each move publishes `model_fallback`. When candidates run out the error is
`RouterError::Exhausted` with reason `AllCandidatesFailed`, `AttemptCap` or
`Deadline`; when none was eligible it is `RouterError::NoRoute` with the
exclusions.

Streaming falls back only before the first event has been delivered to the
caller. After that a failure ends the stream with an error.

### Context fitting

`fit_request` ([src/context.rs](../../crates/aai-router/src/context.rs)) keeps
the system prompt and the first user message, drops the oldest messages from
the middle, never separates a tool call from its result, keeps the most recent
messages (`FitOptions::keep_recent_messages`, default 2) and inserts a marker
saying that messages were omitted. Token counts are estimates, not a
tokenizer.

## Policies

`RoutingPolicy` presets: `balanced`, `local_only`, `cheapest_capable`,
`best_available`, `fastest`
([src/policy.rs](../../crates/aai-router/src/policy.rs)). Custom policies are
stored as JSON under the settings key `router.policies`.
`Router::apply_policy` merges a policy into a request.

## Public API

`Router::new(db, gateway, bus)`, `with_config`, `with_clock`, `with_sleeper`,
`gateway()`, `policies()`, `apply_policy`, `snapshot`, `explain`,
`explain_stream`, `chat`, `chat_stream`, `record_task_outcome`, `model_stats`.

## Invariants and the tests that cover them

| Invariant | Test file |
|-----------|-----------|
| A model lacking a required capability or context is never selected | `tests/routing.rs`, `src/selection/tests.rs` |
| Cooling-down and disabled accounts are excluded with a stated reason | `tests/routing.rs` |
| Transient failures retry, account failures fall back, fatal failures stop | `tests/fallback.rs` |
| The attempt cap and the deadline bound every request | `tests/fallback.rs` |
| A stream never falls back after output has started | `tests/streaming.rs` |

All router tests use the in-process mock provider with an injected clock and
sleeper. None calls a real provider.

## Known gaps

- Not used by the desktop. Account `priority`, `default_model` and
  `monthly_limit_usd` can be edited there but influence nothing until the
  router is wired in.
- The monthly limit is enforced at selection time only: an account whose
  recorded spend for the month has reached `monthly_limit_usd` is excluded
  (`MonthlyLimitReached`). Spend is known only for requests with known
  pricing, so an account using models of unknown cost never reaches its limit.
- `Router::record_task_outcome` has no caller outside this crate's tests, so
  task-level quality never feeds back into stats.
- During agent runs stats are recorded by `RoutedModels` under the call
  purpose (`"agent_run"`) rather than the task kind used for selection, so
  per-task-kind statistics do not accumulate from agent work.
- Token estimates are heuristic.
