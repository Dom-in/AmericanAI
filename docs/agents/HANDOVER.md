# Handover

A handover report is the structured note the runtime writes whenever the
model serving a run stops serving it: because of a limit, an outage, an
incompatibility, a pause, or an interruption. The next model (or the same one
later) starts from that report and the persisted run state, not from the
previous model's hidden conversation state.

**Status: Built and tested; not wired into the application.** Source:
[crates/aai-runtime/src/handover.rs](../../crates/aai-runtime/src/handover.rs).
Tests: [crates/aai-runtime/tests/switching.rs](../../crates/aai-runtime/tests/switching.rs)
(16). The wider engine is documented in
[../architecture/AGENT_RUNTIME.md](../architecture/AGENT_RUNTIME.md), and the
failure path that triggers most handovers in
[../architecture/FAILOVER.md](../architecture/FAILOVER.md).

## When one is written

| `HandoverReason` | Trigger |
|------------------|---------|
| `UsageLimit` | The model call failed with an account-level failure (quota, credential) |
| `ProviderUnavailable` | Transient failure that outlasted retries, or no route |
| `ModelIncompatible` | The model cannot serve the request (not found, context too long, unsupported feature) |
| `Paused` | `RunControl::should_pause` returned a reason between steps |
| `Interrupted` | `Engine::recover_interrupted` found the run mid-execution after a restart |
| `Reassigned` | Defined in the enum; no code constructs it |

The report is inserted into `handovers` **before** a replacement is selected,
so it exists even if selection fails or the process dies.

## What it contains

`HandoverReport` fields: `run_id`, `agent_id`, `agent_name`, `agent_role`,
`from_model`, `task_id`, `objective`, `status`, `reason`,
`last_completed_action`, `work_completed`, `files_modified`, `discoveries`,
`decisions`, `blockers`, `pending_operations`, `uncertain_operations`,
`next_recommended_action`, `context_references`, `steps_taken`, `at`.

Where the content comes from:

| Content | Source (`HandoverReport::build`) |
|---------|--------|
| Objective, task, agent identity, steps taken, source model | The run row and its persisted state |
| `work_completed`, `decisions`, `discoveries`, `blockers`, `files_modified`, `pending_operations`, `next_recommended_action` | `ProgressNotes` (`completed`, `decisions`, `findings`, `blockers`, `files_modified`, `pending`, `next_action`), which the agent maintains by calling the built-in `record_progress` tool |
| `last_completed_action` | Run state, updated by the engine as steps finish |
| `uncertain_operations` | Tool executions whose status is `Uncertain`, rendered as `tool(arguments) [call id]` |
| `context_references` | Two fixed pointers: the run's transcript (message count) and its tool executions (count) |

`HandoverReport::build` assembles it from the store; `to_prompt` renders it as
text for the next model.

**The report is only as good as the agent's progress notes.** An agent that
never calls `record_progress` hands over the objective, the tool history and
little else. The system prompt asks agents to record progress; nothing forces
them to.

## Uncertain operations

Each tool call is recorded in `tool_executions` with an `ExecutionStatus`:
`Started`, `Succeeded`, `Failed`, `Uncertain`.

- `ToolEffect::Read` calls can be repeated freely.
- A `Write` or `External` call found in `Started` after a crash may or may not
  have happened. It is marked `Uncertain`, is **not** re-executed, and is
  listed in the handover so the next model checks the real state first.
- A call recorded as `Succeeded` whose result had not yet been delivered to
  the model is delivered from the record, not executed again.

Tests: `restart_recovers_an_interrupted_agent_without_repeating_a_write`,
`a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered`.

## What the next model sees

The request is rebuilt each step from persisted state
([crates/aai-runtime/src/context.rs](../../crates/aai-runtime/src/context.rs)):
system prompt, the latest handover rendered as text, and the stored messages,
fitted to the model's context window (`ContextBudget`: reserve 4096 output
tokens, assume a 32000-token window when unknown). Test:
`replacement_with_a_smaller_context_window_gets_a_fitted_context`.

## Events

`agent_handover` (reason, source model, last completed action, next
recommended action, count of uncertain operations) followed by
`agent_model_switched` when a replacement is found. Payloads are in
[../architecture/EVENTS.md](../architecture/EVENTS.md).

## Known gaps

- Not reachable from the application; the desktop chat has no handover.
- A revoked or invalid key is reported with reason `UsageLimit`, because every
  account-level failure maps to it.
- Provider-specific reasoning state (thinking blocks, cached prompt prefixes)
  is not transferred between models.
- The task discussion in `aai-comms` and memories in `aai-memory` are not
  included; `context_references` points only at the run's own transcript and
  tool executions.
- No test uses a real model, so whether the rendered report is sufficient for
  a real model to continue well is unverified.
