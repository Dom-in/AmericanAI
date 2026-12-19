# Pause, wake rules and quiet runs: wiring notes

`aai-org` owns the data and the rules. It does not run anything: the worker
(`aai-workforce`) and the command layer / desktop (`aai-app`,
`apps/desktop`) have to call it. This file is the hand-off for those owners.

Storage: migration `0038_pauses.sql` adds `org_pauses`,
`employee_wake_rules` and `company_quiet_thresholds`. All three are removed
with their company (foreign keys); pause rows of a deleted department or
employee are removed by triggers.

## 1. Scoped pause

API on `OrgService`:

| Call | Notes |
|---|---|
| `pause(scope, reason, &Actor) -> PauseRecord` | `scope` is `PauseScope::{Company, Department, Employee}`. Human actor only. Reason required (1-500 chars). `Conflict` if that exact scope is already paused or the employee is retired. |
| `resume(scope, note, &Actor) -> PauseRecord` | Human actor only. Lifts the pause on exactly `scope`; `Conflict` if that scope is not paused. Returns the closed record (resumed_by / resumed_at / note). |
| `is_paused(employee) -> Option<PauseReason>` | One indexed query (recursive department walk + `idx_org_pauses_active`; plan is tested). `None` for unknown employees. |
| `active_pause(scope)`, `active_pauses(company)`, `pause_history(company, limit)`, `paused_employees(company)` | Reads for the screens. |

Semantics:

- A department pause covers the department and every department **below** it
  (the `parent_id` tree, read at check time). Moving an employee into a
  paused department pauses them; moving out releases them.
- Pauses stack. An employee is held while any covering pause is active.
  `is_paused` reports the broadest (company, then department, then employee).
  Resuming a company does not lift a department or employee pause inside it;
  the UI should say so ("Still paused by: Backend department").
- A pause changes nothing else: no task status, no run, no employment status.
  It is not the emergency stop and does not replace it; both apply.

### Worker check (aai-workforce, `worker.rs` / `dispatch.rs`)

In `Worker::pass`, after the emergency-stop check and before a candidate is
started or resumed:

```rust
match org.is_paused(assignee).await {
    Ok(None) => { /* start or resume as today */ }
    Ok(Some(why)) => report.paused.push((task, why)),   // skip, leave the task as is
    Err(e) => { tracing::error!(%task, error = %e, "pause check failed; not starting");
                /* treat as paused: do not start */ }
}
```

Rules for the worker:

1. **Fail closed.** An error from `is_paused` means "do not start", logged,
   never silently ignored.
2. **Do not touch the task.** Leave `Assigned` / `InProgress` / `Waiting` as
   they are and keep the run's checkpoint. On resume the next pass picks the
   same task up exactly where it was (resumed runs go through the existing
   `open_run` path). Nothing is cancelled or discarded.
3. **Running work finishes its current step.** The check is at pick-up time.
   For long runs, the dispatcher should also call `is_paused` between steps
   (where it already checks the emergency stop) and park the run with
   `AgentStatus::Paused`-like semantics, resuming from the checkpoint later.
   It must not mark the run failed.
4. Paused tasks are not "deferred" and not "backing off": add a separate
   `PassReport::paused` list so Activity can show "held: department paused by
   the owner".
5. Automations that target a paused employee are skipped and logged (not
   queued forever); delegation to a paused employee should be refused with the
   pause reason so the delegator can pick someone else.

### Command layer (aai-app)

- Pass the `Actor` from `session.actor()`; never build one from model output.
  `aai-org` already refuses non-human actors, viewers and users outside the
  company's scope, but the command must still run
  `security.require(&actor, Action::EmployeeUpdate | Action::CompanyUpdate, ..)`
  so the role matrix and session revocation apply.
- Write an audit entry for each pause / resume / settings change with
  `serde_json::to_value(&record)` as details (the record carries who, scope,
  reason, when, and for a resume who/when/note).
- Events: `EmployeeUpdated` (employee scope) or `CompanyUpdated` (department
  or company scope) with payload `{ company_id, employee_id?, change:
  "paused" | "resumed", pause }`. Dedicated `EventKind`s (e.g.
  `WorkPaused` / `WorkResumed`) would be cleaner; they belong in `aai-core`.

### UI

- **Employee page, Department row, Company header:** a Pause button opens a
  dialog with a required reason. While paused: a neutral "Paused" badge,
  "Paused by <user> <relative time>: <reason>" and a Resume button (optional
  note). Use `active_pause(scope)` for the scope itself and `is_paused` /
  `paused_employees` for inherited holds ("Paused with the Backend
  department" with a link to that scope; no Resume button on the employee
  for an inherited hold).
- **Org chart / employee lists:** one `paused_employees(company)` call per
  render, badge on each held employee.
- **Company settings:** a "Pause history" list from `pause_history`.
- Keep it visually distinct from the emergency stop (red, global) and from
  Suspended (HR status).

## 2. Wake rules

Per employee, `OrgService::wake_rules(e)` (defaults when unset) and
`set_wake_rules(e, rules, &Actor)` (human only, returns before/after).

Defaults: timer **off** (interval 60 min when switched on), cooldown 30 s,
max concurrent runs 1. Bounds: interval 5-1440 min, cooldown 0-86400 s,
concurrency 1-8.

Worker use (pure functions in `aai_org::wake`):

1. Collect wake requests (`WakeTrigger::{Assignment, Comment, Automation,
   OnDemand, Timer, Mention}`) since the last pass.
2. `coalesce_wakes(requests, |e| rules[e])` merges duplicates per (employee,
   task) and returns `ignored` with a reason for mentions (`MentionOnly`:
   a mention never wakes by itself; it stays in the inbox for the next real
   wake) and timer wakes of employees whose timer is off (`TimerOff`). Log the
   ignored ones at debug level; do not drop them silently.
3. For each merged wake: `is_paused` first, then
   `admit(&rules, running_for_employee, last_run_ended_at, now)` ->
   `Start | Cooldown { until } | AtCapacity { .. }`. Not admitted means "try
   on a later pass", never "drop".
4. The timer itself (scheduling `Timer` requests every N minutes for employees
   with `timer_enabled`) lives in the worker or `aai-automation`.

Wired in `aai-app/src/safety/wakes.rs`: `start_task_work` allows
`max_concurrent_runs` tasks per employee; the background tick
(`AppCore::wake_pass`, every 60 s) fires due timers through `coalesce_wakes`
and `admit`; the cooldown applies to timer wakes only, not to starts the owner
asks for.

UI: Employee page > Settings: "Wake on a timer" toggle (off) with interval,
"Rest between runs" (seconds), "Runs at the same time" (1-8). A short note:
"Mentions never wake an employee; they read them on their next run."

## 3. Quiet-run indicator

Per company, `quiet_thresholds(c)` (default amber 5 min, red 15 min) and
`set_quiet_thresholds(c, t, &Actor)` (human only; `1 <= amber < red <=
1440`).

`thresholds.classify(last_progress, now) -> Normal | Amber | Red`
(`aai_org::quiet::classify` is the same as a free function). A threshold is
reached at exactly N minutes; a future `last_progress` counts as fresh.

**Display only.** Nothing may cancel, pause, retry or reassign a run because
of its level. `last_progress` should be the run's latest checkpoint / step /
tool-result timestamp from `aai-runtime`. Show the badge on Activity and on
the employee card ("No progress for 17 min"), re-evaluated on a client timer;
the views in `aai-app/src/views.rs` can include the level computed server-side
with the company's thresholds.

Wired in `aai-app/src/safety/quiet.rs` (`AppCore::quiet_runs`, command
`company_quiet_runs`), shown with the thresholds form in the company's Pauses
panel. Nothing reads the level except the screen.

## Test DB caveat

`Db::open_in_memory` has one connection. In tests, never hold a connection or
transaction from the pool while calling an `OrgService` method (it would wait
forever for the same connection). `aai-org`'s own methods acquire, use and
release within one call; the security service used to get a human actor in
tests runs on a separate in-memory database.
