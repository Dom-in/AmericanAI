# Workforce

`aai-workforce` is the composition layer: the only crate that depends on the
router, the runtime, the task engine, the organisation and the tool system at
once. It provides the runtime's model client and the
dispatcher that turns "this task is assigned to this employee" into an agent
run and back into a task outcome.

**Status: Built and tested; not wired into the application.** Tests:
[crates/aai-workforce/tests/failover.rs](../../crates/aai-workforce/tests/failover.rs)
(9), [dispatch.rs](../../crates/aai-workforce/tests/dispatch.rs) (5),
[company.rs](../../crates/aai-workforce/tests/company.rs) (1),
[tools.rs](../../crates/aai-workforce/tests/tools.rs) (4). No code outside
this crate's tests constructs a `Dispatcher`.

## Parts

### `RoutedModels` - the runtime's `ModelClient`

[src/models.rs](../../crates/aai-workforce/src/models.rs).
`RoutedModels::new(db, router)`, optionally `with_retry(RetryConfig)`.

- `select(needs, estimated_tokens, exclude)` builds a `RoutingRequest` from
  the employee's `AgentModelPolicy`, calls `Router::explain`, removes the
  models in `exclude` (those that already failed in this activation), applies
  `only_listed`, and stable-sorts by position in the owner's
  `fallback_order`. The owner's order outranks the router's score. The
  `estimated_tokens` argument is currently ignored.
- `call(model, request, ctx)` sends the request with `Gateway::chat` to
  exactly that account and model. It retries transient failures on the same
  model (`RetryConfig` defaults: 2 retries, base delay 750 ms, max delay 8 s)
  and gives up immediately when the provider asks for a wait longer than
  `max_retry_after` (15 s), so the engine can switch instead of sleeping.

It does **not** call `Router::chat`. Fallback between models is the runtime
engine's job during agent runs, because the engine must write a handover
report between the failure and the next model's first request.

### `AgentModelPolicy`

```rust
pub struct AgentModelPolicy {
    pub policy_id: Option<String>, pub objective: ..., pub complexity: ...,
    pub preferences: ModelPreferences,
    pub fallback_order: Vec<FallbackEntry>,   // { account_id, model_id: Option<_> }
    pub only_listed: bool,
}
```

Carried as JSON in `ModelNeeds::policy`. See
[../agents/MODEL_POLICY.md](../agents/MODEL_POLICY.md).

### `Dispatcher`

[src/dispatch.rs](../../crates/aai-workforce/src/dispatch.rs).
`Dispatcher::new(tasks, engine, directory)`, optionally
`with_preparer(Arc<dyn RunPreparer>)`. A preparer's `prepare(run)` is called
before each activation and `finished(run)` after it.

| Method | Behaviour |
|--------|-----------|
| `open_run(task)` | Finds an unfinished run for the task, if any |
| `work_on(task_id)` | Refuses finished or unassigned tasks; resumes the open run or starts one; moves the task to `InProgress`; runs the engine; settles the task; returns `WorkOutcome { task, run, model_switches, resumed }` |

Settlement is tabulated in [OVERVIEW.md](OVERVIEW.md). The important rule: a
finished run does not complete a task that has acceptance criteria. The
agent's output is recorded as the task result and the task moves to
`Reviewing`.

`EmployeeDirectory::profile(employee_id) -> WorkerProfile` is how the
dispatcher learns the employee's name, role, model policy and whether it uses
tools.

### `OrgStaff`

Implements `EmployeeDirectory` and `aai_tasks::WorkforceView` over
`OrgService`, so the scheduler and dispatcher can work from real employee
records. `tests/company.rs` has one test:
`scheduler_picks_a_skilled_employee_who_then_does_the_task`.

### `RegistryTools`

[src/tools.rs](../../crates/aai-workforce/src/tools.rs). Implements the
runtime's `ToolExecutor` over `aai_tools::ToolRegistry` and the `RunPreparer`
that builds each run's tool grant from the employee's stored permissions.
Described in [../agents/TOOLS.md](../agents/TOOLS.md).

## Invariants and tests

| Invariant | Test |
|-----------|------|
| A short rate limit is retried on the same model, without a switch | `failover.rs`: `a_brief_rate_limit_is_retried_on_the_same_model_without_switching` |
| A persistent rate limit moves to a second account of the same provider | `failover.rs`: `persistent_rate_limit_switches_to_a_second_account_of_the_same_provider` |
| A usage limit moves work across providers and the limited account is not called again | `failover.rs`: `usage_limit_moves_work_across_providers_and_the_limited_account_is_left_alone` |
| The owner's fallback order beats account priority | `failover.rs`: `the_owners_fallback_order_is_honoured_over_account_priority` |
| `only_listed` confines an agent to its permitted models | `failover.rs`: `only_listed_restricts_an_agent_to_its_permitted_models` |
| A replacement that cannot call tools is skipped | `failover.rs`: `a_replacement_that_cannot_call_tools_is_skipped` |
| Work waits when every account is limited and resumes on recovery | `failover.rs`: `work_waits_when_every_account_is_limited_and_resumes_when_one_recovers` |
| Many agents can fail over at once | `failover.rs`: `many_agents_fail_over_at_once` |
| A task with criteria lands in review, not complete, after surviving a limit | `dispatch.rs`: `a_task_survives_a_provider_limit_and_lands_in_review_not_complete` |
| A waiting task resumes the same run | `dispatch.rs`: `task_waits_while_no_model_is_available_and_the_same_run_resumes` |
| Unassigned and finished tasks are refused | `dispatch.rs`: `unassigned_and_finished_tasks_are_refused` |
| A tool the employee lacks is refused even if the model asks | `tools.rs`: `a_tool_the_employee_lacks_is_refused_even_if_the_model_asks_for_it` |
| A high-risk action is held and does not run | `tools.rs`: `a_high_risk_action_is_held_for_approval_and_does_not_run` |
| Role grants never yield elevated permissions | `tools.rs`: `role_grants_never_yield_elevated_permissions` |

All of these use scripted models (`MockProvider` installed with
`Gateway::install_provider`) and an in-memory database. The tool tests write
real files in a temporary directory.

## Known gaps

- No caller. Nothing schedules `work_on`, re-invokes it for waiting tasks when
  an account recovers, or bounds how many run concurrently.
- `ModelNeeds::vision` is hard-coded `false` in the dispatcher.
- `OrgStaff` translates only two fields of the employee's model policy; see
  [../agents/MODEL_POLICY.md](../agents/MODEL_POLICY.md).
- `TaskSpec::model_policy`, `required_tools`, `required_capabilities` and
  `budget_usd` are not read by the dispatcher.
- Router statistics are recorded under the call purpose `"agent_run"`, not the
  task kind used for selection.
- `model_fallback` is not published during agent runs; consumers must use
  `agent_model_switched`.
- Tools: held calls cannot be approved and resumed through this crate; see
  [../agents/TOOLS.md](../agents/TOOLS.md).
- Employee status in `aai-org` is not updated when a run starts or ends.
