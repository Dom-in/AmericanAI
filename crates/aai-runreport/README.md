# aai-runreport

A model-free, fact-based report of what one run actually did, built only from
what was recorded. Status: **wired (v0.1.1)**: when a run on a task completes or fails,
`aai-app/src/run_report_hooks.rs` (`RunReportHooks`) attaches its checks as
evidence, a completion report (if the task has none) and a "Run report"
deliverable (`kind: run_report`, `location: run:<id>`); the `run_report`
command builds it on demand.

```rust
let report = aai_runreport::build(&db, run_id).await?;   // RunReport (serde)
let markdown = report.to_markdown();                       // plain Markdown
let evidence = report.check_evidence();                    // Vec<aai_tasks::Evidence>
let hand_in = report.completion_report();                  // aai_tasks::CompletionReport
```

## What it reports, and from where

| Section | Source (read-only) | Rule |
|---|---|---|
| Status, stop reason, steps, start/end, wall-clock time | `agent_runs` via `RunStore::get` | A run that has not ended says so; times run to its last update |
| Files created / changed / deleted / moved | `tool_executions.result.files_modified` of **succeeded** calls | Kind comes from the tool (`fs.write` "created"/"overwrote", `fs.edit`, `fs.delete`, `fs.move`); other tools are "modified (how not recorded)". Uncertain, cancelled or held calls never count as changes |
| Commands and exit codes | `shell.run` and `cargo.*` calls | The exit code is read only from the tool layer's own lines, before `--- stdout ---`: a command cannot fake one by printing it |
| Tests / lint / build / format checks | `cargo.test/clippy/build`, `cargo.fmt` with `check`, and recognised `shell.run` command lines | Passed / failed only on a recorded exit code (or cargo summary line). Timeouts, kills, missing output and "0 tests ran" are `Unknown`. Refused, rejected or held calls are not checks |
| Approvals | `tool_approvals` for the run | Status, who decided, note, execution outcome |
| Model, fallbacks | `RunState.current_model`, `handovers` (outgoing model + reason), `model_usage` | Usage-limit, outage and incompatibility handovers are flagged as fallbacks |
| Tokens | `RunState.input_tokens/output_tokens` | Provider-reported sums; a response without counts adds nothing |
| Cost | `model_usage.cost_usd` | `NotRecorded`, `Unpriced`, `PartlyPriced` (a floor) or `Priced`. Never a guessed price, never "$0" for unknown |
| Employee's claim | `RunState.result`, else the last assistant message among the last 20 | Kept apart and labelled as a claim |
| Claims vs evidence | the claim text and the progress notes' `files_modified` | "tests pass", "build passes", "clippy is clean", "done", and noted files, each marked Supported / Contradicted / No evidence, citing call ids |

Anything the record does not show is listed under `not_recorded`; any list that
hit its read cap (`MAX_EXECUTIONS` = 2000, `MAX_APPROVALS`, `MAX_HANDOVERS`,
`MAX_MODELS`) is listed under `truncated`. Database errors and corrupt rows are
returned as `ReportError`, never skipped.

Known limit: `model_usage` has no run id, so usage is matched by employee,
task (or no task) and the run's time window. Two simultaneous runs of one
employee on one task would share the figures; the report states this
attribution in `usage.attribution`. A `run_id` column on `model_usage` would
remove the ambiguity (needs a migration; not done here).

## Wiring notes

1. **Attach to the task result as evidence.** Where the workforce finishes a
   run on a task (the place that calls `TaskService` to record the result,
   next to the run preparer in `aai-workforce`), after the run reaches a
   terminal status or is stopped:
   ```rust
   let report = aai_runreport::build(&db, run.id).await?;
   result.evidence.extend(report.check_evidence());      // only checks with a known result
   result.completion_report.get_or_insert_with(|| report.completion_report());
   // keep the full text too, e.g. as a deliverable or task comment:
   // Deliverable { name: "Run report".into(), kind: "report".into(), location: format!("run:{}", run.id) }
   ```
   `check_evidence` carries `criterion_index: None` (general evidence); mapping
   a check to an acceptance criterion stays the reviewer's or verifier's job.
   Failed checks become `passed: false` evidence, which (correctly) blocks
   evidence-gated completion until they are superseded.
   This also covers PAPERCLIP idea #9 ("every run leaves a progress note"):
   post `report.to_markdown()` as the run's note on the task thread, and
   HERMES idea #6 (structured completion summary with files changed and
   verification done).

2. **Show it on the run detail screen.** Add a Tauri command in
   `apps/desktop/src-tauri/src/commands/` such as
   `run_report(run_id) -> RunReport` (serialised as JSON), and render the
   sections in the run view; or return `to_markdown()` for a first version.
   Keep the "employee's claim (not evidence)" block visually distinct from the
   recorded facts, and show `Support::Contradicted` / `Unsupported` claims as
   warnings. Build it on demand (it is read-only and bounded), or cache the
   JSON with the task result when the run ends.

3. `ReportError` converts into `aai_core::CoreError` for command handlers.

## Tests

`cargo test -p aai-runreport`: unit tests for output parsing (including fake
exit codes in stdout), Markdown escaping, and integration tests on in-memory
databases seeded with real migrations: completed runs, contradicted and
unsupported claims, paused runs with uncertain/held/rejected/refused calls,
fallback handovers, partly priced and unpriced usage, usage from other
employees or outside the window, corrupt rows, the 2000-call cap, JSON round
trip and task-engine evidence.
