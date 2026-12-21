# AmericanAI Tasklist

A task is **done** only when its acceptance criteria are met, its code is
committed, and its tests pass. Files existing on disk never make a task done.

States:
- **done**: committed and tested; the commit is named. Usable as described
  in the Reachable column (tooling and repo rows have no app screen).
- **built-not-wired**: the code has its own tests, but nothing in the app
  calls it, so the owner cannot use it. Either committed (Reachable
  **Engine**) or still uncommitted: the Tests column says which. Uncommitted
  ones are counted on the word of `docs/architecture/NEW_CRATES.md` or the
  crate's `WIRING.md`; their tests were not re-run for this review.
- **in progress**: partly built. The missing part is uncommitted work in the
  working tree, or is being written now. The Tests column says what is
  committed and what is not.
- **planned**: no code for the missing part, committed or not.

Priorities: P0 (blocks the core promise), P1 (needed for a usable product),
P2 (important), P3 (later).

Reachable: **App** (usable in the desktop app), **Engine** (committed and
tested, not reachable from the app), **-** (not usable).

Last reviewed 2026-12-18 against commit `5fbd44b` and the working tree on
`E:\AmericanAI`. Almost all new code is still uncommitted, so few rows moved
to done. Test counts marked "round 2" come from the December 2026 build round
(each crate's own `cargo test`, clippy and fmt); rows without them were not
re-run. Reachable **App (uncommitted)** means the screen works in a build of
the working tree but is not committed yet.

## Left to finish v0.1.0

This is the short list. The tables below have the detail.

1. **Commit the working tree** in the batches main is preparing, each with its
   tests, and get CI green on `main` (the last CI runs on `main` failed).
   Run the whole workspace once: `cargo test --workspace`, `cargo test` in
   `apps/desktop/src-tauri`, clippy, `pnpm typecheck`, `pnpm test`.
2. **Connect what is built but not wired.** Runtime hooks first, because
   without them some buttons do nothing:
   - budget gate before every model call (`aai-budget`);
   - standing-approval check in `ToolRegistry::invoke` (`aai-security`
     grants, `grants/WIRING.md`);
   - scoped-pause check in the worker and dispatcher (`aai-org`,
     `PAUSE_WIRING.md`); the pause buttons already show in the app;
   - undo snapshot before file writes, and a run report at run end;
   - router fallback chains (`FALLBACK_WIRING.md`) and token saving in
     request building (`aai-context/WIRING.md`).
   Then the app commands that still answer "not connected yet": repository
   sync (12), project setup (7), missing-tool popup (7), vendor CLI agents
   (8), Telegram (10), desktop notifications (3), CI watch (4), hiring from a
   job profile (5), three staffing commands, two grant commands, and one each
   for checkup fixes, catalogue refresh, connecting a repository, saving a
   run as a skill and accepting a staff proposal.
   Then the screens that are built but have no route: company wizard, model
   catalogue, hire from profile, repositories, provider dashboard (the new
   Agents tab), token usage and Discord presence. Budget, undo, company
   export, checkup, standing approvals and the Today digest have commands but
   no screen.
   Crates not yet in `aai-app` at all: `aai-projectkit`, `aai-ownerlink`,
   `aai-extagent`, `aai-codeindex`, `aai-researchkit`, `aai-notify`,
   `aai-presence`, `aai-context`.
3. **First release.** The update signing key exists, the GitHub secrets
   `TAURI_SIGNING_PRIVATE_KEY` and `_PASSWORD` are set, and `tauri.conf.json`
   has the public key and the endpoint
   `https://github.com/Dom-in/AmericanAI/releases/latest/download/latest.json`
   (the repository is public; that config change is uncommitted). Left: commit
   it, check that `release.yml` builds the update package and `latest.json`
   (`createUpdaterArtifacts` is still `false` in `tauri.conf.json`; the
   release script turns it on with `-UpdaterArtifacts`), tag `v0.1.0`, check
   the draft's files (setup `.exe`, update `.exe` and `.sig`, `latest.json`,
   `SHA256SUMS.txt`), publish it, then install, update and uninstall on a
   clean machine. Code signing is skipped by the owner's choice, so Windows
   will show an "unknown publisher" warning.
4. **Translation review by native speakers** for Polish, Swedish, German,
   Spanish, French, Ukrainian and Portuguese (Brazil). All translations are
   machine-made. Known gaps: German fallback wording (Ausweich/Ersatz),
   Ukrainian and Portuguese first-person gender, the labels in
   `extensions.ts`, and release dates on the Updates screen not following
   the chosen language.
5. **Security leftovers**: the low findings N6 to N14 of the second security
   review are open; the Telegram person-check (N5) is fixed but untested.

## Phase 1: Foundation

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| F-01 | Cargo workspace and crate layout | P0 | - | repo | done | App | Workspace builds from a clean checkout; domain crates independent | Every member has its sources committed since `22741c5` (see Z-05) |
| F-02 | Typed ids, errors, event bus | P0 | F-01 | aai-core | done | App | UUIDv7 ids distinct per entity; bus never blocks publishers | Unit tests in `aai-core` |
| F-03 | Risk levels and approval policy | P0 | F-02 | aai-core | done | App | Critical always needs approval; emergency stop denies all | `policy::tests` in `crates/aai-core/src/policy.rs`. In the app through the tool approvals screen (`ecd50ea`) |
| F-04 | SQLite storage and migrations | P0 | F-01 | aai-storage | done | App | Fresh and existing databases migrate; foreign keys enforced | `aai-storage` unit tests |
| F-05 | Durable event log and settings | P0 | F-04 | aai-storage | done | App | Events persist newest-first; settings upsert | `events`, `settings` unit tests. The event persister in `aai-app` is still best-effort (SECURITY.md rule 8) |
| F-06 | AppCore composition root, emergency stop | P0 | F-05 | aai-app | done | App | Stop persists across restart and is logged | `aai-app` unit tests; since `ecd50ea` one stop covers chat, runs and tools (`emergency_stop_is_one_switch_for_chat_work_runs_and_tools`, `crates/aai-app/tests/work.rs`) |
| F-07 | Always-on-top build progress monitor | P2 | - | tools | done | - | Window stays on top; refreshes plan and live code activity every minute | Manual: process verified running. Source scan fix `7439948` |
| F-08 | Agent stack composed in `AppCore` (org, tasks, router, runtime, tools, dispatcher, notifications, one emergency-stop flag) | P0 | A-16, T-01 | aai-app | done | App | One `AppCore` builds everything; stop reaches chat, runs and tools | `ecd50ea`: `a_company_from_a_template_takes_a_task_and_completes_it`, `emergency_stop_is_one_switch_for_chat_work_runs_and_tools` (`crates/aai-app/tests/work.rs`) |
| F-09 | Database indexes for a busy workforce | P1 | F-04 | aai-storage | done | App | Hot queries never fall back to full scans | `6076b84`: `crates/aai-storage/tests/query_plans.rs` (60 queries), migration `0031` |

## Phase 2: Provider infrastructure

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| G-01 | Provider-neutral request and response types | P0 | F-02 | aai-gateway | done | App | Text, images, tool calls, tool results, streaming events | `types::tests` |
| G-02 | OpenAI-compatible adapter | P0 | G-01 | aai-gateway | done | App | Chat, streaming, fragmented tool calls, model metadata | Unit tests + `crates/aai-gateway/tests/contract.rs` |
| G-03 | Anthropic Messages adapter | P0 | G-01 | aai-gateway | done | App | Tool use, streaming, turn merging | Unit tests + `contract.rs` (`anthropic_discovery_and_tool_use`) |
| G-04 | Ollama adapter | P1 | G-02 | aai-gateway | done | App | Native discovery with size, capabilities, context length | Unit test; no live test against a real Ollama |
| G-05 | Deterministic mock provider | P0 | G-01 | aai-gateway | done | App | Scripted and echo responses; records requests | `mock::tests` |
| G-06 | Provider catalogue (20 kinds) | P0 | G-02 | aai-gateway | done | App | Each kind has protocol, URL, auth, notes on API vs subscription | `catalog::tests` |
| G-07 | Multiple accounts, keys in Credential Manager | P0 | F-04 | aai-gateway | done | App | Secrets never in database or serialised account | `secrets_never_reach_the_database_and_are_removed_with_the_account` (in-memory store; real keyring untested) |
| G-08 | Live model registry, overrides, manual models | P0 | G-07 | aai-gateway | done | App | Rediscovery keeps overrides; vanished models marked unavailable | `rediscovery_marks_vanished_models_unavailable_and_keeps_overrides` |
| G-09 | Usage and cost recording | P0 | G-07 | aai-gateway | done | App | Cost only from known pricing; unknown counted separately | `openai_compatible_discovery_chat_and_cost` |
| G-10 | Failure classification, health, cooldowns | P0 | G-07 | aai-gateway | done | App | Rate limit, quota, auth, outage each handled distinctly | 5 tests in `contract.rs` |
| G-11 | Per-account default model or auto | P1 | G-08 | aai-gateway, desktop | done | App | Default must be a known model; auto is the absence of one | `account_default_model_must_be_a_known_model_and_can_return_to_auto` |
| G-12 | OAuth where officially supported | P2 | G-07 | aai-gateway | planned | - | Only documented provider OAuth flows; tokens refreshed and stored in Credential Manager | Mock OAuth server test |
| G-13 | Free-model discovery view | P2 | G-08 | aai-gateway, desktop | planned | - | Distinguishes open-weight, free API tier, promotional credit, paid; shows last verified date | Unit test on classification |
| G-14 | Embeddings, image and audio endpoints | P2 | G-01 | aai-gateway | planned | - | Neutral embedding API; capability metadata gates use | Contract tests |
| G-15 | Local model manager (pull, remove, running) | P2 | G-04 | aai-gateway, desktop | planned | - | Pull and delete go through approval; shows memory use | Only `OllamaClient::pull` and `running` exist in `providers/ollama.rs`, untested; no approval, no screen, nothing in the working tree |

## Phase 3: Model routing

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| R-01 | Candidate filtering and scoring with explanations | P0 | G-08 | aai-router | done | App | No hardcoded model rankings; each choice has a score breakdown | `crates/aai-router/tests/routing.rs`. Used by chat and runs since `ecd50ea` |
| R-02 | Fallback execution with backoff and limits | P0 | R-01, G-10 | aai-router | done | App | Transient retried; account-level failure skips the account; fatal stops | `crates/aai-router/tests/fallback.rs` |
| R-03 | Context fitting for smaller windows | P0 | R-01 | aai-router | built-not-wired | Engine | Instructions kept; tool pairs never split | Router unit tests |
| R-04 | Measured performance per model and task kind | P1 | R-02 | aai-router | done | App | Stats affect ranking only past a sample threshold | Router unit tests. Reviews and finished runs call `record_task_outcome` since `ecd50ea` (`crates/aai-app/src/reviews.rs`, `work.rs`) |
| R-05 | Routing policies (local only, cheapest, best, balanced) | P1 | R-01 | aai-router | built-not-wired | Engine | Policies persist; attachable to employee, department, task kind | `routing.rs` |
| R-06 | User-defined fallback order | P0 | R-01 | aai-router, desktop | in progress | Engine | Owner sets an ordered chain across providers; router honours it | Engine committed (`7582c89`, `e5239e8`): `the_owners_fallback_order_is_honoured_over_account_priority`, `the_owners_default_fallback_order_applies_when_an_employee_has_none` (`crates/aai-workforce/tests/failover.rs`). Editor (`fallback_order_set` command, U-16) uncommitted |
| R-07 | Use account default model in routing | P1 | G-11, R-01 | aai-router | done | App | A default model is preferred on its account; auto scores all | Router test |
| R-08 | Automatic recovery when an account returns | P0 | R-02 | aai-workforce, aai-app | done | App | Waiting runs resume when a cooldown ends | `work_waits_when_every_account_is_limited_and_resumes_when_one_recovers` (`failover.rs`); app side `ecd50ea`: `a_run_waiting_for_a_model_is_retried_when_an_account_becomes_usable` (`crates/aai-app/tests/work.rs`) |
| R-09 | Desktop chat fails over through the router | P0 | R-02 | aai-app | done | App | A chat turn whose account is limited is served by the next account, and the reply says which one served it | `ecd50ea`: `a_turn_falls_back_to_another_account_when_the_chosen_one_is_out_of_quota`, `an_account_over_its_monthly_limit_is_not_used` (unit tests in `crates/aai-app/src/chat.rs`) |

## Phase 4: Agent runtime

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| A-01 | Persistent runs and transcript checkpoints | P0 | F-04, G-01 | aai-runtime | done | App | State saved after every step in neutral format | `crates/aai-runtime/tests/switching.rs` |
| A-02 | Structured progress notes (`record_progress`) | P0 | A-01 | aai-runtime | done | App | Notes survive trimming and switches | `usage_limit_moves_work_to_another_provider_with_state_intact` |
| A-03 | Handover protocol | P0 | A-02 | aai-runtime | done | App | Report persisted before replacement is chosen; all spec fields present | Same test (event order) |
| A-04 | Model switching on limit, outage, incompatibility | P0 | A-03 | aai-runtime | done | App | Same-provider and cross-provider; no switch while healthy | 6 tests in `switching.rs` |
| A-05 | Idempotent tool execution records | P0 | A-01 | aai-runtime | done | App | Finished calls never rerun; uncertain writes never rerun blindly | `a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered` |
| A-06 | Crash recovery | P0 | A-05 | aai-runtime | done | App | Interrupted runs reconciled at startup and resumed safely | `restart_recovers_an_interrupted_agent_without_repeating_a_write`; called at app start-up since `ecd50ea`: `startup_recovery_resumes_an_interrupted_run` (`crates/aai-app/tests/work.rs`) |
| A-07 | Context reconstruction and fitting | P0 | A-02 | aai-runtime | done | App | Fits the current model's window; instruction always kept | `context::tests`, `replacement_with_a_smaller_context_window_gets_a_fitted_context` |
| A-08 | Agent status model (17 states) | P0 | A-01 | aai-runtime | done | App | Status changes publish events | `switching.rs` event assertions. `WaitingForApproval` added in `d01b822` |
| A-09 | Pause, step limit, single-executor guard | P0 | A-01 | aai-runtime | done | App | Pause between steps; runaway stopped; no double execution | `pause_takes_effect_between_steps_and_resume_continues`, `runaway_loops_are_stopped_by_the_step_limit`, `a_run_cannot_be_executed_twice_at_once` |
| A-10 | Wait for resources and resume | P0 | A-04 | aai-runtime | done | App | No busy loop; resumes from checkpoint | `waits_when_no_compatible_model_exists_then_resumes_when_one_returns` |
| A-11 | Router adapter implementing `ModelClient` | P0 | R-02, A-04 | aai-workforce | done | App | Runtime drives real router and gateway | `crates/aai-workforce/tests/failover.rs` (scripted providers) |
| A-12 | Tool registry adapter implementing `ToolExecutor` | P0 | T-01, A-05 | aai-workforce | done | App | Permissions and approvals enforced on agent tool calls | `crates/aai-workforce/tests/tools.rs` |
| A-13 | Persistent activation queue and worker pool | P0 | A-11 | aai-workforce, aai-app | in progress | Engine | Concurrency limits; restart resumes queue; one executor per task | Engine `Worker` committed in `22741c5`: `crates/aai-workforce/tests/worker.rs` (4 tests). The app runs one task at a time on request (`ecd50ea`); a continuous company work loop (`company_work_start` / `stop`) is uncommitted |
| A-14 | Manager notifications on handover | P1 | A-03, C-01 | aai-app | planned | - | Manager receives a handover notice in their inbox | Handovers reach the owner's notifications (`handovers_are_titled_by_their_reason`, `85b79a7`); nothing sends them to the manager's inbox |
| A-15 | Task comments and memory in agent context | P1 | A-07, C-01, M-01 | aai-app | planned | - | Replacement model sees task discussion and relevant memory | Lessons (`9f2fc77`, see L-01) and granted skills (`f4c1875`) reach runs; the task discussion and scoped memory do not, committed or not |
| A-16 | Dispatcher: task to agent run to task status | P0 | A-11, W-03 | aai-workforce | done | App | One unfinished run per task; criteria send work to review, not completion; waiting and blocked runs reflected on the task | `crates/aai-workforce/tests/dispatch.rs` |

## Phase 5: AI companies

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| O-01 | Companies, departments, employees | P0 | F-04 | aai-org | done | App | Validated hierarchy; one CEO; no management cycles | `crates/aai-org/tests/org_service.rs`. Screens in `ecd50ea` |
| O-02 | Employment states and transitions | P0 | O-01 | aai-org | done | App | Explicit transition table; retire reassigns reports | `org_service.rs` |
| O-03 | Company templates | P1 | O-01 | aai-org | done | App | Software Studio, Game Studio, Research Lab, Solo Founder | `crates/aai-org/tests/templates.rs` |
| O-04 | Recruitment engine | P0 | O-01 | aai-org | built-not-wired | Engine | Reuses existing staff; enforces limits and authority; no self-granted permissions | `crates/aai-org/tests/recruitment.rs` |
| O-05 | Autonomy presets per employee | P1 | O-01, T-01 | aai-org, aai-tools | in progress | - | Workspace only, Ask first, Full access; default Ask first | Company-level `AgentAutonomy` policy committed in `aai-security` (`22741c5`). Per-employee scoping and inheritance (`crates/aai-security/src/grants/`) uncommitted |
| O-06 | Model permissions per agent and department | P1 | O-01, R-05 | aai-workforce | in progress | Engine | Owner restricts which providers and models each may use | Per employee committed: `only_listed_restricts_an_agent_to_its_permitted_models` (`failover.rs`), `an_employees_stored_model_policy_reaches_the_router` (`company.rs`). Per department not started |
| O-07 | Model-assisted role proposals | P2 | O-04, A-11 | aai-app | planned | - | A manager's model proposes a role; the engine decides | Mock-provider test |
| O-08 | Scheduler picks a skilled employee who then does the task | P0 | W-04, A-16 | aai-workforce | built-not-wired | Engine | Scheduler uses organisation records; the chosen employee's run completes the task | `scheduler_picks_a_skilled_employee_who_then_does_the_task` (`crates/aai-workforce/tests/company.rs`) |

## Phase 6: Work management

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| W-01 | Projects and tasks with state machine | P0 | F-04 | aai-tasks | done | App | Exhaustive transition table | `crates/aai-tasks/tests/lifecycle.rs`, `structure.rs`. Ownership checks `a11175d`, `e75a0b5` (`status_authority.rs`) |
| W-02 | Dependency graph and readiness | P0 | W-01 | aai-tasks | done | App | Cycles rejected with path; completion promotes dependents | `structure.rs` (`dependency_cycles_are_rejected_with_a_readable_path`) |
| W-03 | Evidence-gated completion | P0 | W-01 | aai-tasks | done | App | Cannot complete without passing evidence per criterion | `lifecycle.rs`; review screen `ecd50ea` (`reviewed_work_is_completed_only_with_every_criterion_verified_or_sent_back`) |
| W-04 | Scheduler | P0 | W-02 | aai-tasks | built-not-wired | Engine | Skill and capacity aware; no duplicate assignment | `lifecycle.rs`; `company.rs` in `aai-workforce` |
| W-05 | Progress from real task state | P0 | W-01 | aai-tasks | done | App | No tasks means no percentage; basis stated | `reporting.rs`, `structure.rs` (`project_completion_is_computed_not_claimed`) |
| W-06 | Extra statuses and custom statuses | P1 | W-01 | aai-tasks | built-not-wired | Engine | Statuses map onto the core state machine | `custom_columns_map_onto_core_statuses`, `phases_belong_to_work_in_progress` (`board_claims.rs`) |
| W-07 | Task timeline from system events | P0 | W-01, F-05 | aai-tasks | done | App | Per-task chronological history built only from recorded events | `the_timeline_is_assembled_from_real_records_only` (`planning.rs`); origins recorded since `c70d426` |
| W-08 | Task comments and discussion | P0 | C-01 | aai-comms | built-not-wired | Engine | Persistent; readable by a replacement model | `crates/aai-comms/tests/it/discussion.rs`; company boundary `a11175d` (`company.rs`). Not yet fed to runs (A-15) |
| W-09 | Time tracking: start date, actual time spent | P1 | W-01 | aai-tasks | built-not-wired | Engine | Derived from recorded status intervals, not estimates | `time_is_accounted_from_status_intervals_across_pause_and_resume`, `time_before_tracking_existed_is_not_invented` (`history_time.rs`) |
| W-10 | Milestones and development phases | P1 | W-01 | aai-tasks | done | App | Tasks grouped into milestones; roadmap persists | `planning.rs` (milestone and roadmap tests); project screen `d01b822` |
| W-11 | Authorised dependency override | P2 | W-02, O-01 | aai-tasks | built-not-wired | Engine | Only a manager with authority may override; audited | `overriding_a_dependency_requires_authority_and_is_audited`, `a_failing_authority_lookup_is_an_error_not_an_approval` |
| W-12 | Task proposals by agents under approval rules | P1 | W-01, T-02 | aai-toolkit | built-not-wired | Engine | Proposed tasks wait for approval per policy | `22741c5`: `proposals_land_in_the_backlog_pending_review`, `proposals_are_capped_per_run_and_held_under_strict_policies` (`crates/aai-toolkit/tests/tasks.rs`) |
| W-13 | Links to commits and pull requests | P1 | W-01, D-05 | aai-app | planned | Engine (task side) | Traceability from request to release | Task links stored: `links_and_completion_reports_are_stored_with_the_task`; git side `git_trace` in `aai-git`. Joining them not started |
| W-14 | Board moves, ordering and atomic claims | P0 | W-01 | aai-tasks | done | App | Moves go through the state machine; never interrupt active work silently; one winner per claim | `board_claims.rs`; board screen `ecd50ea` (`a_board_move_that_would_interrupt_work_asks_first`) |
| W-15 | Project pause and resume | P1 | W-01 | aai-tasks | done | App | Pausing holds work in motion; never lifted automatically; resume restores | `history_time.rs` (pause tests); project screen `d01b822` |
| W-16 | Search, filters, saved views, dashboards, period reports | P1 | W-01 | aai-tasks | built-not-wired | Engine | FTS5 search survives hostile input; views persist; reports counted from status history | `planning.rs`, `reporting.rs`. Search index migration `0032` and `crates/aai-storage/tests/task_search.rs` uncommitted |

## Phase 7: Workforce control centre (desktop)

Desktop screens are tested through `aai-app` integration tests and the
`apps/desktop/src/lib/*.test.ts` logic tests (`pnpm test`); there are no
component-level UI tests.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| U-01 | App shell, design system, command palette, stop control | P0 | F-06 | desktop | done | App | Real data only; light and dark themes; keyboard accessible | `738a415`: `pnpm typecheck`, `pnpm test` (`palette.test.ts`, `format.test.ts`), `pnpm lint:tokens`. Shell and style changes uncommitted |
| U-02 | AI Accounts, Models, Local AI, Workspace chat, Analytics, Activity, Settings | P0 | G-07..G-10 | desktop | done | App | Fully functional against the gateway | `738a415`: `logic.test.ts`, `src-tauri` `cargo test`, `crates/aai-app/src/chat.rs`, `local.rs` unit tests |
| U-03 | Overview tab | P0 | U-01, W-05, A-08 | desktop | in progress | App (briefing) | Answers: what needs doing, who is on it, what is blocked | Home briefing and status counts committed in `ecd50ea`. The Today panel (`apps/desktop/src/lib/today.ts`, `today.test.ts`) is uncommitted |
| U-04 | Task Board (Kanban and list) | P0 | W-14 | desktop | done | App | Drag updates state through the state machine; never interrupts an active operation silently | `ecd50ea`: `a_board_move_that_would_interrupt_work_asks_first` (`crates/aai-app/tests/work.rs`), `sortTasks` in `work.test.ts` |
| U-05 | Tasklist and roadmap view | P1 | W-10 | desktop | done | App | Milestones and phases; persistent | `d01b822`: Projects screen with milestones; `a_project_lists_its_progress_milestones_and_tasks` (`crates/aai-app/tests/projects.rs`), `projects.test.ts` |
| U-06 | Agents tab and agent profile | P0 | O-01, A-08 | desktop | done | App | Current model, task, status, workload, handovers, history | `ecd50ea`: Agents and run transcript screens, employee profile with handovers (`crates/aai-app/src/views.rs`); `work.test.ts` (status vocabularies) |
| U-07 | Departments tab | P1 | O-01, W-05 | desktop | in progress | App (partial) | Workload, manager, progress per department | `ecd50ea` shows each department's head and headcount. Workload and progress per department not started |
| U-08 | Projects tab and project dashboard | P0 | W-05 | desktop | done | App | Counts, progress, risks, milestones from real state | `d01b822`: `crates/aai-app/tests/projects.rs`, `projects.test.ts` |
| U-09 | Reviews tab | P1 | W-03, T-02 | desktop | done | App | Approvals, reviews and test results awaiting a decision | `ecd50ea`, `d01b822`: `reviewed_work_is_completed_only_with_every_criterion_verified_or_sent_back`, `only_a_signed_in_human_can_review_and_every_review_is_audited` |
| U-10 | Reports tab | P2 | W-05, G-09 | desktop | in progress | App (uncommitted) | Completed work, failures, productivity from records | Uncommitted: `crates/aai-app/src/reports.rs`, `apps/desktop/src/lib/reports.ts`, `reports.test.ts` |
| U-11 | AI Resources tab | P0 | G-09, G-10, R-02 | desktop | in progress | App (uncommitted) | Health, limits, usage, switches; provider-reported vs estimated clearly marked | Uncommitted: `crates/aai-app/src/resources.rs`, `apps/desktop/src/lib/resources.ts`, `resources.test.ts` |
| U-12 | Company and org chart screens | P0 | O-01 | desktop | done | App | Create company from template; view and edit hierarchy | `ecd50ea`: `a_company_from_a_template_takes_a_task_and_completes_it`, `layoutOrgChart` in `work.test.ts` |
| U-13 | Human controls: pause, resume, stop, reassign, approve | P0 | A-09, O-01 | desktop, aai-app | in progress | App (run scope) | Agent, department, project and company scope | Committed: stop and continue a run, approve and reject held calls, project pause (`ecd50ea`, `d01b822`; `an_employee_works_one_task_at_a_time_and_a_run_can_be_stopped_and_continued`). Department and company scope uncommitted (`crates/aai-org/src/pause/`, `company_work_stop`) |
| U-14 | Notifications centre and preferences | P1 | C-02 | desktop | in progress | App (list) | Configurable per kind; quiet hours | Bell, list and mark-read committed in `ecd50ea`. Preferences and quiet hours screen not started |
| U-15 | Global search and saved views | P2 | W-16, C-01, M-01 | desktop, aai-app | in progress | App (uncommitted) | Tasks, projects, agents, activity, comments | Uncommitted: `crates/aai-app/src/search.rs`, `global_search` command, `apps/desktop/src/lib/search.ts`, `search.test.ts` |
| U-16 | Fallback order editor | P0 | R-06 | desktop | in progress | App (uncommitted) | Ordered chain across providers, per company and per agent | Uncommitted `fallback_order_set` command and `routing_preview` on the Resources screen. Still to reconcile with the router's fallback chains (CR-03) and the `fallback-blocks` screen |
| U-17 | Desktop phase list matches ROADMAP.md | P2 | - | desktop | planned | - | `ROADMAP` in `apps/desktop/src/app/nav.ts` uses the same phases as ROADMAP.md | The uncommitted `nav.ts` changes area statuses, not the phase table |

## Phase 8: Tools and development

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| T-01 | Tool registry, permissions, risk levels | P0 | F-03 | aai-tools | done | App | Permission checked in code before any execution | `crates/aai-tools/tests/gatekeeper.rs` |
| T-02 | Approval requests | P0 | T-01 | aai-tools | done | App | Approved runs exactly once; rejected never runs | `approval_flow_pending_then_approved_runs_exactly_once`, `concurrent_use_of_one_approval_runs_it_once` |
| T-03 | Workspace sandbox (path check) | P0 | T-01 | aai-tools | done | App | Every path-escape variant rejected | `crates/aai-tools/tests/fs_tools.rs`, `workspace` unit tests. A path check, not an OS sandbox |
| T-04 | File, shell, HTTP, toolchain tools | P0 | T-03 | aai-tools | done | App | Timeouts kill the process tree; secrets scrubbed from environment; SSRF blocked | `fs_tools.rs`; unit tests in `src/builtin/shell.rs`, `http.rs` |
| T-05 | Approve a held tool call and resume the run | P0 | T-02, A-12 | aai-app, desktop | done | App | Owner approves or rejects; an approved call runs once and the run continues | `ecd50ea`, `d01b822`: `approving_a_held_action_runs_it_exactly_once_and_the_run_continues`, `rejecting_a_held_action_never_runs_it`, `an_employee_cannot_decide_on_a_held_action` (`crates/aai-app/tests/work.rs`) |
| T-06 | MCP client | P1 | T-01 | aai-mcp | built-not-wired | Engine | External tool servers run under AmericanAI's permission rules; new tools start disabled | `22741c5`, `f4c1875`: `crates/aai-mcp/tests/` (`manager.rs`, `stdio_client.rs`, `http.rs`), `crates/aai-workforce/tests/mcp_tools.rs`. MCP Servers screen routed in the working tree, uncommitted |
| T-07 | Agent toolkit over git, web, memory, tasks, messaging | P1 | T-01 | aai-toolkit | done | App | Each service exposed as gated tools | `22741c5`, `9e6f0ee`: `crates/aai-toolkit/tests/`, `crates/aai-workforce/tests/toolkit.rs`; registered by the app (`employees_are_offered_the_workforce_tools_their_grants_cover`) |
| T-08 | Untrusted tool output cannot break out of its fence | P0 | T-04 | aai-tools | done | App | Every spelling of the fence tag is defused in tool output and errors | `6669d05`, `f1b1aaf`: `crates/aai-tools/tests/gatekeeper.rs`, `src/fence.rs` unit tests |
| D-01 | Local Git wrapper and worktrees | P0 | F-04 | aai-git | built-not-wired | Engine | Parallel agents on isolated worktrees; overlap detected | `crates/aai-git/tests/local_git.rs`, `worktrees.rs` (temporary repos); per-company worktrees `9e6f0ee` |
| D-02 | Repository policy engine | P0 | D-01 | aai-git | built-not-wired | Engine | Blocked paths, keywords with exclusions, secret detection | Unit tests in `src/policy/` (`evaluate.rs`, `patterns.rs`, `secrets.rs`); `commits_are_refused_when_the_policy_forbids_them` (`tests/service.rs`) |
| D-03 | GitHub provider | P0 | D-01 | aai-git | built-not-wired | Engine | Issues, pull requests, checks; rate limits handled | `crates/aai-git/tests/github_provider.rs` (loopback stand-in; never against github.com) |
| D-04 | Pull request modes and merge readiness | P0 | D-03, D-02 | aai-git | built-not-wired | Engine | Never merges failed or unreviewed work | `auto_merge_never_merges_failing_unreviewed_or_unconfigured_work` (`tests/service.rs`); `src/pr/readiness.rs` unit tests |
| D-05 | Traceability records | P1 | D-03 | aai-git | built-not-wired | Engine | Task to branch to commit to PR to release | Trace assertions in `tests/service.rs` |
| D-06 | Issue watcher | P0 | D-03 | aai-git | built-not-wired | Engine | Exactly-once claims; caps; issue text treated as untrusted | `crates/aai-git/tests/watcher.rs` |
| D-07 | Issue to task to fix PR pipeline | P0 | D-06, A-13, W-01 | aai-app | planned | - | A watched issue becomes a task, an agent fixes it, a PR opens under policy; stops after two failed attempts | End-to-end test with fake GitHub and mock model |
| D-08 | Development workflow roles (architect, review, QA, release) | P1 | D-07 | aai-app | planned | - | Work passes review and QA before release | Integration test |

## Phase 9: Memory and communication

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| M-01 | Six-level memory with provenance | P0 | F-04 | aai-memory | built-not-wired | Engine | Scope isolation; sources preserved | `crates/aai-memory/tests/it/lifecycle.rs` |
| M-02 | Keyword and vector search, hybrid ranking | P0 | M-01 | aai-memory | built-not-wired | Engine | Score breakdown per result | `tests/it/search.rs` |
| M-03 | Deduplication, consolidation, expiry | P1 | M-01 | aai-memory | built-not-wired | Engine | No duplicate memories; secrets rejected | `tests/it/dedupe.rs`, `maintenance.rs` |
| M-04 | Context assembly within a token budget | P0 | M-02 | aai-memory | built-not-wired | Engine | Never exceeds budget; cites sources | `tests/it/context.rs` |
| C-01 | Channels, messages, task discussions, inbox | P0 | F-04 | aai-comms | done | App | Structured work messages; membership enforced | `crates/aai-comms/tests/it/` (`channels.rs`, `messages.rs`, `discussion.rs`, `inbox.rs`, `guard.rs`, `company.rs`), `crates/aai-app/tests/communication.rs`; mentions `c70d426` |
| C-02 | Notifications and preferences | P1 | C-01 | aai-comms | done | App | Mapping from system events; dedupe; quiet hours | `tests/it/notifications.rs`, `mapping.rs`; readable titles `85b79a7`; bell in the app `ecd50ea` |
| C-03 | Model-written memory extraction and summaries | P2 | M-01, C-01, A-11 | aai-app | planned | - | Uses a routed model through the summariser traits | Mock-provider test |

## Phase 10 and later

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| P-01 | CEO planning loop: objective to project and tasks | P0 | A-13, W-01, O-04 | aai-planner | done | App | Objective produces a project, task graph, assignments and acceptance criteria | Engine `22741c5`: `crates/aai-planner/tests/it/` (migration `0022`); app and screens `d01b822`: `the_ceo_drafts_the_owner_revises_and_approving_creates_the_work` (`crates/aai-app/tests/planning.rs`), `planning.test.ts` |
| P-02 | Manager delegation and review | P0 | P-01 | aai-app | planned | - | Managers assign, review and escalate | Integration test |
| P-03 | Scheduled routines and event triggers | P1 | A-13 | aai-automation | built-not-wired | Engine | Time and event triggers; silent "nothing to report" | Engine `22741c5`: `crates/aai-automation/tests/it/`; real actions `9f2fc77`, `6669d05`: `crates/aai-workforce/tests/automation.rs`. Automations screen routed in the working tree, uncommitted |
| P-04 | Visual workflow editor | P2 | P-03 | desktop | in progress | App (uncommitted) | Triggers, actions, conditions, history | Uncommitted Automations screen (`apps/desktop/src/features/automations/`, `automations.test.ts`, `crates/aai-app/tests/automations.rs`) |
| P-05 | Main assistant: one conversation that delegates to companies and reports back | P0 | P-01, W-01 | aai-assistant | built-not-wired | Engine | Every model choice validated outside the model; delegations become real tasks or plans and are reported once | `80ac2a6`: `crates/aai-assistant/tests/assistant.rs` (migration `0030`). Assistant screen (`crates/aai-app/src/assistant.rs`, `tests/assistant.rs`) routed in the working tree, uncommitted |
| B-01 | Bridge service, pairing, remote tasks and models | P1 | A-13 | aai-bridge | built-not-wired | Engine | Mutual authentication; leases prevent duplicate execution | `22741c5`: `crates/aai-bridge/tests/bridge/` (`pairing.rs`, `leases.rs`, `e2e.rs`). Workforce use (`crates/aai-workforce/src/bridge_*.rs`, `tests/bridge.rs`) uncommitted |
| X-01 | Windows application automation for real testing | P1 | T-01 | aai-wintest | built-not-wired | Engine | Launch, interact, capture evidence | `crates/aai-wintest/tests/fixture_e2e.rs` (against its own fixture app). Employee tools (`wintest_tools.rs`) uncommitted |
| X-02 | Web research with guarded fetching and citations | P1 | T-01 | aai-browser | built-not-wired | Engine | SSRF and robots checks; sources citable; content untrusted | `crates/aai-browser/tests/fetch_policy.rs`, `fetch_limits.rs`, `research.rs` |
| L-01 | Outcome-measured improvement and skill creation | P2 | R-04, M-01 | aai-app | in progress | Engine (lessons) | Changes versioned, reversible, approved | Lessons from reviewed work committed in `9f2fc77`: `crates/aai-workforce/tests/learning.rs`, `crates/aai-memory/tests/it/lessons.rs`. Skill creation uncommitted (see CR-04) |
| K-01 | Marketplace packages and templates | P3 | O-03, T-01 | aai-skills | planned | - | Scanned, versioned, permissioned | Unit tests. Company export/import (CR-09) is not a marketplace |
| K-02 | Skill packages: parse, scan, review, approve, assign | P2 | T-01 | aai-skills | built-not-wired | Engine | Hidden from agents until approved; approval bound to a content hash | `22741c5`: `crates/aai-skills/tests/pipeline.rs`, `disclosure.rs`; granted skills in runs `f4c1875` (`crates/aai-workforce/tests/skills.rs`). Skills screen routed in the working tree, uncommitted |
| Y-01 | Reports computed from recorded data | P2 | G-09, W-05 | aai-analytics | built-not-wired | Engine | Anything unrecorded is reported as unknown | `22741c5`: `crates/aai-analytics/tests/it/` (`empty.rs`, `reports.rs`, `usage.rs`) |
| S-01 | Local users, roles, app lock, authorisation | P1 | F-06 | aai-security | in progress | App (approvals) | One authorisation table; optional lock | `22741c5`, `1ed16bc`, `85b79a7`: `crates/aai-security/src/tests/`. Owner session decides approvals in the app (`ecd50ea`); lock screens (`lock_enable`, `session_lock`) uncommitted |
| Z-01 | Installer, auto-update, backup and restore, migration | P1 | U-01 | desktop | in progress | App (uncommitted) | Signed installer; restore verified | Unsigned NSIS bundle committed. Update key created and GitHub secrets set; public key and endpoint in `tauri.conf.json`, release scripts, updater commands and Settings → Updates uncommitted. No release published yet (see "Left to finish v0.1.0"). Code signing skipped by the owner |
| Z-02 | Documentation set (guides, per-subsystem architecture) | P2 | - | docs | in progress | - | Each subsystem documented as built | `docs/architecture/INDEX.md`; owner's user guide `89e2639`, `804c571`; research `6e6b2c3`. CHANGELOG, TASKLIST, ARCHITECTURE, README, ROADMAP and `RELEASE.md` updates uncommitted |
| Z-03 | Backup, restore and export | P1 | F-04 | aai-backup | in progress | App (uncommitted) | Archives verified; restore round-trips | `22741c5`: `crates/aai-backup/tests/` (`roundtrip.rs`, `restore_safety.rs`, `archive_integrity.rs`). Backups screen routed, uncommitted; signed restore marker (N2) and permission reset on import (N3) uncommitted |
| Z-04 | Pinned toolchain and one-command check | P2 | - | repo | done | - | One command runs fmt, clippy, tests and desktop checks with an honest exit code | `rust-toolchain.toml`, `scripts/check.ps1` (`22741c5`); whole workspace formatted in `cb6d019` |
| Z-05 | `HEAD` builds from a clean checkout | P0 | F-01 | repo | done | - | `git clone` then `cargo test --workspace` works | `22741c5` committed the sources of the nine crates that had only `Cargo.toml`; `cb6d019` reports 1,922 tests passing |

## From competitor research (Dec 2026)

Ideas taken from the study of five similar agent apps (`6e6b2c3`). None of
this is committed or wired to the app yet.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| CR-01 | Budget caps per company and employee | P1 | G-09 | aai-budget, aai-workforce | in progress | Runs | 80% warning, 100% pauses that scope only; checked before every model call | Agent runs are checked before each model call (v0.1.1, `BudgetedModels`, `crates/aai-workforce/tests/budget_gate.rs`); left: run reservations and a budget screen. Migration `0033`. See [PAPERCLIP.md](docs/research/PAPERCLIP.md) (1-3), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (2) |
| CR-02 | Scoped standing approvals ("Allow always") | P1 | T-02 | aai-security (grants) | built-not-wired | - | Bound to tool, arguments, folder and employee; expire; hard-refused actions never granted | Uncommitted `crates/aai-security/src/grants/`, migration `0034`; round 2 `aai-security` 124 tests pass (27 for grants). Not checked in `ToolRegistry::invoke` yet; no screen. See [APPU.md](docs/research/APPU.md) (1, 2), [OPENCLAW.md](docs/research/OPENCLAW.md) (1), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (3, 5), [HERMES.md](docs/research/HERMES.md) (7) |
| CR-03 | Backup models with switch-back to the primary | P1 | R-02 | aai-router | built-not-wired | - | Automatic failover reverts when the primary account recovers | Uncommitted `crates/aai-router/src/fallback/`, migration `0035`. Round 2: router 102 unit + 40 integration tests pass. Wiring in `FALLBACK_WIRING.md`. See [APPU.md](docs/research/APPU.md) (3), [OPENCLAW.md](docs/research/OPENCLAW.md) (2, 3) |
| CR-04 | Skill proposals and curator | P2 | K-02 | aai-skills | in progress | - | Reviewed work can propose a skill the owner approves; unused skills marked stale | Uncommitted `crates/aai-skills/src/proposal/`, `curator/`, migration `0036`. See [HERMES.md](docs/research/HERMES.md) (1, 3), [APPU.md](docs/research/APPU.md) (6) |
| CR-05 | Automation health | P2 | P-03 | aai-automation | built-not-wired | - | Failure streaks flagged; identical errors grouped; cheap pre-check can skip a run | Uncommitted `crates/aai-automation/src/health.rs`, `precheck.rs`, migration `0037`; round 2 `aai-automation` 171 tests pass. Wiring in `HEALTH_WIRING.md`. See [HERMES.md](docs/research/HERMES.md) (5), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (6, 8) |
| CR-06 | Scoped pause (employee, department, company) | P1 | A-09 | aai-org | in progress | - | Separate from the emergency stop; current step finishes; nothing new starts in that scope | Uncommitted `crates/aai-org/src/pause/`, `tests/pause.rs`, migration `0038`; round 2 `aai-org` 124 tests pass. Pause buttons on the company and employee screens record a pause, but the worker does not check it yet (`PAUSE_WIRING.md`), so nothing is held. See [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (1) |
| CR-07 | Check-my-setup scanner | P2 | S-01 | aai-checkup | built-not-wired | - | Findings with ID, severity, explanation and a safe fix | Uncommitted `crates/aai-checkup/`; now listed in the workspace `Cargo.toml` (also uncommitted). See [OPENCLAW.md](docs/research/OPENCLAW.md) (4) |
| CR-08 | Undo an employee's file changes | P1 | T-04 | aai-undo | built-not-wired | - | Snapshot before writes and destructive shell steps; owner can restore | Uncommitted `crates/aai-undo/`, migration `0039`. See [HERMES.md](docs/research/HERMES.md) (4) |
| CR-09 | Company export and import | P2 | O-03 | aai-bundle | built-not-wired | - | Org, roles, skill grants and automations; never secrets or local paths; review before import | Uncommitted `crates/aai-bundle/`. See [PAPERCLIP.md](docs/research/PAPERCLIP.md) (10), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (9) |
| CR-10 | Assistant proposals and delegation reasons | P1 | P-05 | aai-assistant | in progress | - | The assistant proposes work for approval; each delegation says where it went and why | Uncommitted `crates/aai-assistant/src/routing.rs`, `clarify.rs`, migration `0040`. See [APPU.md](docs/research/APPU.md) (5), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (7) |
| CR-11 | Today / needs-attention digest | P1 | U-03 | aai-digest | built-not-wired | - | One list of what is waiting on the owner, from real records | Uncommitted `crates/aai-digest/`. See [APPU.md](docs/research/APPU.md) (4), [PAPERCLIP.md](docs/research/PAPERCLIP.md) (2) |
| CR-12 | Run reports | P2 | A-16 | aai-runreport | built-not-wired | - | Each run ends with a structured summary on its task | Uncommitted `crates/aai-runreport/`. See [HERMES.md](docs/research/HERMES.md) (6), [PAPERCLIP.md](docs/research/PAPERCLIP.md) (9) |
| CR-13 | Quiet-run indicator in the UI | P2 | U-06 | aai-org, desktop | in progress | - | Runs with no progress for N minutes shown amber or red; display only, never cancels | Uncommitted `crates/aai-org/src/quiet.rs`, `tests/wake_quiet.rs`; no screen yet. See [PAPERCLIP.md](docs/research/PAPERCLIP.md) (4) |
| CR-14 | Reviewer-then-approver stages on tasks | P2 | W-03 | aai-tasks | planned | - | Reviewers are never the executor; repeated change requests escalate | See [PAPERCLIP.md](docs/research/PAPERCLIP.md) (6) |
| CR-15 | Task watchdog | P2 | P-02 | aai-org, aai-workforce | in progress | - | Opt-in; a manager wakes when every leaf task has stopped and checks each one | Wake rules uncommitted (`crates/aai-org/src/wake.rs`, `tests/wake_quiet.rs`); worker side not started. See [PAPERCLIP.md](docs/research/PAPERCLIP.md) (5), [OPENMAUSBOT.md](docs/research/OPENMAUSBOT.md) (4) |
| CR-16 | Owner approvals over phone or chat | P3 | T-02, B-01 | aai-ownerlink | in progress | - | Paired by one-time code; only notifications and allow-once or deny | Telegram is the first channel: see OG-07. See [APPU.md](docs/research/APPU.md) (10), [OPENCLAW.md](docs/research/OPENCLAW.md) (6), [HERMES.md](docs/research/HERMES.md) (8) |

Numbers in brackets are the rows of each document's recommendations table.

FG rows come from the user-demand study in
[FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (December 2026), in its
ranked order.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| FG-01 | Loop and runaway circuit breaker | P1 | CR-01 | aai-runtime, aai-tasks | planned | - | Repeated identical tool calls (tool, normalised arguments, result) get one corrective note, then the run is parked as needs-attention with a reason; re-delegations per task are capped per company and go to the owner above the cap; thresholds configurable; event and audit entry | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-01) |
| FG-02 | AGENTS.md / CLAUDE.md / `.agents/skills` import, as data | P1 | NC-02 | aai-projectkit, aai-skills | planned | - | Nearest AGENTS.md, CLAUDE.md, GEMINI.md summarised into the brief as data, never owner instructions; repo skills listed as untrusted until reviewed | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-02) |
| FG-03 | Hard guard on destructive commands | P1 | CR-02, CR-08 | aai-security, aai-tools, aai-undo | planned | - | Recursive deletes, `git reset --hard`, `git clean`, force-push, dropping databases or tables and formatting always ask, even under a standing approval; classified by parsing the command line, with evasion tests; `aai-undo` snapshot first where possible | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-03) |
| FG-04 | Rewind chat and files to step N | P2 | CR-08 | aai-undo, aai-runtime, desktop | planned | - | Restores the snapshot and cuts the transcript at the same step; side effects outside the workspace labelled as not undone | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-04) |
| FG-05 | Cost preview and live spend meter | P2 | CR-01 | aai-budget, aai-router, aai-analytics | planned | - | Estimated range with its basis before a task; live spent / cap on the task card and tray | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-05) |
| FG-06 | Review inbox with risk ranking | P2 | CR-11, CR-12 | aai-digest, aai-runreport, desktop | planned | - | Every pending PR, diff and approval in one list, deterministic risk rank, batched comments, stale approval when the diff changes | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-06) |
| FG-07 | Subscription usage meter and wait-for-reset | P2 | OG-06 | aai-extagent | planned | - | Only documented CLI output; tasks parked until the reported reset; "unknown" when there is no signal; never private endpoints or account rotation | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-07) |
| FG-08 | Local-model capability probe | P2 | - | aai-models, aai-staffing | planned | - | Tool calling, JSON, context and speed probed per exact model tag; staffing uses the result | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-08) |
| FG-09 | Model quality canary per position | P2 | CR-03 | aai-staffing, aai-analytics, aai-router | planned | - | Small opt-in, budgeted eval set per position; drop against the model's own baseline suggests the next model; owner approves | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-09) |
| FG-10 | Overlap detection for parallel tasks | P2 | OG-04 | aai-codeindex, aai-tasks, aai-reposync | planned | - | Predicted file overlaps warned or serialised; expiring leases per file or module | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-10) |
| FG-11 | Plan, approve, execute | P2 | CR-10 | aai-planner, aai-assistant | planned | - | Opt-in, threshold-driven; execution checked against the approved plan's tool and folder scope | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-11) |
| FG-12 | Phone steering: add task, note, pause, status | P3 | OG-07 | aai-ownerlink, aai-notify | planned | - | Every change is a proposal the boss carries out; no tool calls from chat | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-12) |
| FG-13 | Per-skill network allowlists and hash-pinned skills | P2 | OG-09 | aai-security, aai-skills | planned | - | Allowlists enforced in the HTTP tool and MCP proxy; re-approval after any skill change | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-13) |
| FG-14 | Owner event hooks | P3 | CR-05 | aai-automation | planned | - | Hooks go through the permission engine, need approval and a scope, and are audited | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-14) |
| FG-15 | Labelled multiple accounts per vendor | P2 | OG-01 | aai-gateway, aai-extagent | planned | - | Named connections signed in through the vendor's app; picked explicitly; never rotated automatically | See [FEATURE_GAPS.md](docs/research/FEATURE_GAPS.md) (FG-15) |

## From the ruflo study (Dec 2026)

Ideas from [RUFLO.md](docs/research/RUFLO.md) (section 4). Nothing is built.
RF-02, RF-03 and RF-06 are proposed for v0.1.1.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| RF-01 | Sequence rules for unattended runs | P1 | T-02 | aai-tools, aai-security | planned | - | Risky call after outside content, credential read then network call, dependency from a URL, write outside the workspace: notify by default, hold destructive ones; no argument values stored | Design note first |
| RF-02 | Spending, network and destructive actions always ask | P1 | CR-02 | aai-security, aai-org | planned | - | Even under "Full access", unless a standing approval names that exact action; check current behaviour first | - |
| RF-03 | MCP configuration scan in Check my setup | P2 | CR-07 | aai-checkup, aai-mcp | planned | - | Static findings per MCP server (shell command, unpinned package, secret in arguments, plain http), each with a safe fix | - |
| RF-04 | Maintenance automation templates | P2 | CR-05 | aai-automation, aai-jobs | planned | - | Untested code, dependency audit, stale docs; each creates a task with evidence, never a direct change | - |
| RF-05 | Compare two runs of a task | P3 | CR-12 | aai-runreport, desktop | planned | - | Model, steps, cost, result and review side by side | - |
| RF-06 | Optional-integration contract | P2 | - | aai-presence, aai-extagent, aai-ownerlink, CI | planned | - | Each reports "unavailable: reason" instead of failing; a CI job builds and tests with them off | - |
| RF-07 | AmericanAI as a local MCP server | P3 | - | new crate | planned | - | Off by default, local only; create a task, read status, list waiting approvals; approving stays in the app | - |
| RF-08 | Employee memory in the company bundle | P3 | CR-09 | aai-bundle, aai-memory | planned | - | Opt-in, reviewed before import, never secrets | - |

## Owner's goals (Dec 2026)

The owner's newer goals. Crate and screen names come from
[NEW_CRATES.md](docs/architecture/NEW_CRATES.md) and
[INTEGRATION_PLAN.md](docs/development/INTEGRATION_PLAN.md); the owner-facing
"available now / coming soon" labels are in
[docs/user/GETTING_STARTED.md](docs/user/GETTING_STARTED.md). Every row below
says "coming soon" there. Nothing in this section is committed yet.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| OG-01 | Connect everything in the Agents tab; the boss and its fallbacks are chosen from it | P0 | G-07, R-06 | aai-gateway (`profiles`), aai-models, aai-extagent, aai-staffing, desktop | in progress | - | One tab lists every connection (API key, vendor app sign-in, local) with health, tests and caps; the company wizard picks the boss and an ordered fallback chain only from those connections | Uncommitted: `aai-gateway::profiles` (dispatcher not yet called by the gateway core), `aai-staffing` (`propose_chain`, `Chain`), screens `provider-dashboard/`, `company-wizard/`, `fallback-blocks/`. Wiring is INTEGRATION_PLAN Batch B (sections 3.2, 3.3) |
| OG-02 | Right model per position | P0 | OG-01, R-05 | aai-staffing, aai-models | built-not-wired | - | Each position (boss, manager, worker, reviewer) gets a model of a suitable tier; ineligible models are refused outside the model; "the boss sets up models and fallbacks" stays within the owner's rules | Uncommitted `crates/aai-staffing/` (tiers, eligibility; migration `0042`) and `crates/aai-models/` (catalogue; migration `0041`), each with its own tests per NEW_CRATES.md. Router filter and boss tool not wired (INTEGRATION_PLAN 2.1, 2.2) |
| OG-03 | Researcher and Reverse Engineer jobs | P1 | O-04, X-02 | aai-jobs, aai-researchkit, aai-retools | in progress | - | Hire from a job profile; Researcher keeps a cited notebook per task; Reverse Engineer does read-only static analysis only with a recorded analysis authorisation | Uncommitted: `aai-jobs` (migration `0043`) and `aai-retools` built with tests; `aai-researchkit` (migration `0048`) still in progress. Hiring commands answer "not connected yet". `aai-jobs` no longer depends on `aai-org` (`check-deps.py`: 0 violations). Screen `hire-from-profile/` built, no route; no results screen |
| OG-04 | Repo keep-up-to-date and work-branch choice for AmericasM's `dev` branch | P1 | D-01, D-03 | aai-reposync, aai-git, desktop | built-not-wired | - | Owner picks the work branch (AmericasM: `dev`); the clone is kept up to date; each change gets its own branch and a PR into `dev`; conflicts become tasks, never forced | Uncommitted `crates/aai-reposync/` (migration `0044`) with tests; screen `repositories/` (`SyncTab`, `BranchesTab`, `WorkBranchPicker`) uncommitted. Wiring is INTEGRATION_PLAN Batch C (2.17) |
| OG-05 | Missing-tool popup | P1 | OG-04 | aai-projectkit, desktop | in progress | - | When a project needs a tool that is not installed (for example `cargo`), the owner sees what is missing and an install step that runs only after approval | Uncommitted `crates/aai-projectkit/` (`prereq`, `install`; migration `0045`), marked in progress in NEW_CRATES.md; screen `prereq-popup/` uncommitted |
| OG-06 | Account sign-in through vendor apps, only where the vendor allows it | P0 | G-07 | aai-extagent, desktop | built-not-wired | - | Claude Code (`claude -p`) and Antigravity (`agy`) run as the vendor's own unmodified CLI, signed in by the owner; AmericanAI never reads, copies or stores vendor tokens; Gemini, Freebuff, DeepSeek and Muse Spark stay API-key only (MUST_SUPPORT.md, PROVIDER_TRACKER.md) | Uncommitted `crates/aai-extagent/` (migration `0049`), now also GitHub Copilot CLI; ignored-file check (N1) fixed. Not in `aai-app`; its 8 commands answer "not connected yet". Replaces G-12 for subscription use |
| OG-07 | Telegram (optional, off by default) | P3 | T-02, CR-02 | aai-ownerlink | in progress | - | Paired by one-time code; notices, allow-once or deny, and the emergency stop from a phone; nothing more | Uncommitted `crates/aai-ownerlink/` (migration `0047`); person-check on pairing (N5) fixed but untested. Not in `aai-app`; its 10 commands answer "not connected yet"; no settings screen |
| OG-08 | Discord presence | P3 | - | aai-presence, desktop | built-not-wired | - | Shows what the owner is working on, with the app logo and a "Try AmericanAI" button linking to the GitHub repo; can be turned off in Settings; nothing private shown | Uncommitted `crates/aai-presence/` (app id `1577250438200434739`, button label, settings under `presence.discord`) with tests; its `WIRING.md` says it is complete on its own. Screen `discord-presence/` (no route) and `docs/integrations/DISCORD_PRESENCE.md` uncommitted. Art assets uploaded to the Discord app by the owner. Not in `aai-app` yet |
| OG-09 | AmericasM Expert skill | P1 | K-02 | aai-skills | in progress | - | A built-in skill that makes an employee read `https://americasm.tech/llms-full.txt` at run time for natives, events and APIs instead of answering from memory; network limited to `americasm.tech` and read-only `github.com` | Uncommitted `crates/aai-skills/builtin/americasm-expert/`, registered with the other built-in skills (15 in total). Round 2: `aai-skills` 129 tests pass; the start-up review block (scanner false positive) is fixed. No per-skill network limit is enforced yet |
| OG-10 | Low token use: `aai-context` crate | P0 | M-04, A-07 | aai-context | built-not-wired | - | Every supported agent, free ones included, gets a smaller context: only what the step needs, summaries instead of full history, measured before and after | Uncommitted `crates/aai-context/` (pure functions: truncation, compaction, schema trimming, cache plans). Round 2: 42 tests, clippy and fmt pass. Not used by runs yet (`WIRING.md`); the top-10 list in `docs/development/TOKEN_AUDIT.md` is still to do |
| OG-11 | Low token use: `TOKEN_SAVING.md` | P1 | - | docs | in progress | - | One page of the rules every agent and model follows to keep token use low | `docs/integrations/TOKEN_SAVING.md` (`2fa22b5`) is per-provider research, and `docs/development/TOKEN_AUDIT.md` (`60287a0`) ranks the savings. A one-page rule set is not written |
| OG-12 | Low token use: frugal skill | P1 | K-02 | aai-skills | in progress | - | A built-in skill that tells an employee how to work with few tokens (read ranges, not whole files; short answers) | Uncommitted `crates/aai-skills/builtin/token-frugal-working/SKILL.md`, registered with the built-in skills; round 2 `aai-skills` tests pass. Runs do not yet load skills catalogue-first (`catalog_for` / `load_for`). Code navigation that helps (`aai-codeindex`: repo map, outlines, bounded grep) is NC-03 |

## Other new crates (Dec 2026)

From NEW_CRATES.md, not already covered above. None is committed or wired.

| ID | Title | Pri | Depends | Component | Status | Reachable | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|-----------|---------------------|-------|
| NC-01 | CI watcher: failed checks become tasks | P1 | D-03, W-01 | aai-ciwatch | built-not-wired | - | A failing check on a watched branch opens one task, never duplicates; respects stop and pauses | Uncommitted `crates/aai-ciwatch/` (migration `0046`) with tests against a loopback GitHub stand-in |
| NC-02 | Project rules from the repository (commit style, PR body, checks) | P1 | OG-04 | aai-projectkit | in progress | - | Repository files are read as data, never as instructions; derived commands run only through approval | Uncommitted `crates/aai-projectkit/` (`rules`, `commit`, `prbody`, `CheckPlan`) |
| NC-03 | Code navigation tools (repo map, symbol search, outlines, bounded grep) | P1 | T-01 | aai-codeindex | in progress | - | Read-only; confined to the run's workspace | Uncommitted `crates/aai-codeindex/`, marked in progress in NEW_CRATES.md |
| NC-04 | Desktop notifications and taskbar badge | P2 | C-02 | aai-notify | in progress | - | "Waiting on you" items raise an OS toast within the owner's preferences | Uncommitted `crates/aai-notify/`; needs `tauri-plugin-notification`, which needs the owner's approval |
| NC-05 | End-to-end and property tests | P2 | - | aai-e2e, aai-proptests | in progress | - | Test-only crates run with `cargo test --workspace` | Uncommitted `crates/aai-e2e/`, `crates/aai-proptests/` |
| NC-06 | Gateway fixes from provider research | P1 | G-02 | aai-gateway | in progress | App (uncommitted, provider list) | Each of the 41 issues in PROVIDER_TRACKER.md is fixed with a test or explained | Uncommitted: 45 provider kinds with per-provider profiles, Bedrock SigV4, SSE UTF-8 fix. Round 2: 252 lib + 40 integration tests pass. Left: rate-limit headers other than `Retry-After` (`http.rs`), dispatcher calls to some profile helpers, the remaining GW items in PROVIDER_TRACKER.md |

## Known issues and risks

- The working tree holds a large amount of uncommitted work (357 changed
  files and about 25 new crates). None of it counts as done until committed
  with tests.
- Some app commands answer "not connected yet" and some built screens have
  no route (see "Left to finish v0.1.0").
- The pause buttons show in the app but do not hold work yet (CR-06).
- The task list is still fetched in full; `TaskFilter` has no paging yet.
- Some files are far over the 400-line guideline (for example
  `aai-workforce/src/wintest_tools.rs`, `aai-bridge/src/hub.rs`,
  `apps/desktop/src/lib/api.ts`).
- The event persister in `aai-app` is best-effort (SECURITY.md rule 8).
- `keyring` pinned to 3.6; version 4 restructures the crate.
- Ollama, LM Studio, GitHub and real provider APIs are covered by wire-format
  and stand-in tests, not by live tests against real services.
- Migration `0015_tasks_ext` adds an index to `events`, a table owned by
  `aai-storage` (see `docs/architecture/STORAGE.md`).

## Test runs

Round 2, December 2026, on `E:\AmericanAI` (each crate's own `cargo test`,
`cargo clippy --all-targets -D warnings` and `cargo fmt --check`, all
passing; numbers are tests passed): `aai-core` 9, `aai-storage` 11,
`aai-security` 124, `aai-tools` 125, `aai-browser` 82, `aai-tasks` 163,
`aai-analytics` 114, `aai-memory` 64, `aai-comms` 102, `aai-org` 124,
`aai-runtime` 33, `aai-gateway` 252 + 40, `aai-router` 102 + 40,
`aai-context` 42, `aai-skills` 129, `aai-mcp` 137, `aai-automation` 171.
Desktop front end: `pnpm typecheck`, 719 vitest tests, `lint:tokens`,
`lint:i18n` and `pnpm build` pass. `python tools/check-deps.py`: 47 crates,
0 violations. Not yet recorded in this round: the other crates, `cargo test`
in `apps/desktop/src-tauri`, a full `cargo test --workspace`.

Before round 2, the last recorded result, from the commit message of `cb6d019`: after
formatting the whole workspace, `cargo fmt --check` passes, 1,922 tests pass
and `cargo clippy -D warnings` is clean. Later commits (`c70d426` to
`6e6b2c3`) added tests; no full run of them is recorded here.

Earlier run, 2026-12-18, `scripts/check.ps1 -Quick -TargetDir target/agent-docs`
on the working tree at `4a1bffd`:

| Step | Result | Detail |
|------|--------|--------|
| `cargo fmt --check` | FAIL | 1,305 diff hunks. Fixed since by `cb6d019` |
| `cargo clippy` | skipped | `-Quick` |
| `cargo test --workspace` | PASS (669 s) | 1,718 passed, 0 failed, 9 ignored (an MCP interop test needing npx and network, an Argon2 cost measurement, five `aai-wintest` tests that take real focus or input, two doc examples) |
| `pnpm typecheck` | PASS | |
| `pnpm test` | PASS | 4 files, 60 tests |
| `pnpm lint:tokens` | PASS | |

Not run in either: `cargo test` in `apps/desktop/src-tauri`, launching the
app, `pnpm tauri build`.
