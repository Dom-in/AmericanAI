# Agent Runtime

Crate: `crates/aai-runtime`.

**AmericanAI owns the employee's work. A model is a replaceable worker.**
Nothing an agent has done lives only inside a model's conversation. It is all
in the database, in a provider-neutral form, written after every step.

## What is persisted

| Record | Table | Purpose |
|--------|-------|---------|
| Run | `agent_runs` | One employee pursuing one objective: status, identity, current model, counters, structured progress notes |
| Transcript | `run_messages` | Every message in the neutral format. Append-only. Never truncated. |
| Tool executions | `tool_executions` | One row per tool call, written before the tool runs and updated after |
| Handovers | `handovers` | Structured reports written whenever work changes hands |

## Progress notes

Agents call the built-in `record_progress` tool to save what they completed,
decided and found, what is pending and what to do next. These notes are
structured state, not conversation. They are placed in the system prompt on
every step, so they survive both transcript trimming and model changes.

## The run loop

`Engine::run(run_id)` drives a run until it completes, fails, blocks, pauses or
has to wait. It can be called again at any time and continues from the last
checkpoint. Each iteration:

1. Asks `RunControl` whether to pause (emergency stop, paused company,
   department, project or agent). Pauses happen between steps, so an operation
   in flight is never cut off.
2. Settles any tool calls the last model message requested.
3. Rebuilds the request from persisted state, fitted to the current model's
   context window.
4. Calls the current model. The run stays on that model for as long as it works.

## When a model fails

| Failure | Action |
|---------|--------|
| Transient, still failing after the client's own retries | Hand over, switch |
| Usage limit, quota, credentials | Hand over, switch |
| Model cannot serve the request | Hand over, switch |
| Request is invalid | Fail the run. Another model would not help. |
| Nothing suitable available | Status `waiting_for_resources`. The run resumes later from its checkpoint. |

A model that failed is not tried again within the same activation. A cap on
switches per activation and a cap on total steps bound every loop.

## Handover protocol

Before a replacement model is selected, the runtime:

1. Builds a `HandoverReport` from persisted state: agent, role, previous model,
   task, objective, status, reason, last completed action, work completed,
   files modified, discoveries, decisions, blockers, pending operations,
   operations with unknown outcome, next recommended action, references to the
   full record, timestamp.
2. Persists it and publishes `agent_handover`.
3. Only then chooses the replacement and publishes `agent_model_switched`.

The report is assembled by the runtime, not written by the outgoing model.
The usual reason for a handover is that the outgoing model cannot be reached.

The replacement receives the identity, objective, progress notes and handover
report in its system prompt, followed by as much of the transcript as fits.

Handovers are also written on pause and on recovery after an interruption.

## No duplicated work

Every tool call is recorded as `started` before it executes and updated to
`succeeded` or `failed` afterwards. On resume:

| Recorded state | Tool effect | What happens |
|----------------|-------------|--------------|
| succeeded or failed | any | The recorded result is reused. The tool does not run again. |
| started (outcome unknown) | read | Run again. Reads are safe to repeat. |
| started (outcome unknown) | write or external | Not run again. The model is told the outcome is unknown and must inspect the real state before deciding to retry. |

## Recovery after a crash or restart

`Engine::recover_interrupted()` is called at startup. Every run that was
mid-execution is reconciled: unfinished tool calls become `uncertain`, a
handover report with reason `interrupted` is written, and the run is marked
`recovering`. The application then resumes each with `run`.

## Boundaries

The runtime knows nothing about providers or specific tools.

- `ModelClient` (`select`, `call`) is implemented by the application over the
  router and gateway.
- `ToolExecutor` (`specs`, `effect`, `execute`) is implemented over the tool
  registry, where permissions and approvals are enforced.

## Tests

`tests/switching.rs` uses a scripted model client, so every limit, outage and
crash is deterministic and free:

- stays on one model while it is healthy
- usage limit moves work to another provider with state and conversation intact
- rate limit switches between two accounts of the same provider
- outage falls through a chain of four providers
- invalid request fails without switching
- replacement without tool support is never chosen
- waits when nothing is compatible, resumes when a model returns
- replacement with a smaller context window gets a fitted context
- twelve agents switch simultaneously without mixing state
- pause between steps and resume
- restart recovers an interrupted agent without repeating a write
- a finished action is not repeated when its result had not been delivered
- runaway loops stop at the step limit
- a run cannot be executed twice at once
