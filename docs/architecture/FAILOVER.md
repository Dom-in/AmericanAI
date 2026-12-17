# Failover: what happens when a provider says no

This document follows one failure, "the account has hit its usage limit", from
the HTTP response to the point where a different model continues the same
work. It spans four crates.

**Status: Built and tested with scripted providers; not wired into the
application.** Every step below has a test, named in the last section. None of
those tests contacts a real provider, and the desktop chat does not use any of
this: in the app a failed message is shown with its classified error and the
user chooses another model.

## The chain

```mermaid
sequenceDiagram
  participant P as Provider
  participant G as Gateway
  participant M as RoutedModels
  participant E as Engine
  participant S as RunStore (SQLite)
  P-->>G: HTTP 429 / 402 / 401 / 5xx
  G->>G: classify (ProviderError -> FailureClass)
  G->>G: update account health, set cooldown, record usage row
  G-->>M: Err(ProviderError)
  M->>M: Transient and short wait? retry same model
  M-->>E: ModelFailure { kind, code, message, retry_after }
  E->>S: persist HandoverReport (before choosing a replacement)
  E->>M: select(needs, estimate, exclude = failed models)
  M-->>E: next ModelRef, or no route
  E->>S: record switch, inject handover into context
  E->>M: call(replacement, rebuilt request)
```

### 1. Classification (gateway)

`ProviderError::from_http` in
[crates/aai-gateway/src/error.rs](../../crates/aai-gateway/src/error.rs) maps
a response to an error, and `ProviderError::class()` groups errors:

| Response | Error | Class |
|----------|-------|-------|
| 401, 403 | `Auth` | AccountUnavailable |
| 402; 429 whose body mentions quota, credit or billing; 400/422 mentioning a credit balance or `insufficient_quota` | `QuotaExhausted` | AccountUnavailable |
| other 429; 529 | `RateLimited` (with `retry_after` when the header is present) | Transient |
| 408 | `Timeout` | Transient |
| other 5xx; connection failures | `Server`, `Network` | Transient |
| 404 | `ModelNotFound` | ModelIncompatible |
| 413; 400/422 with a context-length phrase | `ContextTooLong` | ModelIncompatible |
| other 4xx | `InvalidRequest` | Fatal |

Classification depends on status codes and on phrases in error bodies. A
provider that words a quota error differently is classified as a plain rate
limit (Transient) or an invalid request (Fatal).

### 2. Account health and cooldown (gateway)

After each request the gateway updates `AccountHealth`
([gateway.rs](../../crates/aai-gateway/src/gateway.rs)):

| Failure | Account becomes | Not usable until |
|---------|-----------------|------------------|
| Quota exhausted | `Unavailable` | 1 hour later |
| Bad or missing credential | `Unavailable` | 6 hours later, or until a new key is saved |
| Rate limited | `Degraded` | `retry_after` (clamped to 1 s..1 h), or a backoff when absent |
| Other transient, fewer than 3 in a row | `Degraded` | no cooldown |
| Other transient, 3 or more in a row | `Unavailable` | backoff: 15 s doubling per failure, capped at 15 min |
| Fatal, ModelIncompatible | unchanged | n/a |

A success resets the account to `Healthy`. `account_health_changed` is
published. The quota cooldown is a fixed hour because providers do not report
when a quota resets in a form the gateway reads; the account is simply tried
again after it.

### 3. Retry or give up (workforce)

`RoutedModels::call`
([crates/aai-workforce/src/models.rs](../../crates/aai-workforce/src/models.rs))
retries a Transient failure on the same model up to 2 times. It returns the
failure without sleeping when the provider's `retry_after` exceeds 15 s, or
when the class is anything else. The gateway error is converted to the
runtime's `ModelFailure` with a `FailureKind`.

### 4. Handover (runtime)

In `Engine::run` ([crates/aai-runtime/src/engine.rs](../../crates/aai-runtime/src/engine.rs)):

| `FailureKind` | Engine action | `HandoverReason` |
|---------------|---------------|------------------|
| `Fatal` | Fail the run. No switch | n/a |
| `AccountUnavailable` | Hand over | `UsageLimit` |
| `ModelIncompatible` | Hand over | `ModelIncompatible` |
| `Transient`, `NoRoute` | Hand over | `ProviderUnavailable` |

Note that `AccountUnavailable` always maps to `UsageLimit`, so a revoked key
is recorded with the reason "usage limit" as well.

The engine builds a `HandoverReport` from persisted state (objective,
progress notes, last completed action, files modified, pending and uncertain
operations, next recommended action) and **writes it to `handovers` before it
asks for a replacement**. The report format is described in
[../agents/HANDOVER.md](../agents/HANDOVER.md). `agent_handover` is published.

### 5. Replacement selection

The failed model is added to an exclusion list that lives for this activation
of the run. `RoutedModels::select` asks the router for candidates
(`Router::explain`), which already excludes accounts in cooldown and models
without required capabilities (for example tools), drops the excluded ones,
and orders by the owner's `fallback_order`.

- A candidate exists: the engine records the switch, publishes
  `agent_model_switched`, and continues. At most
  `EngineConfig::max_switches_per_activation` (8) switches happen in one
  activation.
- No candidate: the run moves to `WaitingForResources` and `run` returns. The
  dispatcher sets the task to `Waiting`.

### 6. Resume

The next request is rebuilt from the database, not from the previous model's
conversation state: system prompt, the handover report rendered by
`HandoverReport::to_prompt`, and the persisted messages, fitted to the
replacement's context window when it is smaller. Tool calls already recorded
as succeeded are not executed again; calls whose outcome is unknown are
listed as uncertain so the new model verifies before repeating them.

A run in `WaitingForResources` continues when `Engine::run` (or
`Dispatcher::work_on`) is called again and a model is available.
**Nothing calls it automatically.** There is no scheduler or timer that
notices an account's cooldown ending.

## What is covered by tests

| Step | Test |
|------|------|
| Rate limit sets `Degraded` and a cooldown from `Retry-After` | [gateway contract.rs](../../crates/aai-gateway/tests/contract.rs): `rate_limit_degrades_account_and_sets_cooldown_from_retry_after` |
| Quota exhaustion marks the account unavailable | same file: `quota_exhaustion_marks_account_unavailable` |
| A bad request does not penalise the account | same file: `bad_request_does_not_penalise_account_health` |
| A wrong key makes the account unavailable; a new key recovers it | same file: `wrong_key_makes_account_unavailable_and_new_key_recovers` |
| Repeated network failures open the circuit | same file: `unreachable_endpoint_is_a_network_error_and_opens_circuit_after_repeats` |
| Usage limit moves work to another provider with state intact | [runtime switching.rs](../../crates/aai-runtime/tests/switching.rs): `usage_limit_moves_work_to_another_provider_with_state_intact` |
| A bad request fails the run without switching | same file: `bad_request_fails_the_run_without_switching` |
| A replacement without tool support is never chosen | same file: `replacement_without_tool_support_is_never_chosen` |
| The run waits when nothing is compatible and resumes later | same file: `waits_when_no_compatible_model_exists_then_resumes_when_one_returns` |
| A smaller replacement gets a fitted context | same file: `replacement_with_a_smaller_context_window_gets_a_fitted_context` |
| A write is not repeated after a restart | same file: `restart_recovers_an_interrupted_agent_without_repeating_a_write`, `a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered` |
| Concurrent runs do not mix state | same file: `many_agents_switch_at_the_same_time_without_mixing_state` |
| The whole chain through the real gateway and router with mock providers | [workforce failover.rs](../../crates/aai-workforce/tests/failover.rs) (9 tests, listed in [WORKFORCE.md](WORKFORCE.md)) |
| The task outcome after a limit | [workforce dispatch.rs](../../crates/aai-workforce/tests/dispatch.rs): `a_task_survives_a_provider_limit_and_lands_in_review_not_complete` |

The gateway tests run against loopback HTTP servers, so status-code mapping
and header parsing are exercised over real HTTP. The runtime tests use a
scripted `ModelClient`. The workforce tests use the real gateway, router and
engine with `MockProvider`.

## What is not covered

- **No test against a live provider.** Whether Anthropic, OpenAI or any other
  vendor's actual limit responses are classified correctly has not been
  observed. The mappings come from documentation and from the loopback
  fixtures.
- **Subscription-style limits** (rolling five-hour or weekly windows on
  consumer plans) do not apply: AmericanAI connects with API keys only. See
  [../integrations/PROVIDERS.md](../integrations/PROVIDERS.md).
- **Mid-stream failure.** Agent runs use non-streaming `Gateway::chat`. The
  desktop chat streams, and a stream that fails after output has started is
  reported as an error, not continued elsewhere.
- **Automatic resumption** after a cooldown (see step 6).
- **Recovery of a run left in `Recovering`.** `Engine::recover_interrupted`
  selects runs by a list of active statuses that does not include
  `Recovering`, so a second crash between recovery and the next step leaves a
  run that only an explicit `run(run_id)` continues. Found by reading
  [engine.rs](../../crates/aai-runtime/src/engine.rs); no test covers it.
- **Quality of the continuation.** The tests prove the replacement receives
  the handover and that recorded writes are not repeated. They cannot prove
  that a real model reads the report and continues sensibly.
- **Real tools under failure.** Idempotency across a switch or a crash is
  tested with test tool executors. The tests that use the real tool registry
  ([workforce tools.rs](../../crates/aai-workforce/tests/tools.rs)) do not
  include a provider failure.
- **Cost.** A switch to a more expensive model is allowed unless the
  employee's policy sets a cost cap; nothing warns the owner.
