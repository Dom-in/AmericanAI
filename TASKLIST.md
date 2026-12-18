# AmericanAI Tasklist

A task is **Completed** only when its acceptance criteria are met, its code is
committed, and its tests pass. Creating files does not complete a task.
"Completed" here is engine-level unless the Component column includes
`desktop`: see the **Reachable** column for whether a user can use it.

States: Not started, Planned, In progress, Blocked, In review, Testing,
Completed, Deferred.

Priorities: P0 (blocks the core promise), P1 (needed for a usable product),
P2 (important), P3 (later).

Reachable: **App** (usable in the desktop app), **Engine** (committed and
tested, not reachable from the app), **-** (not built).

Last reviewed 2026-12-18 against commit `4a1bffd` and the working tree. Test
evidence is the named test file; the test run of that date is recorded at the
end of this file.

## Phase 1: Foundation

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| F-01 | Cargo workspace and crate layout | P0 | - | repo | Blocked | - | Workspace builds from a clean checkout; domain crates independent | A clean checkout of `HEAD` does not load: nine members have only `Cargo.toml` committed (see Z-05) |
| F-02 | Typed ids, errors, event bus | P0 | F-01 | aai-core | Completed | App | UUIDv7 ids distinct per entity; bus never blocks publishers | Unit tests in `aai-core` |
| F-03 | Risk levels and approval policy | P0 | F-02 | aai-core | Completed | Engine | Critical always needs approval; emergency stop denies all | `policy::tests` in `crates/aai-core/src/policy.rs` |
| F-04 | SQLite storage and migrations | P0 | F-01 | aai-storage | Completed | App | Fresh and existing databases migrate; foreign keys enforced | `aai-storage` unit tests |
| F-05 | Durable event log and settings | P0 | F-04 | aai-storage | Completed | App | Events persist newest-first; settings upsert | `events`, `settings` unit tests. The persister in `aai-app` is lossy (see SECURITY.md rule 8) |
| F-06 | AppCore composition root, emergency stop | P0 | F-05 | aai-app | Completed | App | Stop persists across restart and is logged | `aai-app` unit tests. Stop covers chat turns only in committed code (SECURITY.md rule 6) |
| F-07 | Always-on-top build progress monitor | P2 | - | tools | Completed | - | Window stays on top; refreshes plan and live code activity every minute | Manual: process verified running |
| F-08 | Agent stack composed in `AppCore` (org, tasks, router, runtime, tools, dispatcher, notifications, one emergency-stop flag) | P0 | A-16, T-01 | aai-app | In progress | - | One `AppCore` builds everything; stop reaches chat, runs and tools | Uncommitted `crates/aai-app/src/lib.rs`, `work.rs`, `views.rs` |

## Phase 2: Provider infrastructure

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| G-01 | Provider-neutral request and response types | P0 | F-02 | aai-gateway | Completed | App | Text, images, tool calls, tool results, streaming events | `types::tests` |
| G-02 | OpenAI-compatible adapter | P0 | G-01 | aai-gateway | Completed | App | Chat, streaming, fragmented tool calls, model metadata | Unit tests + `crates/aai-gateway/tests/contract.rs` |
| G-03 | Anthropic Messages adapter | P0 | G-01 | aai-gateway | Completed | App | Tool use, streaming, turn merging | Unit tests + `contract.rs` (`anthropic_discovery_and_tool_use`) |
| G-04 | Ollama adapter | P1 | G-02 | aai-gateway | Completed | App | Native discovery with size, capabilities, context length | Unit test; no live test against a real Ollama |
| G-05 | Deterministic mock provider | P0 | G-01 | aai-gateway | Completed | App | Scripted and echo responses; records requests | `mock::tests` |
| G-06 | Provider catalogue (20 kinds) | P0 | G-02 | aai-gateway | Completed | App | Each kind has protocol, URL, auth, notes on API vs subscription | `catalog::tests` |
| G-07 | Multiple accounts, keys in Credential Manager | P0 | F-04 | aai-gateway | Completed | App | Secrets never in database or serialised account | `secrets_never_reach_the_database_and_are_removed_with_the_account` (in-memory store; real keyring untested) |
| G-08 | Live model registry, overrides, manual models | P0 | G-07 | aai-gateway | Completed | App | Rediscovery keeps overrides; vanished models marked unavailable | `rediscovery_marks_vanished_models_unavailable_and_keeps_overrides` |
| G-09 | Usage and cost recording | P0 | G-07 | aai-gateway | Completed | App | Cost only from known pricing; unknown counted separately | `openai_compatible_discovery_chat_and_cost` |
| G-10 | Failure classification, health, cooldowns | P0 | G-07 | aai-gateway | Completed | App | Rate limit, quota, auth, outage each handled distinctly | 5 tests in `contract.rs` |
| G-11 | Per-account default model or auto | P1 | G-08 | aai-gateway, desktop | Completed | App | Default must be a known model; auto is the absence of one | `account_default_model_must_be_a_known_model_and_can_return_to_auto` |
| G-12 | OAuth where officially supported | P2 | G-07 | aai-gateway | Not started | - | Only documented provider OAuth flows; tokens refreshed and stored in Credential Manager | Mock OAuth server test |
| G-13 | Free-model discovery view | P2 | G-08 | aai-gateway, desktop | Not started | - | Distinguishes open-weight, free API tier, promotional credit, paid; shows last verified date | Unit test on classification |
| G-14 | Embeddings, image and audio endpoints | P2 | G-01 | aai-gateway | Not started | - | Neutral embedding API; capability metadata gates use | Contract tests |
| G-15 | Local model manager (pull, remove, running) | P2 | G-04 | aai-gateway, desktop | In progress | - | Pull and delete go through approval; shows memory use | `OllamaClient::pull` and `running` exist in `providers/ollama.rs`; no approval, no screen, no test found |

## Phase 3: Model routing

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| R-01 | Candidate filtering and scoring with explanations | P0 | G-08 | aai-router | Completed | Engine | No hardcoded model rankings; each choice has a score breakdown | `crates/aai-router/tests/routing.rs` |
| R-02 | Fallback execution with backoff and limits | P0 | R-01, G-10 | aai-router | Completed | Engine | Transient retried; account-level failure skips the account; fatal stops | `crates/aai-router/tests/fallback.rs` |
| R-03 | Context fitting for smaller windows | P0 | R-01 | aai-router | Completed | Engine | Instructions kept; tool pairs never split | Router unit tests |
| R-04 | Measured performance per model and task kind | P1 | R-02 | aai-router | Completed | Engine | Stats affect ranking only past a sample threshold | Router unit tests. Nothing outside tests calls `record_task_outcome` in committed code |
| R-05 | Routing policies (local only, cheapest, best, balanced) | P1 | R-01 | aai-router | Completed | Engine | Policies persist; attachable to employee, department, task kind | `routing.rs` |
| R-06 | User-defined fallback order | P0 | R-01 | aai-router, desktop | In progress | Engine | Owner sets an ordered chain across providers; router honours it | Engine done: `the_owners_fallback_order_is_honoured_over_account_priority`, `the_owners_default_fallback_order_applies_when_an_employee_has_none` in `crates/aai-workforce/tests/failover.rs`. Editor screen (U-16) not built |
| R-07 | Use account default model in routing | P1 | G-11, R-01 | aai-router | Completed | Engine | A default model is preferred on its account; auto scores all | Router test |
| R-08 | Automatic recovery when an account returns | P0 | R-02 | aai-workforce, aai-app | In progress | Engine | Waiting runs resume when a cooldown ends | Engine: `work_waits_when_every_account_is_limited_and_resumes_when_one_recovers` (`failover.rs`). App side (`resume_waiting_if_resources_changed`, `spawn_resource_watch` in `aai-app/src/work.rs`) uncommitted |
| R-09 | Desktop chat fails over through the router | P0 | R-02 | aai-app | In progress | - | A chat turn whose account is limited is served by the next account, and the reply says which one served it | Uncommitted change in `crates/aai-app/src/chat.rs`; committed chat calls the gateway on one account |

## Phase 4: Agent runtime

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| A-01 | Persistent runs and transcript checkpoints | P0 | F-04, G-01 | aai-runtime | Completed | Engine | State saved after every step in neutral format | `crates/aai-runtime/tests/switching.rs` |
| A-02 | Structured progress notes (`record_progress`) | P0 | A-01 | aai-runtime | Completed | Engine | Notes survive trimming and switches | `usage_limit_moves_work_to_another_provider_with_state_intact` |
| A-03 | Handover protocol | P0 | A-02 | aai-runtime | Completed | Engine | Report persisted before replacement is chosen; all spec fields present | Same test (event order) |
| A-04 | Model switching on limit, outage, incompatibility | P0 | A-03 | aai-runtime | Completed | Engine | Same-provider and cross-provider; no switch while healthy | 6 tests in `switching.rs` |
| A-05 | Idempotent tool execution records | P0 | A-01 | aai-runtime | Completed | Engine | Finished calls never rerun; uncertain writes never rerun blindly | `a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered` |
| A-06 | Crash recovery | P0 | A-05 | aai-runtime | Completed | Engine | Interrupted runs reconciled at startup and resumed safely | `restart_recovers_an_interrupted_agent_without_repeating_a_write`, `recovery_ignores_runs_that_were_not_mid_execution`. Not called at app start-up in committed code |
| A-07 | Context reconstruction and fitting | P0 | A-02 | aai-runtime | Completed | Engine | Fits the current model's window; instruction always kept | `context::tests`, `replacement_with_a_smaller_context_window_gets_a_fitted_context` |
| A-08 | Agent status model (16 states) | P0 | A-01 | aai-runtime | Completed | Engine | Status changes publish events | `switching.rs` event assertions |
| A-09 | Pause, step limit, single-executor guard | P0 | A-01 | aai-runtime | Completed | Engine | Pause between steps; runaway stopped; no double execution | `pause_takes_effect_between_steps_and_resume_continues`, `runaway_loops_are_stopped_by_the_step_limit`, `a_run_cannot_be_executed_twice_at_once` |
| A-10 | Wait for resources and resume | P0 | A-04 | aai-runtime | Completed | Engine | No busy loop; resumes from checkpoint | `waits_when_no_compatible_model_exists_then_resumes_when_one_returns` |
| A-11 | Router adapter implementing `ModelClient` | P0 | R-02, A-04 | aai-workforce | Completed | Engine | Runtime drives real router and gateway | `crates/aai-workforce/tests/failover.rs` (10 tests, scripted providers) |
| A-12 | Tool registry adapter implementing `ToolExecutor` | P0 | T-01, A-05 | aai-workforce | Completed | Engine | Permissions and approvals enforced on agent tool calls | `crates/aai-workforce/tests/tools.rs` |
| A-13 | Persistent activation queue and worker pool | P0 | A-11 | aai-workforce, aai-app | In progress | - | Concurrency limits; restart resumes queue; one executor per task | Uncommitted `crates/aai-workforce/src/worker.rs`, `tests/worker.rs` (4 tests). Not used by `AppCore` |
| A-14 | Manager notifications on handover | P1 | A-03, C-01 | aai-app | Planned | - | Manager receives a handover notice in their inbox | Integration test |
| A-15 | Task comments and memory in agent context | P1 | A-07, C-01, M-01 | aai-app | Planned | - | Replacement model sees task discussion and relevant memory | Integration test |
| A-16 | Dispatcher: task to agent run to task status | P0 | A-11, W-03 | aai-workforce | Completed | Engine | One unfinished run per task; criteria send work to review, not completion; waiting and blocked runs reflected on the task | `crates/aai-workforce/tests/dispatch.rs` (5) |

## Phase 5: AI companies

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| O-01 | Companies, departments, employees | P0 | F-04 | aai-org | Completed | Engine | Validated hierarchy; one CEO; no management cycles | `crates/aai-org/tests/org_service.rs` |
| O-02 | Employment states and transitions | P0 | O-01 | aai-org | Completed | Engine | Explicit transition table; retire reassigns reports | `org_service.rs` |
| O-03 | Company templates | P1 | O-01 | aai-org | Completed | Engine | Software Studio, Game Studio, Research Lab, Solo Founder | `crates/aai-org/tests/templates.rs` |
| O-04 | Recruitment engine | P0 | O-01 | aai-org | Completed | Engine | Reuses existing staff; enforces limits and authority; no self-granted permissions | `crates/aai-org/tests/recruitment.rs` |
| O-05 | Autonomy presets per employee | P1 | O-01, T-01 | aai-org, aai-tools | Planned | - | Workspace only, Ask first, Full access; default Ask first | Unit tests |
| O-06 | Model permissions per agent and department | P1 | O-01, R-05 | aai-workforce | In progress | Engine | Owner restricts which providers and models each may use | Per employee done: `only_listed_restricts_an_agent_to_its_permitted_models` (`failover.rs`), `an_employees_stored_model_policy_reaches_the_router` (`company.rs`). Per department not built |
| O-07 | Model-assisted role proposals | P2 | O-04, A-11 | aai-app | Not started | - | A manager's model proposes a role; the engine decides | Mock-provider test |
| O-08 | Scheduler picks a skilled employee who then does the task | P0 | W-04, A-16 | aai-workforce | Completed | Engine | Scheduler uses organisation records; the chosen employee's run completes the task | `scheduler_picks_a_skilled_employee_who_then_does_the_task` (`crates/aai-workforce/tests/company.rs`) |

## Phase 6: Work management

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| W-01 | Projects and tasks with state machine | P0 | F-04 | aai-tasks | Completed | Engine | Exhaustive transition table | `crates/aai-tasks/tests/lifecycle.rs`, `structure.rs` |
| W-02 | Dependency graph and readiness | P0 | W-01 | aai-tasks | Completed | Engine | Cycles rejected with path; completion promotes dependents | `structure.rs` (`dependency_cycles_are_rejected_with_a_readable_path`) |
| W-03 | Evidence-gated completion | P0 | W-01 | aai-tasks | Completed | Engine | Cannot complete without passing evidence per criterion | `lifecycle.rs` |
| W-04 | Scheduler | P0 | W-02 | aai-tasks | Completed | Engine | Skill and capacity aware; no duplicate assignment | `lifecycle.rs`; `company.rs` in `aai-workforce` |
| W-05 | Progress from real task state | P0 | W-01 | aai-tasks | Completed | Engine | No tasks means no percentage; basis stated | `reporting.rs`, `structure.rs` (`project_completion_is_computed_not_claimed`) |
| W-06 | Extra statuses and custom statuses | P1 | W-01 | aai-tasks | Completed | Engine | Statuses map onto the core state machine | `custom_columns_map_onto_core_statuses`, `phases_belong_to_work_in_progress` (`board_claims.rs`) |
| W-07 | Task timeline from system events | P0 | W-01, F-05 | aai-tasks | Completed | Engine | Per-task chronological history built only from recorded events | `the_timeline_is_assembled_from_real_records_only` (`planning.rs`) |
| W-08 | Task comments and discussion | P0 | C-01 | aai-comms | Completed | Engine | Persistent; readable by a replacement model | `crates/aai-comms/tests/it/discussion.rs`. Not yet fed to runs (A-15) |
| W-09 | Time tracking: start date, actual time spent | P1 | W-01 | aai-tasks | Completed | Engine | Derived from recorded status intervals, not estimates | `time_is_accounted_from_status_intervals_across_pause_and_resume`, `time_before_tracking_existed_is_not_invented` (`history_time.rs`) |
| W-10 | Milestones and development phases | P1 | W-01 | aai-tasks | Completed | Engine | Tasks grouped into milestones; roadmap persists | `planning.rs` (milestone and roadmap tests) |
| W-11 | Authorised dependency override | P2 | W-02, O-01 | aai-tasks | Completed | Engine | Only a manager with authority may override; audited | `overriding_a_dependency_requires_authority_and_is_audited`, `a_failing_authority_lookup_is_an_error_not_an_approval` |
| W-12 | Task proposals by agents under approval rules | P1 | W-01, T-02 | aai-app | Planned | - | Proposed tasks wait for approval per policy | Integration test |
| W-13 | Links to commits and pull requests | P1 | W-01, D-05 | aai-app | In progress | Engine (task side) | Traceability from request to release | Task links stored: `links_and_completion_reports_are_stored_with_the_task`; git side `git_trace` in `aai-git`. Not joined |
| W-14 | Board moves, ordering and atomic claims | P0 | W-01 | aai-tasks | Completed | Engine | Moves go through the state machine; never interrupt active work silently; one winner per claim | `board_claims.rs` |
| W-15 | Project pause and resume | P1 | W-01 | aai-tasks | Completed | Engine | Pausing holds work in motion; never lifted automatically; resume restores | `history_time.rs` (pause tests) |
| W-16 | Search, filters, saved views, dashboards, period reports | P1 | W-01 | aai-tasks | Completed | Engine | FTS5 search survives hostile input; views persist; reports counted from status history | `planning.rs`, `reporting.rs` |

## Phase 7: Workforce control centre (desktop)

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| U-01 | App shell, design system, command palette, stop control | P0 | F-06 | desktop | In progress | App | Real data only; light and dark themes; keyboard accessible | `pnpm typecheck`, `pnpm test`, `pnpm lint:tokens`. Launch not verified in this review |
| U-02 | AI Accounts, Models, Local AI, Workspace chat, Analytics, Activity, Settings | P0 | G-07..G-10 | desktop | In progress | App | Fully functional against the gateway | As U-01; `src-tauri` `cargo test`. Committed in `738a415` |
| U-03 | Overview tab | P0 | U-01, W-05, A-08 | desktop | Planned | - | Answers: what needs doing, who is on it, what is blocked | UI tests. Read models in progress in `aai-app/src/views.rs` |
| U-04 | Task Board (Kanban and list) | P0 | W-14 | desktop | Planned | - | Drag updates state through the state machine; never interrupts an active operation silently | UI tests. Engine side done (W-14) |
| U-05 | Tasklist and roadmap view | P1 | W-10 | desktop | Planned | - | Milestones and phases; persistent | UI tests |
| U-06 | Agents tab and agent profile | P0 | O-01, A-08 | desktop | Planned | - | Current model, task, status, workload, handovers, history | UI tests |
| U-07 | Departments tab | P1 | O-01, W-05 | desktop | Planned | - | Workload, manager, progress per department | UI tests |
| U-08 | Projects tab and project dashboard | P0 | W-05 | desktop | Planned | - | Counts, progress, risks, milestones from real state | UI tests. Engine: `the_project_dashboard_bundles_one_consistent_read` |
| U-09 | Reviews tab | P1 | W-03, T-02 | desktop | Planned | - | Approvals, reviews and test results awaiting a decision | UI tests. Backend (`review_complete`, `approve_tool_call`) in progress in `aai-app/src/work.rs` |
| U-10 | Reports tab | P2 | W-05, G-09 | desktop | Planned | - | Completed work, failures, productivity from records | UI tests |
| U-11 | AI Resources tab | P0 | G-09, G-10, R-02 | desktop | Planned | - | Health, limits, usage, switches; provider-reported vs estimated clearly marked | UI tests |
| U-12 | Company and org chart screens | P0 | O-01 | desktop | Planned | - | Create company from template; view and edit hierarchy | UI tests |
| U-13 | Human controls: pause, resume, stop, reassign, approve | P0 | A-09, O-01 | desktop, aai-app | In progress | - | Agent, department, project and company scope | Backend in progress in `aai-app/src/work.rs`; no desktop commands |
| U-14 | Notifications centre and preferences | P1 | C-02 | desktop | Planned | - | Configurable per kind; quiet hours | UI tests |
| U-15 | Global search and saved views | P2 | W-16, C-01, M-01 | desktop, aai-app | Planned | - | Tasks, projects, agents, activity, comments | Integration test. Task search and saved views exist in the engine (W-16) |
| U-16 | Fallback order editor | P0 | R-06 | desktop | Planned | - | Ordered chain across providers, per company and per agent | UI tests |
| U-17 | Desktop phase list matches ROADMAP.md | P2 | - | desktop | Not started | - | `ROADMAP` in `apps/desktop/src/app/nav.ts` uses the same phases as ROADMAP.md | Review |

## Phase 8: Tools and development

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| T-01 | Tool registry, permissions, risk levels | P0 | F-03 | aai-tools | Completed | Engine | Permission checked in code before any execution | `crates/aai-tools/tests/gatekeeper.rs` |
| T-02 | Approval requests | P0 | T-01 | aai-tools | Completed | Engine | Approved runs exactly once; rejected never runs | `approval_flow_pending_then_approved_runs_exactly_once`, `concurrent_use_of_one_approval_runs_it_once` |
| T-03 | Workspace sandbox (path check) | P0 | T-01 | aai-tools | Completed | Engine | Every path-escape variant rejected | `crates/aai-tools/tests/fs_tools.rs`, `workspace` unit tests. A path check, not an OS sandbox |
| T-04 | File, shell, HTTP, toolchain tools | P0 | T-03 | aai-tools | Completed | Engine | Timeouts kill the process tree; secrets scrubbed from environment; SSRF blocked | `fs_tools.rs`; unit tests in `src/builtin/shell.rs`, `http.rs` |
| T-05 | Approve a held tool call and resume the run | P0 | T-02, A-12 | aai-app, desktop | In progress | - | Owner approves or rejects; an approved call runs once and the run continues | Uncommitted `approve_tool_call` / `reject_tool_call` in `crates/aai-app/src/work.rs`; no screen |
| T-06 | MCP client | P1 | T-01 | aai-mcp | In progress | - | External tool servers run under AmericanAI's permission rules; new tools start disabled | Uncommitted `crates/aai-mcp/tests/` |
| T-07 | Agent toolkit over git, web, memory, tasks, messaging | P1 | T-01 | aai-toolkit | In progress | - | Each service exposed as gated tools | Crate registered; `lib.rs` is a stub |
| D-01 | Local Git wrapper and worktrees | P0 | F-04 | aai-git | Completed | Engine | Parallel agents on isolated worktrees; overlap detected | `crates/aai-git/tests/local_git.rs`, `worktrees.rs` (temporary repos) |
| D-02 | Repository policy engine | P0 | D-01 | aai-git | Completed | Engine | Blocked paths, keywords with exclusions, secret detection | Unit tests in `src/policy/` (`evaluate.rs`, `patterns.rs`, `secrets.rs`); `commits_are_refused_when_the_policy_forbids_them` (`tests/service.rs`) |
| D-03 | GitHub provider | P0 | D-01 | aai-git | Completed | Engine | Issues, pull requests, checks; rate limits handled | `crates/aai-git/tests/github_provider.rs` (loopback stand-in; never against github.com) |
| D-04 | Pull request modes and merge readiness | P0 | D-03, D-02 | aai-git | Completed | Engine | Never merges failed or unreviewed work | `auto_merge_never_merges_failing_unreviewed_or_unconfigured_work` (`tests/service.rs`); `src/pr/readiness.rs` unit tests |
| D-05 | Traceability records | P1 | D-03 | aai-git | Completed | Engine | Task to branch to commit to PR to release | Trace assertions in `tests/service.rs` |
| D-06 | Issue watcher | P0 | D-03 | aai-git | Completed | Engine | Exactly-once claims; caps; issue text treated as untrusted | `crates/aai-git/tests/watcher.rs` |
| D-07 | Issue to task to fix PR pipeline | P0 | D-06, A-13, W-01 | aai-app | Planned | - | A watched issue becomes a task, an agent fixes it, a PR opens under policy; stops after two failed attempts | End-to-end test with fake GitHub and mock model |
| D-08 | Development workflow roles (architect, review, QA, release) | P1 | D-07 | aai-app | Not started | - | Work passes review and QA before release | Integration test |

## Phase 9: Memory and communication

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| M-01 | Six-level memory with provenance | P0 | F-04 | aai-memory | Completed | Engine | Scope isolation; sources preserved | `crates/aai-memory/tests/it/lifecycle.rs` |
| M-02 | Keyword and vector search, hybrid ranking | P0 | M-01 | aai-memory | Completed | Engine | Score breakdown per result | `tests/it/search.rs` |
| M-03 | Deduplication, consolidation, expiry | P1 | M-01 | aai-memory | Completed | Engine | No duplicate memories; secrets rejected | `tests/it/dedupe.rs`, `maintenance.rs` |
| M-04 | Context assembly within a token budget | P0 | M-02 | aai-memory | Completed | Engine | Never exceeds budget; cites sources | `tests/it/context.rs` |
| C-01 | Channels, messages, task discussions, inbox | P0 | F-04 | aai-comms | Completed | Engine | Structured work messages; membership enforced | `crates/aai-comms/tests/it/` (`channels.rs`, `messages.rs`, `discussion.rs`, `inbox.rs`, `guard.rs`) |
| C-02 | Notifications and preferences | P1 | C-01 | aai-comms | Completed | Engine | Mapping from system events; dedupe; quiet hours | `tests/it/notifications.rs`, `mapping.rs` |
| C-03 | Model-written memory extraction and summaries | P2 | M-01, C-01, A-11 | aai-app | Not started | - | Uses a routed model through the summariser traits | Mock-provider test |

## Phase 10 and later

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| P-01 | CEO planning loop: objective to project and tasks | P0 | A-13, W-01, O-04 | aai-planner | In progress | - | Objective produces a project, task graph, assignments and acceptance criteria | Crate registered; `lib.rs` a stub; migration `0022` uncommitted |
| P-02 | Manager delegation and review | P0 | P-01 | aai-app | Not started | - | Managers assign, review and escalate | Integration test |
| P-03 | Scheduled routines and event triggers | P1 | A-13 | aai-automation | In progress | - | Time and event triggers; silent "nothing to report" | Uncommitted `crates/aai-automation/tests/` |
| P-04 | Visual workflow editor | P2 | P-03 | desktop | Not started | - | Triggers, actions, conditions, history | UI tests |
| B-01 | Bridge service, pairing, remote tasks and models | P1 | A-13 | aai-bridge | In progress | - | Mutual authentication; leases prevent duplicate execution | Uncommitted `crates/aai-bridge/tests/`; no listener in the app |
| X-01 | Windows application automation for real testing | P1 | T-01 | aai-wintest | Completed | Engine | Launch, interact, capture evidence | `crates/aai-wintest/tests/fixture_e2e.rs` (12, against its own fixture app) |
| X-02 | Web research with guarded fetching and citations | P1 | T-01 | aai-browser | Completed | Engine | SSRF and robots checks; sources citable; content untrusted | `crates/aai-browser/tests/fetch_policy.rs`, `fetch_limits.rs`, `research.rs` |
| L-01 | Outcome-measured improvement and skill creation | P2 | R-04, M-01 | aai-app | Not started | - | Changes versioned, reversible, approved | Integration test |
| K-01 | Marketplace packages and templates | P3 | O-03, T-01 | aai-skills | Not started | - | Scanned, versioned, permissioned | Unit tests |
| K-02 | Skill packages: parse, scan, review, approve, assign | P2 | T-01 | aai-skills | In progress | - | Hidden from agents until approved; approval bound to a content hash | Uncommitted `crates/aai-skills/tests/` |
| Y-01 | Reports computed from recorded data | P2 | G-09, W-05 | aai-analytics | In progress | - | Anything unrecorded is reported as unknown | Uncommitted `crates/aai-analytics/tests/` |
| S-01 | Local users, roles, app lock, authorisation | P1 | F-06 | aai-security | In progress | - | One authorisation table; optional lock | Uncommitted unit tests in `crates/aai-security/src/tests/` |
| Z-01 | Installer, auto-update, backup and restore, migration | P1 | U-01 | desktop | In progress | - | Signed installer; restore verified | Unsigned NSIS bundle configured; no updater; see `docs/development/RELEASE.md` |
| Z-02 | Documentation set (guides, per-subsystem architecture) | P2 | - | docs | In progress | - | Each subsystem documented as built | `docs/architecture/INDEX.md`. Several `docs/` files predate commits `54c0609`..`4a1bffd` |
| Z-03 | Backup, restore and export | P1 | F-04 | aai-backup | In progress | - | Archives verified; restore round-trips | Uncommitted `crates/aai-backup/tests/` |
| Z-04 | Pinned toolchain and one-command check | P2 | - | repo | Completed | - | One command runs fmt, clippy, tests and desktop checks with an honest exit code | `rust-toolchain.toml`, `scripts/check.ps1` (run recorded below) |
| Z-05 | `HEAD` builds from a clean checkout | P0 | F-01 | repo | Blocked | - | `git clone` then `cargo test --workspace` works | Nine members (`aai-bridge`, `aai-mcp`, `aai-skills`, `aai-automation`, `aai-analytics`, `aai-security`, `aai-backup`, `aai-planner`, `aai-toolkit`) have only `Cargo.toml` at `4a1bffd`; `cargo metadata` on an export of `HEAD` fails |

## Known issues and risks

- A clean checkout of `HEAD` (which `main` on GitHub tracks) does not build
  (Z-05).
- The desktop app has no failover: committed chat uses one account (R-09).
- The emergency stop in committed code stops chat turns only (SECURITY.md
  rule 6).
- `keyring` pinned to 3.6; version 4 restructures the crate.
- Ollama, LM Studio, GitHub and real provider APIs are covered by wire-format
  and stand-in tests, not by live tests against real services.
- Migration `0015_tasks_ext` adds an index to `events`, a table owned by
  `aai-storage` (see `docs/architecture/STORAGE.md`).

## Test run, 2026-12-18

`scripts/check.ps1 -Quick -TargetDir target/agent-docs` on the working tree
(committed code plus uncommitted crates):

| Step | Result | Detail |
|------|--------|--------|
| `cargo fmt --check` | FAIL | 1,305 diff hunks: `aai-backup` 609, `aai-app` 238, `aai-gateway` 164, `aai-runtime` 149, `aai-workforce` 127, `aai-storage` 11, `aai-core` 5, `aai-security` 2. Committed crates fail too: there is no `rustfmt.toml` and the code uses lines wider than rustfmt's default of 100. A later `cargo fmt --check -l` also listed `aai-planner` and `aai-toolkit` (crates being written) |
| `cargo clippy` | skipped | `-Quick` |
| `cargo test --workspace` | PASS (669 s) | 102 test binaries and doc-test sets: 1,718 passed, 0 failed, 9 ignored (an MCP interop test needing npx and network, an Argon2 cost measurement, five `aai-wintest` tests that take real focus or input, two doc examples). Includes uncommitted crates. Cargo warned about unused workspace dependencies |
| `pnpm typecheck` | PASS | |
| `pnpm test` | PASS | 4 files, 60 tests |
| `pnpm lint:tokens` | PASS | |

Not run: clippy, `cargo test` in `apps/desktop/src-tauri`, launching the app,
`pnpm tauri build`.
