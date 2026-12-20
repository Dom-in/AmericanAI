# Wiring aai-extagent

## Status (v0.1.1)

Connected: `aai_app::ext_agents` (one `ExternalAgentRunner` on `AppCore`,
`LaunchGate` over the emergency stop, company/employee pauses, the
employee's effective tools and the company's approval policy; owner-only,
audited save / enable / remove / sign-in / approve; `ext_agent_run`; the
emergency stop cancels external runs and closes sign-in windows), the
Tauri commands in `apps/desktop/src-tauri/src/commands/ext_agents.rs`, and
the desktop screen `features/external-agents` (route `/external-agents`).
The "trusted repository" mark is an app setting set by
`AppCore::ext_agent_set_repo_trusted` until aai-git has its own flag; the
screen sets it per repository (command `ext_agent_set_repo_trusted`).

Workforce: an employee is staffed on an agent CLI by the owner
(`AppCore::ext_agent_set_staffing`, a person, audited; shown on the screen).
`aai_workforce::Dispatcher::with_external` hands that employee's tasks to
`aai_app::ext_agents::ExtWork` instead of the engine: it picks the task's
repository (its project's one repository with a local clone, or the
company's only one), reuses or creates the task's worktree from the default
branch, and launches with `launch_ref` = the task id and `base_ref` = the
worktree's base commit. The run record is kept as for engine runs:
`Working` while the CLI runs, `WaitingForApproval` until the owner decides
the launch, `WaitingForResources` (with `retry_at` from a reported reset
time) when busy or limited, `Blocked` when refused, `Completed` / `Failed`
from the exit. A finished run always sends its task to review, with the
fenced summary and the worktree; nothing is committed. Still open: the
provider dashboard's subscription rows and "Open in terminal".

The original plan follows.

## Storage

Migration `crates/aai-storage/migrations/0049_external_agents.sql` adds
`external_agent_specs` and `external_agent_approvals`. `ExtAgentStore::new(db)`
owns all SQL. No credential is ever stored there; `spec_json` holds only a
secret-store reference for API-key mode.

## App (aai-app / Tauri commands)

1. Build one `ExternalAgentRunner::new(store, gate, secrets)` at startup and
   keep it for the app's lifetime (it holds the per-login concurrency counts).
   - `gate`: implement `LaunchGate` over existing state: `emergency_stopped`
     from the security service, `company_paused` / `employee_paused` from the
     org service, `employee_has_permission(e, PERM_EXTERNAL_AGENT)` from the
     employee's permission set, `approval_policy` from the company, and
     `repo_trusted(company, repository_id)` from a new owner-maintained
     "trusted repository" flag on aai-git's connected repositories.
   - `secrets`: the same `aai_gateway::KeyringStore` the gateway uses. Secret
     references are `extagent.<spec id>` by convention.
2. Approvals: list `ExtAgentStore::pending_approvals()` in the approvals inbox
   next to tool approvals; decide with `ExtAgentStore::decide(id, approve)`.
   The request's `reason` already states the trust boundary and any warnings
   (custom CLI, API-key exposure, repository config).
3. Emergency stop: cancel every running external run's `CancellationToken`
   and call `TerminalHandle::terminate()` on every open terminal window.
   Poll `TerminalHandle::finished()` to drop closed windows.

## Agents tab (settings UI)

Per spec, show:

- **Installed / version**: `detect(&spec)`. If `installed == false`, show the
  missing-tool popup ("Download" / "Cancel"). This crate never installs
  anything; "Download" opens the vendor's official install page or asks an
  employee with the install permission, after the owner confirms.
- **Connection**: `connection_status(&spec, secrets)` returns one of
  Signed in / Not signed in / Key set / Key not set / CLI missing /
  Not allowed by vendor terms / Unclear (ask vendor) / Visible terminal only /
  Unknown (no documented status command).
- **Sign in** button (vendor-login mode): `open_login_window(&spec, &human,
  emergency_stopped)`; show `spec.auth.login.instructions`. Needs a verified
  `HumanActor` from the session.
- **Open in terminal** (for `RunStyle::VisibleTerminalOnly`, e.g. Freebuff):
  `open_in_terminal(&spec, &worktree, &human, emergency_stopped)`.
- **Add agent**: start from `presets::all()`; the owner reviews and saves via
  `ExtAgentStore::save_spec` (validated). Show `sandbox_notes`,
  `auth.terms_source`, and, when needed, checkboxes for
  `api_key_exposure_acknowledged` (text: `API_KEY_EXPOSURE_WARNING`),
  `custom_cli_acknowledged` (`CUSTOM_CLI_WARNING`) and
  `concurrency_warning_acknowledged` (for more than one run per subscription).
- The API key field writes to the secret store under `auth.key.secret_ref`;
  the key is never shown again.

## aai-workforce (preparing a run)

1. Create or reuse the employee's worktree as today (company worktree folder),
   then `Worktree::open(path, &company_git.worktree_root(company)?)`.
2. Build `RunRequest { context: LaunchContext { company, employee,
   launch_ref: run_or_task_id, repository: repo_id }, spec_id, worktree,
   prompt, model, base_ref: Some("origin/dev"), cancel }`. The prompt is the
   whole task: objective, acceptance checks, constraints. `base_ref` is the
   branch the PR targets (the owner's default flow is a worktree of `dev`
   with PRs back to `dev`).
3. `runner.run(req).await` returns:
   - `NeedsApproval { request }`: park the task as waiting for approval and
     retry with the same `launch_ref` once decided;
   - `Denied { reason }` / `Busy { reason }`: report to the manager; do not
     loop (Busy = the login's concurrency cap);
   - `Finished(report)`: hand `report.change_set` to the normal review gate
     (and the git policy / secret scan before any commit or PR), put
     `report.fenced_summary` (never `final_text` raw) in the employee's
     transcript, show `report.warnings` to the owner, and if
     `report.handover` is set, mark the account "limited until
     `notice.resets_at`" and hand the task over; never retry it on the same
     login and never switch accounts.

## aai-runtime

Add an executor kind for runs: `Internal` (today's engine) or
`External(spec_id)`. An external run maps to:

- status `Working` while `run()` is in flight, `WaitingForApproval` on
  `NeedsApproval`, `Paused` when cancelled by a pause (the CLI has no
  checkpoint; a resumed run starts a new launch with the same task and the
  worktree as it was left), `Completed`/`Failed` from `exit_code` and
  `final_is_error`;
- a `ToolExecution` record "performed by external agent" summarising
  `report.events` (`ToolCall`, `FileChanged`) for the transcript;
- `HandoverReport` with `HandoverReason` for usage limits (`report.handover`).

## Still to do (outside this crate)

- Claude Code `--permission-prompt-tool` served by aai-mcp so the CLI's own
  permission requests go through AmericanAI's approval queue; then add the
  flag to the Claude allowlist.
- Claude Code `apiKeyHelper` (via a settings file passed by AmericanAI) to
  keep the API key out of the CLI's shells; needs a small helper that hands
  the key over once per run.
- DeepSeek through Claude Code in API-key mode (DeepSeek's
  Anthropic-compatible endpoint) needs a non-secret `ANTHROPIC_BASE_URL`
  setting; add it as a fixed, owner-chosen value rather than a pass-through.
- Streaming events to the UI while a run is in progress (the launcher already
  watches stdout line by line for limits).
- aai-backup and diagnostics bundles must exclude vendor credential paths
  (`%USERPROFILE%\.claude`, `~/.gemini`, `~/.vibe`, ...).
