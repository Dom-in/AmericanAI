# Model policy

Which model an AI employee uses is decided by three things: the owner's
settings on each provider account, the employee's own policy, and the router's
scoring. This document describes each and, importantly, how much of the
employee-level policy is actually honoured.

**Status: Built and tested at the routing level
([crates/aai-workforce/tests/failover.rs](../../crates/aai-workforce/tests/failover.rs));
the bridge from employee records (`OrgStaff`) is incomplete; nothing is
reachable from the desktop except the per-account settings, which have no
effect there yet.**

## Per account: default model or Auto

Each `ProviderAccount` has
([crates/aai-gateway/src/accounts.rs](../../crates/aai-gateway/src/accounts.rs)):

| Field | Meaning |
|-------|---------|
| `default_model` | The owner's preferred model on this account. `None` means automatic |
| `priority` | Lower is preferred. Default 100 |
| `account_group` | A label policies can filter on |
| `monthly_limit_usd` | The account is excluded from routing once recorded spend reaches it |
| `enabled` | Disabled accounts are never used |

Rules, with tests:

- `default_model` must name a model the registry knows for that account, and
  can be set back to automatic:
  `account_default_model_must_be_a_known_model_and_can_return_to_auto` in
  [crates/aai-gateway/tests/contract.rs](../../crates/aai-gateway/tests/contract.rs).
- In the router the default model is a **scoring bonus**
  (`ACCOUNT_DEFAULT_SCORE`), not a pin. Another model of the account can still
  be selected if it scores higher, for example when the default lacks a
  required capability.

In the desktop, the Accounts screen edits these fields. The chat does not use
the router, so today they change nothing about which model answers: the user
picks the model for each message.

## Per employee, as the router understands it: `AgentModelPolicy`

[crates/aai-workforce/src/models.rs](../../crates/aai-workforce/src/models.rs).

| Field | Effect |
|-------|--------|
| `policy_id` | A named `RoutingPolicy` (`balanced`, `local_only`, `cheapest_capable`, `best_available`, `fastest`, or a custom one) applied first |
| `objective`, `complexity` | Override the routing objective and required tier |
| `preferences` | `ModelPreferences`: pins, exclusions, `local_only`, cost cap, `require_known_pricing`, `max_tier` |
| `fallback_order` | The owner's explicit order of accounts (optionally a specific model on each). Outranks router score |
| `only_listed` | When true, nothing outside `fallback_order` may be used |

The type deserialises with defaults for missing fields and ignores unknown
fields, so a misspelled key is silently dropped.

Tests: `the_owners_fallback_order_is_honoured_over_account_priority`,
`only_listed_restricts_an_agent_to_its_permitted_models`.

## Per employee, as stored: `aai_org::ModelPolicy`

[crates/aai-org/src/](../../crates/aai-org/src/), in `EmployeeProfile`.

| Field | Default | Reaches routing? |
|-------|---------|------------------|
| `allow_local_only` | false | Yes: becomes `policy_id: "local_only"` |
| `requires_tools` | true | Yes: combined with "has any tool permission" to require a tool-capable model |
| `preferred_tier` | 3 | **No** |
| `requires_vision` | false | **No** for routing (`ModelNeeds::vision` is hard-coded false); used only as a scheduler capability |
| `requires_long_context` | false | **No** |
| `preferred_models` | empty | **No** |
| `max_cost_per_task_usd` | none | **No** |

The translation is in
[crates/aai-workforce/src/org.rs](../../crates/aai-workforce/src/org.rs).

**These are two unrelated types.** `aai_org::ModelPolicy` describes needs;
`AgentModelPolicy` describes routing instructions. The employee record has no
field in which an owner could store a `fallback_order` or `only_listed`, so
the feature tested in `failover.rs` cannot currently be configured for a real
employee. The tests supply `AgentModelPolicy` through a test directory.

## Per task

`TaskSpec::model_policy` exists and is stored. The dispatcher does not read
it.

## Order of precedence during an agent run

1. Capability and health filters in the router (hard).
2. `only_listed` (hard).
3. Models that already failed in this activation are excluded (hard).
4. `fallback_order` position.
5. Router score, which includes account priority and the account's default
   model bonus.

## Known gaps

- No UI for employee policy.
- Five of seven stored policy fields are ignored at run time.
- No storage for `fallback_order` on an employee.
- A cost cap exists per request in `ModelPreferences`
  (`max_cost_per_request_usd`); nothing enforces a per-task or per-employee
  budget across requests.
- Models with unknown pricing are allowed unless `require_known_pricing` is
  set; their spend does not count toward `monthly_limit_usd`.
