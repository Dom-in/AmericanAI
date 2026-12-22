# Wiring skill proposals, upkeep and requirements

`aai-skills` now provides the pieces below; nothing outside the crate calls
them yet. This note says where the calls belong. `aai-workforce` was not
changed.

## 1. Proposals from accepted reviews (`propose_from_task`)

**Where:** `crates/aai-app/src/learning.rs`, `AppCore::learn_from_review`,
right after `self.learning.record_review(..)` returns
`Ok(LearningResult::Recorded { .. })` for `ReviewOutcome::Accepted`.
Do it in `aai-app`, not inside `LessonRecorder`: `aai-workforce` already
checks the decision is on record and the criteria are verified, and
`aai-app` holds both the `LessonRecorder` and the `SkillService`.

Only propose when the evidence says the procedure is worth keeping, e.g.
the review accepted it with every acceptance criterion verified (the same
condition `LessonRecorder` uses for an `Accepted` lesson) **and** the run
took several steps (suggested: at least 3 tool calls), or it was accepted
after an earlier send-back (the fixed procedure is the valuable one).

Build the `ProposalSource` from recorded data only, never from what the
model says about itself:

| field | from |
|---|---|
| `company_id`, `employee_id`, `task_id` | the task (`task.company_id`, `task.assignee`, `task.id`) |
| `source_ref` | `format!("review:{}", decision.seq)` — the acceptance entry of `status_history`; makes the call idempotent |
| `task_title`, `summary` | `task.title`, `task.result.summary` |
| `steps` | the run's tool executions from the `aai-tools` audit log (tool name, short argument summary, ok/failed), in order |
| `evidence` | verified `task.result.evidence` entries and `test_results` |
| `permissions` | **the ceiling**: the tools the employee was actually permitted during that run (employee tool grants as enforced by the tool registry at the time), not `spec.required_tools` and not what the model asked for |
| `requirements` | optional: programs seen in `shell.run` calls, env var names the run's tools needed |

Call it as the reviewer: `Actor::System` for the automatic path (or the
reviewing human / manager employee). The employee whose work it was is
refused (`SkillError::NotPermitted`), mirroring `LessonRecorder`.

Like lesson recording this is a side effect and must not change the review
outcome: on `Err`, log at `warn` with the task id and continue. Do not
retry in a loop; the same `source_ref` returns the existing proposal.

**Wired today:** repeated work. `AppCore::offer_repeated_work`
(`crates/aai-app/src/learning.rs`) calls `propose_from_repeated_work` when a
company finished the same work three times; the rule for "the same" is in
`crates/aai-workforce/src/improve/repeat.rs`. A single accepted review does not
draft a skill.

## 2. "Save this run as a skill" (`save_run_as_skill`)

**Where:** a new desktop command next to the review actions
(`apps/desktop/src-tauri/src/commands/…`, Tasks/Reviews page button on a
completed task). Same `ProposalSource` as above with
`source_ref = format!("run:{run_id}")`, and `suggested_name` from the
dialog. The actor must be the signed-in human (`session.actor()`);
`Actor::System` and employees are refused.

## 3. Owner decisions

`edit_skill_proposal`, `approve_skill_proposal`, `reject_skill_proposal`
accept only `Actor::Human` with role Owner or Admin whose company scope
covers the proposal's company. Before calling, `aai-app` should still run
`security.require_and_record(actor, Action::PackageInstall, &Resource::Package { name }, ..)`
so the package-install policy (`deny`, re-auth window) and the security
audit apply as for any other package.

- The approval dialog shows `skill_md`, `findings`, `ceiling` and the
  revision; it sends `ProposalApproval { revision, skill_md: Some(edited) | None, scopes, acknowledge_findings }`.
  Empty `scopes` assigns the source company.
- `SkillError::Conflict` with "revision": someone edited it meanwhile; reload.
- `SkillError::ReviewRequired`: serious scan findings; ask for an explicit acknowledgement.
- `SkillError::ExceedsSource`: the edited `allowed-tools` asks for a tool the source task did not have.
- A failed install leaves the proposal `pending` with `last_error`; show it.

At startup, after `SkillService::new`, call
`skills.release_interrupted_proposals()` (next to `install_builtin_skills`).

## 4. Curator

A weekly starter automation (Automations) calls
`curator_plan(CuratorConfig::default(), now)` and, if the owner enabled
automatic upkeep, `apply_curator_plan(&Actor::System, &plan)`; otherwise
the Skills screen shows the plan (dry run) and an Apply button that sends
the same plan back with the human actor. `skill_upkeep()` feeds the usage
columns; `archive_skill` / `restore_skill` / `set_skill_pinned` /
`set_skill_locked` are human-only buttons.

## 5. Requirements

The Skills screen and the employee skill picker call
`check_requirements_for(&scope, &aai_skills::SystemHost)` (or
`check_skill_requirements` for one skill) and grey out skills whose report
is not `satisfied`, showing each `Unmet.reason`. The check never reads or
returns environment variable values.
