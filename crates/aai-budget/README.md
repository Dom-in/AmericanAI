# aai-budget

Budgets that stop spending. Caps per company and per employee, monthly and
optionally daily, in money and/or tokens, checked before every model call.

**Status: checked before every model call of an agent run** (v0.1.1,
`aai-workforce` `BudgetedModels`, tests in `crates/aai-workforce/tests/budget_gate.rs`).
Not yet done: run reservations (section 3), the budget screen, and migrating
`companies.monthly_budget_usd` (section 5). This file says where each call
site goes and what it must do.

## What it does

| Piece | Where |
|---|---|
| Caps: company or employee, `daily` / `monthly`, money (integer minor units + ISO currency) or tokens | `src/store.rs`, table `budget_caps` |
| `BudgetGate::check` before a model call: `Allow`, `Warn { pct }` at 80%, `Block { reason, resumes_at }` at 100% or when the call's estimate would pass the cap | `src/gate.rs`, `src/evaluate.rs` |
| `Origin::Owner` (owner's own chat) is only ever warned; `Origin::Unattended` is blocked | `src/evaluate.rs` |
| Unpriced usage (no known price) blocks unattended work under a money cap unless the company allows it | `set_allow_unpriced`, table `budget_settings` |
| `reserve` / `check_within` / `settle` for runs in progress | `src/gate.rs`, table `budget_reservations` |
| Incidents, once per cap, kind, period and cap amount; choices Raise-and-resume / Keep-paused / Dismiss, needing a verified human `aai_security::Actor` and returning `AuditData` | `src/admin.rs`, `src/incidents.rs`, table `budget_incidents` |
| Spend check-in: a task stops and asks once when its own recorded spend reaches an amount the owner set for the company (off by default). `check_task` blocks it with `BlockReason::SpendCheckIn` until `answer_check_in` says keep going; the owner's own calls are never held | `src/check_in.rs`, tables `spend_check_in_settings`, `spend_check_ins` |
| A cap below what is already spent this period is refused (`BudgetError::CapBelowSpend`) | `BudgetGate::set_cap` |

Migrations: `0033_budgets.sql` and `0099_spend_check_ins.sql` in `crates/aai-storage/migrations`.

### Where spend comes from

Spend is read, never stored or estimated here:

- `model_usage` (written by `aai-gateway` in `Gateway::finish` for every
  request it makes). Money is `SUM(cost_usd)`, rounded **up** to the
  millionth of a dollar. Tokens are `input_tokens + output_tokens`.
- A request belongs to a company through `employees.company_id`, or failing
  that `tasks.company_id` (the same rule as `aai-analytics`).
- A successful request with `cost_usd IS NULL` is *unpriced*; one with a
  NULL token count is *untokened*. They are counted, never filled in.
  Failed requests with no cost are not unpriced usage.
- Costs are recorded in US dollars and there are no exchange rates, so money
  caps must be in `USD` (`BudgetError::UnsupportedCurrency` otherwise). The
  currency column is kept so this can change without a migration.

This crate reads `model_usage`, `companies`, `employees` and `tasks`
directly (read-only), as `aai-analytics` does. It writes only its own
`budget_*` tables.

### Decision rules

For each cap that applies (the company's caps plus, when an employee is
given, the employee's):

1. `used = recorded this period + held by open, unexpired reservations`.
2. Money cap and (the estimate has no price, or the period has unpriced
   requests, or an open reservation has no price) and the company has not
   allowed unpriced usage: **unpriced** (blocks; `resumes_at = None`).
3. `used >= cap` or `used + estimate > cap`: **hard stop**
   (`resumes_at` = end of the period).
4. `(used + estimate) * 100 / cap >= 80`: **warning**.

Unattended: any hard stop or unpriced cap blocks; the reason shown is the
one lasting longest. Owner: blocks become `Warn { owner_exempt: true }`, and
no incident is recorded.

A zero cap blocks all unattended work. Days and months start at local
midnight in the `FixedOffset` given to `BudgetGate::new`.

### Incidents

| Kind | Opened when | Valid choices |
|---|---|---|
| `warning` | unattended check at 80% or more | Raise and resume, Dismiss |
| `hard_stop` | unattended work blocked at the cap | Raise and resume, Keep paused |
| `unpriced` | unattended work blocked on unknown cost | Keep paused (to unblock: allow unpriced usage, or set the model's price) |

- One incident per (scope, kind, period, metric, period start, cap amount).
  `IncidentRef::newly_opened` is `true` only for the check that recorded
  it: notify the owner exactly then. Raising the cap changes the amount, so
  reaching the new cap opens a new incident.
- Raise and resume must be **above** what is used now (recorded plus held),
  else `BudgetError::RaiseDoesNotResume`.
- Keep paused changes nothing: the block lasts until `resumes_at`.
- Every resolution and every cap or setting change takes an
  `aai_security::Actor` and returns `AuditData`. This crate does not write
  the audit log.

### Who may change a budget (`src/authority.rs`)

Only `Actor::Human`, which `aai-security` builds solely from a verified
session; employees, the system and devices get `BudgetError::PermissionDenied`.
The person's company scope must include the company.

| Change | Role needed |
|---|---|
| Lets more be spent: raise a cap, remove a cap, Raise-and-resume, allow unpriced usage, raise or turn off the check-in amount, keep going | Owner |
| Restricts or acknowledges: new or lower cap, Keep-paused, Dismiss, block unpriced usage | Manager, Admin or Owner |

So a manager (or an admin) cannot accept a budget raise, whatever proposal
or UI path leads there. `AuditData` carries the user id and session id.

## Wiring it in (later task)

### 1. Construct the gate (`aai-app` composition root / desktop state)

```rust
let gate = aai_budget::BudgetGate::new(db.pool().clone(), owner_utc_offset);
```

Use the owner's current UTC offset (the same one analytics uses for
"this month"). Clone it into whoever makes model calls.

### 2. Before every model call: `aai-workforce` dispatcher / `aai-router`

The natural place is where a `CallContext` (employee, task) is built just
before `Router::complete` / `Router::stream`, in `aai-workforce` (the model
client over the router). The router already has the estimate:
`selection::Candidate::estimated_cost_usd` (`None` = unknown price) and the
request's token requirements.

```rust
let estimate = Estimate::from_usd(chosen.estimated_cost_usd, expected_tokens)?;
match gate.check_within(run_reservation, estimate).await? {      // inside a run
// or gate.check(company, Some(employee), Origin::Unattended, estimate) // one-off call
    Decision::Allow => {}
    Decision::Warn { pct, incidents, .. } => notify_new(&incidents, pct), // then go ahead
    Decision::Block { reason, resumes_at, incidents } => {
        notify_new(&incidents, ..);
        // Do NOT call the model. Put the run in a waiting state with
        // reason.message(); wake it at resumes_at (None: wait for the owner).
    }
}
```

- `Origin::Owner` only for the owner's own chat turn (desktop chat command,
  main assistant replying to the owner). Everything an employee, a
  delegation, an automation or a schedule triggers is `Unattended`, including
  work the owner started earlier but is not watching.
- If the estimate is not known before selection, check with
  `Estimate { cost_micros: None, tokens }` only after a candidate is chosen;
  never pass `Some(0)` for an unknown price.
- A check error (database) must stop the call for unattended work: fail
  closed, and surface the error.

### 3. Runs in progress: `aai-workforce` run start and finish

- At run start: `gate.reserve(ReserveRequest { company, employee, task,
  origin, estimate, ttl })`. If `decision` is `Block`, do not start the run.
  Pass `task` so the hold shrinks as the run's usage is recorded; pick `ttl`
  longer than a normal run (an unsettled hold expires then), at most
  `MAX_RESERVATION_TTL_HOURS` (24); longer is refused. A run that lasts
  longer settles and reserves again.
- For each model call in the run: `check_within(reservation, estimate)`.
- When the run ends (any outcome): `settle(reservation, actual)`. `actual`
  comes from the run's own totals; the spend that counts is still
  `model_usage`.

### 4. Owner actions: Tauri commands in `apps/desktop/src-tauri/src/commands`

`set_cap`, `remove_cap`, `caps`, `status`, `set_allow_unpriced`,
`incidents`, `resolve_incident`. Pass the `Actor` of the caller's verified
session (`Session::actor()`), never anything built from UI input. Write
each returned `AuditData` with `aai_security`'s audit log
(`AuditEntry { action, resource_kind, resource_id, company_id, details, .. }`,
with the same `Actor`) after the call succeeds. Any staff proposal that
raises a budget (`aai-assistant`'s `RaiseBudget`) must be applied by calling
`resolve_incident` / `set_cap` with the accepting person's own `Actor`, so the
owner-only rule here is checked again and cannot be bypassed by the proposal. Map errors with `CoreError::from(BudgetError)`.

### 5. The existing company budget field

`companies.monthly_budget_usd` (`aai-org`) is display-only today and is not
read by this crate. When wiring, either migrate it once into a company
monthly money cap (`set_cap(Scope::company(id), Period::Monthly,
Limit::Money { amount: Money::usd_cents((usd * 100.0).ceil() as i64)? }, &actor)`) and make
the Companies screen edit caps through this crate, or keep both and accept
two sources of truth. The first is recommended.

### 6. Events (optional)

There are no budget event kinds in `aai-core` yet. Adding
`budget_warning` / `budget_blocked` / `budget_incident_resolved` would let
Home and Reviews show a banner; publish only when `newly_opened` is true.

## Known limits

- Enforcement relies on recorded usage: a call already in flight when the
  cap is reached is not interrupted, so a cap can be overshot by up to one
  call per concurrent run (less with reservations).
- Subscription accounts usually have no per-token price: their usage is
  unpriced. Under a money cap they block unless unpriced usage is allowed;
  a token cap measures them instead.
- `FixedOffset` ignores daylight-saving changes inside a period (one hour
  off at most).
- No index on `model_usage(employee_id, at)`; employee-scope sums use the
  `at` index. Add one in `aai-gateway`'s next migration if it shows up in
  query plans.

## Tests

`cargo test -p aai-budget --target-dir target/agent-budget`

- Unit tests in each `src` module (money, periods, decision rules, errors).
- `tests/gate.rs`: thresholds, owner exemption, employee vs company scope,
  task attribution, daily/monthly periods, token caps, overshoot.
- `tests/reservations.rs`: holds, task-linked shrinking, `check_within`,
  expiry, unpriced holds, settling, the 24-hour maximum.
- `tests/admin.rs`: cap rules, currency, audit data, every incident choice,
  re-opening after a raise, cascade on company delete.
- `tests/check_in.rs`: spend check-ins: once per task, answers, withdrawn questions, roles.
- `tests/unpriced.rs`: unpriced usage, scope validation, status.
- `tests/authority.rs`: non-humans refused; managers tighten but cannot
  loosen or accept a raise; admins cannot loosen; company scope enforced.
