# Fallback chain JSON format (version 1)

The per-employee fallback chain the block editor edits
(`apps/desktop/src/features/fallback-blocks/`). Serde types:
`aai_staffing::{Chain, ChainStep, TryStep, WaitStep, TryTarget, FailureCondition}`.
JSON is snake_case and every id is a string. Validation:
`aai_staffing::validate_chain`; storage: `StaffingService::save_chain`.

## Shape

```jsonc
{
  "version": 1,                        // format version; only 1 exists
  "employee_id": "0193...",            // UUID string
  "steps": [ /* blocks, in order */ ]
}
```

A chain is a straight list of blocks. The router runs them top to bottom:

| `type`      | Fields                                              | Meaning |
|-------------|-----------------------------------------------------|---------|
| `try`       | `id`, `target`, `max_attempts`, `on_failure[]`      | Run the model. After `max_attempts` failed tries with a condition listed in `on_failure`, go to the next block. Any other problem goes straight to the end block. |
| `wait`      | `id`, `seconds`                                     | Pause before the next block. |
| `ask_owner` | `id`                                                | End: pause the work and ask the owner. |
| `stop`      | `id`                                                | End: give up and mark the work failed. |

`target` (on `try`), tagged by `kind`:

| `kind`     | Fields                    | Meaning |
|------------|---------------------------|---------|
| `provider` | `provider`, `model_id`    | Any enabled, non-local account of this provider (snake_case provider kind, e.g. `"open_ai"`) that offers the model. The router picks and rotates between them. |
| `account`  | `account_id`, `model_id`  | Exactly this account. |
| `local`    | `account_id`, `model_id`  | A model on this computer through its local account (Ollama, LM Studio, ...). |

The backend resolves an `account`/`local` target's provider from the
connected accounts, so the JSON does not carry it.

`on_failure` conditions:

| Condition           | Failure kinds (gateway `ProviderError::kind()` / router `FailureKind`) |
|---------------------|----------------------------------------------------------|
| `rate_limited`      | `rate_limited` |
| `out_of_credits`    | `quota_exhausted`; also the router's `usage_limit` |
| `usage_limit`       | the router's `usage_limit` (it does not separate spent credits from a used-up plan, so that kind counts as both) |
| `sign_in`           | `auth`, `missing_credential`, `credential_store` |
| `provider_down`     | `provider_down`: the router's provider-wide breaker is open |
| `model_unavailable` | `model_not_found`, `unsupported`, router `model_unavailable`, `context_too_long` (another model may fit) |
| `network`           | `network`, `timeout` |
| `server_error`      | gateway `server`, router `outage` (5xx) |
| `any`               | every condition above |

`invalid_request`, `decode` and unknown kinds match no condition, not even
`any`: another model would not fix a bad request, so they go to the end block.
`FailureCondition::for_failure_kind` and `TryStep::moves_on_kind` implement
this table.

## Rules (`validate_chain`)

A save is rejected, with one `ChainProblem { step, step_id, message }` per
problem, when:

- `version` is not 1, or `employee_id` is not the employee being saved;
- there is no `try` block, or more than 20 blocks (`MAX_STEPS`);
- there is no end block (`ask_owner` / `stop`), or an end block is not last;
- a block id is empty, longer than 64 characters, contains whitespace, or is
  used twice;
- a `wait` is the first block, or `seconds` is not 1 to 3600;
- `max_attempts` is not 1 to 5; `on_failure` is empty or lists a condition twice
  (`any` together with others is accepted and means `any`);
- an `account`/`local` target names an account that is not connected, or a
  `local` target names a non-local account;
- **duplicate**: a `try` block repeats the same model on the same target as an
  earlier one (anywhere in the chain, not only directly above);
- **loop**: a `try` block names a model on one account after an earlier
  `provider` block already covers that model on any account of that provider
  (the reverse order, one account first then any account, is rotation and fine);
- **eligibility**: the employee may not use the model (tier below the position's
  minimum, unrated model in a boss position without an override, missing tool /
  structured-output / vision support, context window too small). The message
  is plain language, e.g. `a-1 is Light; a director needs Strong or better`.

There is never an implicit "any model" at the end: when every block fails the
end block decides, and staffing proposals always end with `ask_owner`.

## Versions and undo

Every save stores a new version (`StoredChain { chain, version, saved_by,
session_id, note, reverted_from, saved_at }`). Saves pass the version the
editor loaded (`expected_version`, `null` for a first chain); if someone saved
in between, the save fails with a conflict and nothing is written. Undo
(`revert_chain`) saves an earlier version again as a new version, after
checking it again against today's tiers and accounts.

## Examples

A director: a named account first, rotation to the provider's other accounts,
a different provider, then ask the owner.

```json
{
  "version": 1,
  "employee_id": "01934f5e-7a10-7c3e-9a51-3b1d2f6e8c01",
  "steps": [
    { "type": "try", "id": "b-1",
      "target": { "kind": "account", "account_id": "01934f5e-0000-7000-8000-00000000000a", "model_id": "model-x" },
      "max_attempts": 2,
      "on_failure": ["rate_limited", "out_of_credits", "usage_limit", "server_error"] },
    { "type": "try", "id": "b-2",
      "target": { "kind": "provider", "provider": "anthropic", "model_id": "model-x" },
      "max_attempts": 2, "on_failure": ["any"] },
    { "type": "wait", "id": "b-3", "seconds": 30 },
    { "type": "try", "id": "b-4",
      "target": { "kind": "provider", "provider": "open_ai", "model_id": "model-y" },
      "max_attempts": 3, "on_failure": ["any"] },
    { "type": "ask_owner", "id": "b-5" }
  ]
}
```

A specialist on a budget: local first, then a cloud model, then stop.

```json
{
  "version": 1,
  "employee_id": "01934f5e-7a10-7c3e-9a51-3b1d2f6e8c02",
  "steps": [
    { "type": "try", "id": "b-1",
      "target": { "kind": "local", "account_id": "01934f5e-0000-7000-8000-00000000000b", "model_id": "local-model" },
      "max_attempts": 1, "on_failure": ["model_unavailable", "network", "server_error"] },
    { "type": "try", "id": "b-2",
      "target": { "kind": "provider", "provider": "gemini", "model_id": "model-z" },
      "max_attempts": 2, "on_failure": ["any"] },
    { "type": "stop", "id": "b-3" }
  ]
}
```

Model ids above are placeholders; real ones come from the connected accounts.

## Companion JSON for the editor

**Proposal** (`propose_chain`, `ChainProposal`): the editor's fields plus extras.

```json
{
  "steps": [ { "type": "try", "id": "step-1", "...": "..." }, { "type": "ask_owner", "id": "end" } ],
  "reasons": { "step-1": "Strong tier; any of 2 anthropic accounts; $3.00 in / $15.00 out per million tokens",
               "end": "if every block above fails, Ada waits and asks you; never a weaker model" },
  "summary": "3 models across 3 providers, best quality first; ends by asking you.",
  "employee_id": "...", "employee_name": "Ada", "position": "director",
  "preference": "quality_first",
  "tiers": { "step-1": "strong" },
  "excluded": [ { "model": { "provider": "groq", "model_id": "m" }, "reasons": ["groq/m is Light; a director needs Strong or better"] } ],
  "providers": 3
}
```

When nothing is eligible, `steps` is empty and `summary` says the employee
will wait and ask the owner.

**Eligibility report** (`eligibility_report`, `EligibilityReport`):

```json
{ "minimum_tier": "strong",
  "steps": { "b-1": { "eligible": true, "reason": null },
             "b-4": { "eligible": false, "reason": "open_ai/model-y is Light; a director needs Strong or better" } } }
```

`minimum_tier` is `null` for a position that accepts any model. Only `try`
blocks are listed.

**Save result** (`save_chain_for_many`, `SaveResult`):

```json
{ "saved": 4, "skipped": [ { "employee_name": "Grace", "reason": "the chain was rejected: step 1: ..." } ] }
```

**Model option** (`model_options`, `ModelOption`): `provider`, `provider_name`,
`account_id`, `account_name`, `model_id`, `display_name`, `tier`, `local`,
`available`.

## Differences from the UI types

Compared with `apps/desktop/src/features/fallback-blocks/types.ts` and
`logic.ts`. The backend follows the UI wherever it can; these remain:

1. **Duplicates are errors, not warnings.** The editor warns only when a `try`
   block repeats the block *directly above*. The backend rejects the same
   model on the same target anywhere in the chain (even after a `wait`), and
   rejects an account block already covered by an earlier `provider` block of
   the same model ("loops back"). Suggested UI change: show both as errors.
2. **Tier source.** `README.md` suggests `tierFromRating(entry.overrides.tier)`
   from the model registry's 1-5 rating. Eligibility uses the owner's staffing
   tier (`list_tiers` / `model_options`), so the palette should take `tier`
   from `model_options`, or the two will disagree.
3. **`no_route` is not `usage_limit`.** `conditionForFailureKind` maps
   `no_route` to `usage_limit`; the backend maps no failure kind `no_route`
   (it means no candidate was left, which is the end block's job). The
   backend accepts the router's `usage_limit` kind for that condition.
4. **ChainProposal has extra fields** (`employee_id`, `employee_name`,
   `position`, `preference`, `tiers`, `excluded`, `providers`). The UI can
   ignore them; `steps`, `reasons` and `summary` match.
5. **Wait warnings are not errors.** Two waits in a row, or a wait right
   before the end block, are accepted as in the editor (warnings there). A
   wait as the very first block is an error in both.
6. **`provider` targets never use local accounts**, as in `findOption`; a local
   model must be a `local` (or `account`) block. A `local` block on a
   non-local account is rejected (the editor does not check this).

## Boss set-up: proposals from a boss

Everything the owner connects is one **Agents pool** (`ConnectedPool`): API-key
accounts, subscription sign-ins through a vendor CLI, and local models. Each
`PoolEntry` has `connection_id`, `kind` (`api_key` | `subscription` |
`local`), `connection_name`, `provider_name`, `facts` (provider, model,
capabilities, context, price; a subscription's price is
`{"kind": "subscription"}`), `status` (`ready` | `needs_sign_in` |
`limit_reached` | `unavailable` | `disabled`) and a display `tier`. Only
`ready` entries can appear in a chain; `connection_id` is what `account` and
`local` targets name.

Flow:

1. Creating a company, the **owner** picks the CEO's model and chain from the
   pool (`save_chain` with a human actor). Only the owner ever sets a CEO's
   chain, and no boss sets its own.
2. The boss (an AI employee) hires and, for each hire, submits a
   `BossAssignment`:

   ```json
   { "hire_id": "0193...", "reason": "needs tools and a long context; two providers for outages",
     "chain": { "version": 1, "employee_id": "0193...", "steps": [ "... same format as above ..." ] } }
   ```

3. Code checks it: the boss outranks the hire, same company, the hire is not
   the CEO or the boss itself, then the full chain validation above against
   the pool (every block must be in the pool, eligible for the hire's
   position, no duplicates or loops, an end block). The boss can never go
   beyond the pool or below the position's minimum tier.
4. The company setting `BossSetupMode` ("Boss sets up models and fallbacks")
   decides what a valid proposal does:

   | Mode                 | JSON                  | Effect |
   |----------------------|-----------------------|--------|
   | Ask me (default)     | `"ask_me"`            | Stored as `pending`; the owner approves (checked again, then saved) or declines. A newer proposal for the same hire supersedes a pending one. |
   | Auto within rules    | `"auto_within_rules"` | Saved at once as the hire's next chain version, `saved_by` = `employee:<boss id>`, recorded as `applied`. The owner can change the chain any time. |
   | Off                  | `"off"`               | Not accepted; the owner sets up models. |

The boss gets a `BossOutcome` (tagged by `outcome`):

```json
{ "outcome": "applied", "proposal_id": "...", "version": 3 }
{ "outcome": "pending", "proposal_id": "..." }
{ "outcome": "rejected", "proposal_id": "...", "retries_left": 2,
  "problems": ["step 1: open_ai/key-model is Light; a manager needs Standard or better"] }
{ "outcome": "retry_limit_reached", "message": "3 proposals for Grace were rejected; stop proposing and ask the owner to set up this hire" }
{ "outcome": "off", "message": "In this company the owner sets up models and fallbacks; do not propose any." }
```

`problems` are the same plain-language lines as `ChainProblem`, so a boss
can fix and resubmit. After `MAX_BOSS_RETRIES` (3) rejected proposals for one
hire, further proposals get `retry_limit_reached` until a proposal for that
hire is applied or approved, or the owner resets the count.

Recorded proposals (`BossProposal`): `id`, `company_id`, `boss_id`,
`hire_id`, `chain`, `reason`, `status` (`pending` | `applied` | `approved` |
`declined` | `rejected` | `superseded`), `problems`, `chain_version`,
`created_at`, `decided_by` (owner user id, or `employee:<boss id>`),
`decided_at`, `decision_note`.

Trust: the boss and the hire are loaded from the organisation's records by
id (company, position, tool needs); nothing the caller says about them is
used. Approving a pending proposal re-checks the chain, then re-checks that
the proposal is still pending, saves the chain and records the decision in a
single `BEGIN IMMEDIATE` transaction: a proposal superseded or declined in the
meantime is never applied. Auto-applied proposals write the chain and their
record in one transaction as well.
