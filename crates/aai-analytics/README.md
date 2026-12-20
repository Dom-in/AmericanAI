# aai-analytics

Numbers for the Overview, Reports, Agents, Departments, Projects and AI
Resources screens.

**Rule: every figure is computed from recorded data. Anything that was not
recorded is reported as unknown - never estimated silently, never invented.**

- Every figure is a `Measured<T>`: `value: Option<T>`, `basis`
  (`ProviderReported | Computed { records } | UserEntered | Unknown { reason }`),
  `coverage { known, total, unit, note }` and `lower_bound`.
- A sum over rows where some values are missing is the known subtotal with
  `lower_bound = true` and its coverage ("known for 41 of 57 requests"). When no
  row carries the value the figure is `Unknown`, not zero.
- Projections are a separate type (`Projection`) that always states its method
  and is withheld below a stated minimum of data.
- There is no composite "productivity score". Each figure is a count, a
  duration or a ratio whose formula is in its doc comment.
- Local models are "no API cost", not "free": hardware and electricity are not
  tracked.

Entry point: `AnalyticsService::new(db)` (cloneable). `AnalyticsService::as_of(db, now)`
pins "now" for reproducible output.

## Dependencies

`aai-core` (ids, `CoreError`), `aai-storage` (`Db`, timestamps), `sqlx`,
`serde`/`serde_json`, `chrono`, `thiserror`, `uuid` (ids of saved reports).
No domain crate is a dependency: their tables are read with SQL, and the
contract below is what this crate relies on.

## Schema contract

`tests/it/contract.rs` checks every table and column listed here against the
real migrations, and every query has a test that runs it on seeded rows. If a
migration changes one of these, that is where it shows.

| Table | Columns read | Used for |
|-------|--------------|----------|
| `companies` | `id`, `name`, `monthly_budget_usd` | overview, company budget (user-entered limit) |
| `departments` | `id`, `company_id`, `name` | grouping, labels |
| `employees` | `id`, `company_id`, `department_id`, `name`, `title`, `status` | scope, grouping; company of a usage row |
| `projects` | `id`, `company_id`, `name`, `status`, `created_at` | project reports |
| `tasks` | `id`, `company_id`, `project_id`, `parent_id`, `department_id`, `assignee_id`, `title`, `priority`, `status`, `spec` (JSON: `estimated_effort`, `budget_usd`, `kind`), `deadline`, `created_at`, `started_at`, `completed_at`, `status_changed_at`, `status_reason` (JSON: `message`), `milestone_id`, `category` | progress, workload, cycle/lead time, risk rules, task-kind filter, similar finished tasks (task cost) |
| `task_status_history` | `seq`, `task_id`, `company_id`, `from_status`, `to_status`, `at`, `reason`, `failure_category` | failures, review/rework, blocked time, burn chart, incidents |
| `task_dependencies` | `task_id`, `depends_on_id` | `broken_dependency` rule |
| `task_dependency_overrides` | `task_id`, `depends_on_id` | overridden dependencies are not findings |
| `task_milestones` | `id`, `project_id`, `name`, `phase`, `due_date`, `reached_at`, `first_reached_at`, `sort_order`, `created_at` | milestone status |
| `provider_accounts` | `id`, `provider`, `display_name`, `enabled`, `priority`, `monthly_limit_usd`, `health` (JSON: `status`, `consecutive_failures`, `unavailable_until`, `last_error_kind`), `created_at` | current health, user-set monthly limit |
| `models` | `account_id`, `model_id`, `info` (JSON: `pricing.source`), `overrides` (JSON: `pricing`) | which requests went to local models |
| `model_usage` | `at`, `account_id`, `model_id`, `employee_id`, `task_id`, `purpose`, `input_tokens`, `output_tokens`, `cost_usd`, `latency_ms`, `success`, `error_kind`, `cache_read_tokens`, `cache_write_tokens` | all usage, cost, error and latency figures; one task's spend |
| `router_model_stats` | `account_id`, `model_id`, `task_kind`, `requests`, `successes`, `total_latency_ms`, `known_cost_usd`, `verified_passes`, `verified_failures`, `updated_at` | model quality per task kind |
| `events` | `id`, `kind`, `at`, `summary`, `payload` (JSON) | activity, incidents, health history, switches |
| `agent_runs` | `id`, `employee_id`, `company_id`, `task_id`, `status`, `state` (JSON: `steps`, `model_switches`), `created_at`, `finished_at` | run counts, open runs, handover outcomes |
| `tool_executions` | `run_id`, `tool`, `effect`, `status`, `started_at` | execution counts, `uncertain` incidents |
| `tool_audit` | `at`, `employee_id`, `outcome`, `duration_ms` | tool calls by outcome |
| `tool_approvals` | `company_id`, `status` | pending approvals |
| `handovers` | `run_id`, `employee_id`, `report` (JSON: `reason.type`), `at` | handover counts and outcomes |
| `automation_runs` | `id`, `workflow_id`, `status`, `finished_at` | an automation's newest finished runs (schedule cost) |
| `automation_step_runs` | `run_id`, `output` (JSON: `task_id`) | the tasks a run created or worked on (schedule cost) |

Event kinds and payload fields read from `events`:

| Kind | Payload fields |
|------|----------------|
| `account_health_changed` | `account_id`, `status` (`healthy`/`degraded`/`unavailable`), `error_kind`, `unavailable_until` |
| `model_fallback` | `from.account_id`, `from.model`, `to.account_id`, `to.model`, `reason`, `task_kind`, `employee_id`, `task_id` |
| `agent_model_switched` | `from.account_id`, `from.model_id`, `to.account_id`, `to.model_id`, `reason.type`, `employee_id`, `company_id` |
| `agent_status_changed` | `run_id`, `employee_id`, `company_id`, `status` |
| `agent_failed`, `agent_recovered`, `agent_blocked` | `run_id`, `employee_id`, `company_id`, `task_id`, `reason`, `uncertain_operations` |
| `task_assigned` | `company_id`, `assignee_id`, `previous_assignee_id` |
| `emergency_stop`, `workflow_failed` | `company_id`, `error` (when present) |
| every kind (activity series) | `company_id`, `employee_id` for filtering |

Timestamps are the RFC 3339 text `aai_storage::ts` writes (UTC, microseconds,
`Z`), compared as text. Status strings are the snake_case names the owning
crates store.

Own tables (migration `0019_analytics.sql`): `analytics_report_definitions`,
`analytics_report_snapshots` (a `BEFORE UPDATE` trigger rejects every update:
snapshots are immutable), `analytics_report_schedules`.

## Definitions

- **Time**: ranges are half-open `[start, end)`. Days, weeks (Monday start) and
  months are those of a fixed UTC offset given by the caller; there is no DST
  handling because there is no timezone database - pass the user's current
  offset. Series contain every bucket of the range, empty ones included.
- **Cost coverage**: denominator = successful requests + failed requests that
  carry a cost. Failed requests without a cost are stated in the coverage note
  and not counted as missing (the gateway records no usage for a request that
  produced no response).
- **Company of a usage row**: `model_usage` has no company column. A row
  belongs to the company of its employee or, failing that, its task. Rows with
  neither cannot be attributed and are in no company's figures.
- **Percentiles**: nearest rank over the recorded samples.
- **Project completion**: same rules as `aai_tasks::progress` - leaf tasks,
  cancelled tasks excluded, weighted by `spec.estimated_effort` only when every
  counted task has one.
- **Failure classes**: `error_kind` grouped into rate limit, quota, auth,
  timeout, network, provider error, invalid request, content filter, other
  (`FailureClass::of`).
- **Failure episode**: from the first `account_health_changed` to
  `degraded`/`unavailable` until the next change to `healthy`. Time to recovery
  is over episodes with a recorded recovery.
- **Handover success**: `continued_to_completion / (continued_to_completion +
  run_failed)`; handovers followed by another handover or whose run is open are
  undecided and outside the denominator.

## Thresholds

| Constant | Value | Effect |
|----------|-------|--------|
| `SPEND_PROJECTION_MIN_COMPLETE_DAYS` | 3 | month-end spend projection withheld below this |
| `SPEND_PROJECTION_MIN_COSTED_REQUESTS` | 20 | same |
| `FORECAST_MIN_WEEKS` | 4 | project completion forecast withheld below this many complete weeks |
| `FORECAST_MIN_COMPLETIONS` | 5 | same, completions in those weeks |
| `THROUGHPUT_WEEKS` | 12 | weeks of throughput shown and used |
| `STALL_DAYS` | 7 | `stalled` risk rule |
| `BLOCKED_LONG_DAYS` | 3 | a block this long is high severity |
| `MAX_BUCKETS` | 5000 | a series with more buckets is rejected |

## Risk rules

`overdue_task`, `failed_task`, `blocked_task`, `broken_dependency`,
`milestone_overdue`, `stalled`, `no_actionable_work`, `over_budget`. Each is a
pure function of stored rows, documented in `src/projects/risk.rs` and tested
on its own. A finding names its rule and the record that shows the problem.

## What is unknown, and what would make it known

| Figure | Why unknown | What would need recording |
|--------|-------------|---------------------------|
| Remaining provider requests / tokens / quota, reset time | the gateway stores no rate-limit or quota values | rate-limit response headers per request (e.g. a `provider_limit_observations` table written by aai-gateway), the parsed `retry_after`, balance/quota reads with their time |
| Who received a handover | `handovers` has the writer only | recipient employee/run on the handover row |
| Per-employee failures/review for reassigned tasks at the time | history rows carry no assignee | assignee on `task_status_history` rows; today they are attributed to the current assignee |
| Agent time before the first status event of a run; app downtime | no initial status event, no session start/stop | an event at run creation and app start/stop events |
| Verified vs unverified completions | needs the task crate's evidence rules | a stored `verified` flag on the task |
| Uncosted share of `router_model_stats.known_cost_usd` | the table has no count of uncosted requests | that count per row |
| Events the persister dropped while lagging | not written, so not countable | a dropped-events counter in the event log |
| Company of usage rows without employee and task | no company column | `company_id` on `model_usage` |
| Hardware / electricity cost of local models | not tracked | user-entered cost rates |

## Tests

`cargo test -p aai-analytics`. Unit tests cover the pure rules (ranges and
bucketing, percentiles, projections, risk rules, CSV escaping); `tests/it`
runs every query against the real migrations with seeded rows, including a
volume test (`performance.rs`) that prints measured timings with
`-- --nocapture`.
