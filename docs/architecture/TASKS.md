# Projects and tasks

`aai-tasks` owns projects, tasks, the dependency graph between tasks, and the
rule that a task is complete only when its acceptance criteria have passing
evidence. It also contains the scheduler that proposes which ready task goes
to which employee.

**Status: Built and tested; not wired into the application** for the version
committed at `HEAD`. Tests:
[crates/aai-tasks/tests/lifecycle.rs](../../crates/aai-tasks/tests/lifecycle.rs)
(16), [structure.rs](../../crates/aai-tasks/tests/structure.rs) (13),
[reporting.rs](../../crates/aai-tasks/tests/reporting.rs) (5). **In progress:**
the working tree holds a large uncommitted extension (milestones, board,
history, pause, links, saved views, migration `0015`). It is described in its
own section; test files for it appeared during the day
([board_claims.rs](../../crates/aai-tasks/tests/board_claims.rs) 12,
[history_time.rs](../../crates/aai-tasks/tests/history_time.rs) 8) and are
uncommitted. The desktop's
Projects and Tasks screens are placeholders.

## Model

Source: [src/model.rs](../../crates/aai-tasks/src/model.rs),
[src/status.rs](../../crates/aai-tasks/src/status.rs).

| Type | Notes |
|------|-------|
| `Project` | Belongs to a company; has a status; progress is computed from its tasks, never stored |
| `Task` | Company, optional project, optional parent, optional assignee, priority, status, `TaskSpec`, optional `TaskResult` |
| `TaskSpec` | `kind`, `acceptance_criteria`, `required_skills`, `required_tools`, `required_capabilities`, `estimated_effort`, `budget_usd`, `model_policy`, `attachments` |
| `TaskResult` | `summary`, `deliverables`, `evidence`, `test_results`, `failure` |
| `Evidence` | `criterion_index`, `kind`, `description`, `passed`, `verified_by`, `reference` |
| `StatusReason` | `source` (`Manual`, `Dependency`, `Parent`) and a message; lets the engine tell its own holds from a person's |

### Status

At `HEAD` there are 12 statuses:

```mermaid
stateDiagram-v2
  [*] --> Backlog
  Backlog --> Planned
  Planned --> Ready
  Ready --> Assigned
  Assigned --> InProgress
  InProgress --> Waiting
  InProgress --> Blocked
  InProgress --> Reviewing
  Reviewing --> Testing
  Reviewing --> Completed
  Testing --> Completed
  InProgress --> Failed
  Failed --> Ready
  Completed --> [*]
  Cancelled --> [*]
```

The diagram shows the main path only; most non-terminal statuses can also
move to `Waiting`, `Blocked` and `Cancelled`, and `InProgress` can move
straight to `Completed`. The authoritative table is `allowed_next` in
`src/status.rs`; anything outside it is rejected
(`transitions_outside_the_table_are_rejected`). `Completed` and `Cancelled`
are terminal. `Failed` is not: it can go to `Ready` (retry) or `Cancelled`.
The working tree adds a thirteenth status, `Paused`.

## Rules and the tests that cover them

| Rule | Test (`tests/lifecycle.rs` unless noted) |
|------|------|
| Work cannot start while a dependency is incomplete | `work_cannot_start_while_dependencies_are_incomplete` |
| Starting work requires an assignee | `starting_work_requires_an_assignee` |
| Completing a task promotes dependents whose dependencies are all complete | `completing_a_task_promotes_dependents_whose_dependencies_are_all_complete` |
| A manual hold is not lifted by dependency completion | `manual_holds_are_not_lifted_by_dependency_completion` |
| Completion needs passing evidence for every acceptance criterion | `completion_requires_passing_evidence_for_every_criterion` |
| Completion is refused with failing tests, recorded failures or bad evidence | `completion_is_refused_for_failing_tests_recorded_failures_and_bad_evidence` |
| A task without criteria can complete but is reported as unverified | `task_without_criteria_completes_but_is_reported_unverified` |
| Failure blocks direct dependents; retry releases them | `failing_blocks_direct_dependents_and_retrying_releases_them` |
| Dependency cycles are rejected with a readable path | `structure.rs`: `dependency_cycles_are_rejected_with_a_readable_path` |
| A parent cannot complete while subtasks are open | `structure.rs`: `parent_cannot_complete_while_subtasks_are_open` |
| Cancelling a parent cancels its open subtree | `structure.rs`: `cancelling_a_parent_cancels_its_open_subtree` |
| Project completion is computed, not claimed | `structure.rs`: `project_completion_is_computed_not_claimed` |
| The scheduler stays within employee capacity and active projects | `reporting.rs`: `scheduler_proposes_ready_work_within_capacity_and_applying_it_drains_the_queue`, `scheduler_only_hands_out_work_from_active_projects` |

A criterion counts as verified when it has at least one passing piece of
evidence and no failing one.

## Public API (committed)

`TaskService::new(db, bus)`. Mutations take an internal write lock, so they
are serialised within one process.

| Area | Methods |
|------|---------|
| Projects | `create_project`, `update_project`, `set_project_status`, `get_project`, `list_projects`, `project_progress` |
| Tasks | `create_task`, `update_task`, `record_result`, `get_task`, `list_tasks`, `task_detail`, `subtask_tree` |
| Dependencies | `add_dependency`, `remove_dependency`, `dependency_graph`, `refresh_readiness` |
| Assignment | `assign`, `unassign`, `next_assignments(company, &dyn WorkforceView, limit)` |
| Lifecycle | `transition`, `complete`, `fail`, `cancel`, `retry` |
| Reporting | `company_task_stats`, `employee_workload` |

`next_assignments` proposes; it does not assign. The caller applies the
proposals with `assign`. `WorkforceView`
([src/scheduler.rs](../../crates/aai-tasks/src/scheduler.rs)) is how the
scheduler learns who exists and what they can do without depending on
`aai-org`.

Events are listed in [EVENTS.md](EVENTS.md).

## In progress: the working-tree extension

Seen on 2026-12-17, uncommitted, subject to change. Method names are from the
files under [src/service/](../../crates/aai-tasks/src/service/).

| Area | Methods | New tables (migration `0015_tasks_ext`) |
|------|---------|-----------------------------------------|
| Milestones and roadmap | `create_milestone`, `update_milestone`, `delete_milestone`, `get_milestone`, `list_milestones`, `milestone_progress`, `roadmap` | `task_milestones` |
| Board | `create_custom_status`, `update_custom_status`, `delete_custom_status`, `list_custom_statuses`, `board_columns`, `board`, `set_phase`, `move_task`, `confirm_move`, `reorder` | `task_custom_statuses` |
| History and time | `status_history`, `time_in_status`, `actual_time`, `task_timeline` | `task_status_history` |
| Pause | `pause_tasks`, `resume_tasks` | columns on `tasks` |
| Claims, links, reports | `claim`, `add_link`, `remove_link`, `list_links`, `record_completion_report`, `set_progress_note` | `task_links` |
| Dependency overrides | `override_dependency`, `revoke_dependency_override`, `list_dependency_overrides` | `task_dependency_overrides` |
| Search and saved views | `search_tasks`, `list_tasks_sorted`, saved view CRUD, `run_saved_view` | `task_saved_views` |
| Reports | `department_progress`, `project_dashboard`, `reports` | none |

The extension also changes which event kind task edits use (see
[EVENTS.md](EVENTS.md)).

## Known gaps

- Not reachable from the desktop.
- Nothing reviews a task in `Reviewing` automatically; evidence must be
  supplied by a caller. `verified_by` is a recorded claim, not an
  authenticated identity.
- `TaskSpec::model_policy`, `required_tools` and `budget_usd` are stored but
  not read by the dispatcher in `aai-workforce`. A run's tools come from the
  employee's permissions, not from the task.
- A run failure is recorded as `FailureCategory::Unknown` by the dispatcher.
- The write lock is per process. Two processes on one database are not
  coordinated by it.
- `remove_dependency` does not refuse finished tasks at `HEAD` (see
  [EVENTS.md](EVENTS.md), inconsistency 1).
