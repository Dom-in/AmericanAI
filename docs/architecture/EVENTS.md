# Events

Services publish an `Event` on an in-process `EventBus` after a state change
commits. Subscribers (the desktop UI, the notification mapper, the event
persister) react to it, and one subscriber writes every event to the `events`
table, which is what the Activity screen reads.

**Status: Built and tested** for the bus and the log
([crates/aai-core/src/event.rs](../../crates/aai-core/src/event.rs),
[crates/aai-storage/src/events.rs](../../crates/aai-storage/src/events.rs)).
Payloads are **untyped JSON with no shared schema**, and publishers disagree
in several places; the disagreements are listed at the end and matter to
anyone consuming events.

## The bus

```rust
pub struct Event { pub id: EventId, pub kind: EventKind, pub at: DateTime<Utc>,
                   pub summary: String, pub payload: serde_json::Value }

impl EventBus {
    pub fn new(capacity: usize) -> Self          // capacity.max(16); Default = 1024
    pub fn publish(&self, event: Event)          // never fails, never blocks
    pub fn subscribe(&self) -> broadcast::Receiver<Event>
}
```

- It is a `tokio::sync::broadcast` channel. A subscriber that falls more than
  the capacity behind receives `Lagged` and **loses** the skipped events.
- Publishing with no subscribers discards the event.
- `EventKind` serialises as snake_case (`task_status_changed`).

## Durability

`AppCore` starts one task that subscribes and calls `EventLog::append` for each
event ([crates/aai-app/src/lib.rs](../../crates/aai-app/src/lib.rs)). On
`Lagged` it logs and continues, so under a burst larger than the buffer the
durable log has holes. The log is therefore "what the persister managed to
see", not a write-ahead record: state tables are the source of truth, and the
research ADR's "log-first" condition for the bus
(`docs/research/TECHNOLOGY_DECISIONS.md`, ADR-07) is not met. Services tested
without `AppCore` (all of router, runtime, tasks, org, comms, workforce) have
no persister unless the test adds one.

## Catalogue

43 kinds are defined. "Publisher" is the crate that calls `bus.publish` with
that kind in non-test code, found by searching the working tree on 2026-12-17.
Payload fields are as written in the publishing code.

### Accounts and models

| Kind | Publisher | Payload |
|------|-----------|---------|
| `account_connected` | gateway | `account_id`, `provider` |
| `account_updated` | gateway | `account_id` |
| `account_removed` | gateway | `account_id` |
| `account_health_changed` | gateway | `account_id`, `status`, `error_kind`, `unavailable_until` |
| `models_discovered` | gateway | `account_id`, `count` |
| `model_request_completed` | gateway | `account_id`, `model`, `success`, `latency_ms`, `input_tokens`, `output_tokens`, `cost_usd`, `error_kind`, `employee_id`, `task_id` |
| `model_fallback` | router (`Router::chat`, `chat_stream` only) | `from` {`account_id`, `model`}, `to` {`account_id`, `model`}, `reason`, `error`, `task_kind`, `employee_id`, `task_id` |

`Gateway::reset_health` publishes `account_health_changed` whether or not the
status changed.

### Agent runs

Published by `aai-runtime`
([engine.rs](../../crates/aai-runtime/src/engine.rs)). Every runtime event
also carries `run_id`, `employee_id`, `company_id`, `task_id` and `model` (an
object: `account_id`, `model_id`, `provider`, `context_window`, or null).

| Kind | Additional payload |
|------|--------------------|
| `agent_started`, `agent_resumed` | none |
| `agent_status_changed` | `status`, `reason` |
| `agent_paused` | `reason` |
| `agent_completed` | `steps`, `model_switches` |
| `agent_failed` | `reason` |
| `agent_handover` | `reason` (object), `from_model` (object), `last_completed_action`, `next_recommended_action`, `uncertain_operations` (a count) |
| `agent_model_switched` | `from` (object), `to` (object), `reason` (object), `error_code` |
| `agent_recovered` | `uncertain_operations`, `steps` |
| `agent_blocked` | `reason`, `needs` |
| `agent_requested_help` | `reason`, `needs` |

Two of these have a second publisher with a different payload:

| Kind | Second publisher | Its payload |
|------|------------------|-------------|
| `agent_blocked` | aai-tools, when a call is held for approval | `reason: "tool_approval_required"`, `approval_id`, `tool`, `risk`, `run_id`, `employee_id`, `task_id`, `company_id` |
| `agent_requested_help` | aai-comms, `CommsService::escalate` | `employee_id`, `to`, `to_employee_id`, `task_id`, `channel_id`, `message_id`, `reason` |

### Organisation

Published by `aai-org`.

| Kind | Payload |
|------|---------|
| `company_created` | `company_id`; from a template also `template_id`, `departments`, `employees` |
| `company_updated` | `company_id`, `changed`. Also used for department changes: `company_id`, `department_id`, `change` (`department_renamed` or `department_head_changed`) and details |
| `company_deleted` | `company_id`, `name`, `employees_removed` |
| `department_created` | `company_id`, `department_id`, `parent_id`; from a template also `head_id` |
| `department_deleted` | `company_id`, `department_id` and details |
| `employee_hired` | `company_id`, `employee_id`, `department_id`, `manager_id`, `role_kind`, `title`; through recruitment also `recruitment` |
| `employee_updated` | `company_id`, `employee_id`, `change` (`details`, `profile`, `manager`, `department`), and `from`/`to` where relevant |
| `employee_status_changed` | `company_id`, `employee_id`, `from`, `to`; on reinstatement also `reinstated` |
| `employee_retired` | `company_id`, `employee_id`, `previous_status`, `reassigned_reports`, `new_manager_id`, `vacated_departments` |

### Projects and tasks

Published by `aai-tasks`. "Task payload" means `task_id`, `company_id`,
`project_id`, `parent_id`, `assignee_id`, `status`
(`task_payload` in [service/tasks.rs](../../crates/aai-tasks/src/service/tasks.rs)).

| Kind | Payload |
|------|---------|
| `project_created` | `project_id`, `company_id`, `status` |
| `project_updated` | `project_id`, `company_id`, `change` (`project_updated` with `fields`, or `status` with `from`, `to`) |
| `task_created` | task payload, `dependencies`, `priority` |
| `task_assigned` | task payload, `previous_assignee_id` |
| `task_status_changed` | task payload, `from`, `to`, `reason`, `cause` |
| `task_updated` | task payload, `change` and change-specific fields. **Working tree only**, see below |
| `milestone_created` | `milestone_id`, `company_id`, `project_id`, `name`, `phase`, `due_date`. **Working tree only** |
| `milestone_reached` | `milestone_id`, `company_id`, `project_id`, `name`, `reached_at`, `reach_count`, `completed_tasks`. **Working tree only** |

The committed `aai-tasks` (`HEAD`) and the working tree differ:

- At `HEAD`, task edits (`update_task`, `record_result`, `add_dependency`,
  `remove_dependency`) are published as **`project_updated`** with the task
  payload and `change` of `task_updated`, `task_result_recorded`,
  `dependency_added` or `dependency_removed`. `task_updated` is not used.
- In the uncommitted working tree the same edits are published as
  `task_updated`, further `change` values exist (`link_added` and others), the
  milestone kinds are published, and board and saved-view changes are published
  as `settings_changed` with a `change` field.

### Application

| Kind | Publisher | Payload |
|------|-----------|---------|
| `emergency_stop`, `emergency_resume` | aai-app | null |
| `settings_changed` | aai-app (`key`), aai-comms notification preferences (`key`), aai-tasks working tree (`change`, ids), aai-mcp working tree (`event`, `server_id`) | varies by publisher |

### Defined but never published

`manager_reassigned`, `task_commented`, `workflow_triggered`,
`workflow_completed`, `workflow_failed`. At `HEAD` also `task_updated`,
`milestone_created`, `milestone_reached`.

`aai-memory` accepts a bus (`MemoryService::with_events`) and publishes
nothing. `aai-git` publishes nothing. `aai-comms` reports message activity on
its own channel type, `CommsEvent`
([crates/aai-comms/src/lib.rs](../../crates/aai-comms/src/lib.rs)), because
`EventKind` has no message kinds.

## Consumers

| Consumer | Reads |
|----------|-------|
| Event persister (aai-app) | everything, into `events` |
| Desktop UI | forwarded to the webview; the frontend's own list of kinds in [apps/desktop/src/lib/api.ts](../../apps/desktop/src/lib/api.ts) (`EVENT_KINDS`) had 36 entries when read and lacked `task_updated`, `task_commented`, the milestone and the workflow kinds |
| `NotificationService::forward_bus_events` (aai-comms) | maps events to owner notifications in [notification/mapping.rs](../../crates/aai-comms/src/notification/mapping.rs); not started by the application |

## Inconsistencies a consumer must know

Ordered by how likely they are to cause a wrong result.

1. **`project_updated` carried task edits at `HEAD`.** The notification mapper
   turns a `project_updated` whose `status` or `to` is `completed` into a
   "project completed" milestone notification. At `HEAD` a task edit on a
   completed task carries the task's `status: "completed"` under that kind.
   `remove_dependency` has no finished-task guard, so that path would raise a
   false project-completed notification. Found by reading the two files; not
   reproduced by a test. The working tree's move to `task_updated` removes it.
2. **`agent_blocked` from the tool gatekeeper is not recognised as an approval
   request.** The mapper decides "approval needed" from `approval_required`,
   `needs_approval`, `awaiting_approval`, or text in `blocked_on`,
   `reason_kind`, `kind`, `status`. aai-tools sends
   `reason: "tool_approval_required"` and `approval_id`. The owner would see
   "agent blocked" instead of an approval prompt.
3. **Model identifiers are objects where the mapper expects strings.** Runtime
   sends `from`, `to`, `from_model`, `model` as objects; the router sends
   `from`/`to` as `{account_id, model}` (field `model`, where runtime uses
   `model_id`). The mapper reads strings, so switch notifications never name
   the models. No publisher sends the display fields the mapper looks for
   (`employee_name`, `agent_name`, `task_title`, `account_name`).
4. **`agent_requested_help` and `agent_blocked` each have two payload shapes**
   (tables above). A consumer must branch on which fields are present.
5. **Status changes are spelled three ways:** `employee_status_changed` uses
   `from`/`to`; `agent_status_changed` uses `status`/`reason`;
   `task_status_changed` uses `from`/`to`/`reason`/`cause` plus `status`.
6. **Department rename and head change are `company_updated`**; there is no
   `department_updated` kind.
7. **`model_fallback` is not published during agent runs.** `RoutedModels`
   calls the gateway directly; the switch is reported as
   `agent_model_switched` instead. See [FAILOVER.md](FAILOVER.md).
8. **`settings_changed` is used as a general "something configurable changed"
   kind** by four crates with four payload shapes.

## Adding a kind

See [../development/CONVENTIONS.md](../development/CONVENTIONS.md). In short:
add the variant in `aai-core`, document publisher and payload here, add it to
the notification mapper if the owner should hear about it, and add it to the
desktop's `EVENT_KINDS`.
