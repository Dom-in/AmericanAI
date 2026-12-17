# AmericanAI Tasklist

A task is **Completed** only when its acceptance criteria are met and its
tests pass. Creating files does not complete a task.

States: Not started, Planned, In progress, Blocked, In review, Testing,
Completed, Deferred.

Priorities: P0 (blocks the core promise), P1 (needed for a usable product),
P2 (important), P3 (later).

## Phase 1: Foundation

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| F-01 | Cargo workspace and crate layout | P0 | - | repo | Completed | Workspace builds; domain crates independent | `cargo test --workspace` |
| F-02 | Typed ids, errors, event bus | P0 | F-01 | aai-core | Completed | UUIDv7 ids distinct per entity; bus never blocks publishers | Unit tests in `aai-core` |
| F-03 | Risk levels and approval policy | P0 | F-02 | aai-core | Completed | Critical always needs approval; emergency stop denies all | `policy::tests` |
| F-04 | SQLite storage and migrations | P0 | F-01 | aai-storage | Completed | Fresh and existing databases migrate; foreign keys enforced | `aai-storage` tests |
| F-05 | Durable event log and settings | P0 | F-04 | aai-storage | Completed | Events persist newest-first; settings upsert | `events`, `settings` tests |
| F-06 | AppCore composition root, emergency stop | P0 | F-05 | aai-app | Completed | Stop persists across restart and is logged | `aai-app` test |
| F-07 | Always-on-top build progress monitor | P2 | - | tools | Completed | Window stays on top; refreshes plan and live code activity every minute | Manual: process verified running |

## Phase 2: Provider infrastructure

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| G-01 | Provider-neutral request and response types | P0 | F-02 | aai-gateway | Completed | Text, images, tool calls, tool results, streaming events | `types::tests` |
| G-02 | OpenAI-compatible adapter | P0 | G-01 | aai-gateway | Completed | Chat, streaming, fragmented tool calls, model metadata | Unit + contract tests |
| G-03 | Anthropic Messages adapter | P0 | G-01 | aai-gateway | Completed | Tool use, streaming, turn merging | Unit + contract tests |
| G-04 | Ollama adapter | P1 | G-02 | aai-gateway | Completed | Native discovery with size, capabilities, context length | Unit test; live test pending a local Ollama |
| G-05 | Deterministic mock provider | P0 | G-01 | aai-gateway | Completed | Scripted and echo responses; records requests | `mock::tests` |
| G-06 | Provider catalogue (20 kinds) | P0 | G-02 | aai-gateway | Completed | Each kind has protocol, URL, auth, notes on API vs subscription | `catalog::tests` |
| G-07 | Multiple accounts, keys in Credential Manager | P0 | F-04 | aai-gateway | Completed | Secrets never in database or serialised account | `secrets_never_reach_the_database...` |
| G-08 | Live model registry, overrides, manual models | P0 | G-07 | aai-gateway | Completed | Rediscovery keeps overrides; vanished models marked unavailable | `rediscovery_marks_vanished...` |
| G-09 | Usage and cost recording | P0 | G-07 | aai-gateway | Completed | Cost only from known pricing; unknown counted separately | `openai_compatible_discovery_chat_and_cost` |
| G-10 | Failure classification, health, cooldowns | P0 | G-07 | aai-gateway | Completed | Rate limit, quota, auth, outage each handled distinctly | 5 contract tests |
| G-11 | Per-account default model or auto | P1 | G-08 | aai-gateway | Testing | Default must be a known model; auto is the absence of one | `account_default_model...` |
| G-12 | OAuth where officially supported | P2 | G-07 | aai-gateway | Not started | Only documented provider OAuth flows; tokens refreshed and stored in Credential Manager | Mock OAuth server test |
| G-13 | Free-model discovery view | P2 | G-08 | aai-gateway, desktop | Not started | Distinguishes open-weight, free API tier, promotional credit, paid; shows last verified date | Unit test on classification |
| G-14 | Embeddings, image and audio endpoints | P2 | G-01 | aai-gateway | Not started | Neutral embedding API; capability metadata gates use | Contract tests |
| G-15 | Local model manager (pull, remove, running) | P2 | G-04 | aai-gateway, desktop | In progress | Pull and delete go through approval; shows memory use | Contract test against fake Ollama |

## Phase 3: Model routing

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| R-01 | Candidate filtering and scoring with explanations | P0 | G-08 | aai-router | Completed | No hardcoded model rankings; each choice has a score breakdown | Router unit tests |
| R-02 | Fallback execution with backoff and limits | P0 | R-01, G-10 | aai-router | Completed | Transient retried; account-level failure skips the account; fatal stops | Router tests with mock providers |
| R-03 | Context fitting for smaller windows | P0 | R-01 | aai-router | Completed | Instructions kept; tool pairs never split | Router unit tests |
| R-04 | Measured performance per model and task kind | P1 | R-02 | aai-router | Completed | Stats affect ranking only past a sample threshold | Router unit tests |
| R-05 | Routing policies (local only, cheapest, best, balanced) | P1 | R-01 | aai-router | Completed | Policies persist; attachable to employee, department, task kind | Router tests |
| R-06 | User-defined fallback order | P0 | R-01 | aai-router, desktop | In progress (engine done and tested; editor screen pending) | Owner sets an ordered chain across providers; router honours it | Integration test |
| R-07 | Use account default model in routing | P1 | G-11, R-01 | aai-router | Completed | A default model is preferred on its account; auto scores all | Router test |
| R-08 | Automatic recovery when an account returns | P0 | R-02 | aai-app | Planned | Waiting runs resume when a cooldown ends | Integration test |

## Phase 4: Agent runtime

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| A-01 | Persistent runs and transcript checkpoints | P0 | F-04, G-01 | aai-runtime | Completed | State saved after every step in neutral format | `switching.rs` |
| A-02 | Structured progress notes (`record_progress`) | P0 | A-01 | aai-runtime | Completed | Notes survive trimming and switches | `usage_limit_moves_work...` |
| A-03 | Handover protocol | P0 | A-02 | aai-runtime | Completed | Report persisted before replacement is chosen; all spec fields present | `usage_limit_moves_work...` (event order) |
| A-04 | Model switching on limit, outage, incompatibility | P0 | A-03 | aai-runtime | Completed | Same-provider and cross-provider; no switch while healthy | 6 switching tests |
| A-05 | Idempotent tool execution records | P0 | A-01 | aai-runtime | Completed | Finished calls never rerun; uncertain writes never rerun blindly | `a_finished_action_is_not_repeated...` |
| A-06 | Crash recovery | P0 | A-05 | aai-runtime | Completed | Interrupted runs reconciled at startup and resumed safely | `restart_recovers_an_interrupted_agent...` |
| A-07 | Context reconstruction and fitting | P0 | A-02 | aai-runtime | Completed | Fits the current model's window; instruction always kept | `context::tests`, smaller-window test |
| A-08 | Agent status model (16 states) | P0 | A-01 | aai-runtime | Completed | Status changes publish events | `switching.rs` event assertions |
| A-09 | Pause, step limit, single-executor guard | P0 | A-01 | aai-runtime | Completed | Pause between steps; runaway stopped; no double execution | 3 tests |
| A-10 | Wait for resources and resume | P0 | A-04 | aai-runtime | Completed | No busy loop; resumes from checkpoint | `waits_when_no_compatible_model...` |
| A-11 | Router adapter implementing `ModelClient` | P0 | R-02, A-04 | aai-workforce | Completed | Runtime drives real router and gateway | End-to-end failover tests with mock providers |
| A-12 | Tool registry adapter implementing `ToolExecutor` | P0 | T-01, A-05 | aai-app | Planned | Permissions and approvals enforced on agent tool calls | Integration test |
| A-13 | Persistent activation queue and worker pool | P0 | A-11 | aai-app | Planned | Concurrency limits; restart resumes queue; one executor per task | Integration test |
| A-14 | Manager notifications on handover | P1 | A-03, C-01 | aai-app | Planned | Manager receives a handover notice in their inbox | Integration test |
| A-15 | Task comments and memory in agent context | P1 | A-07, C-01, M-01 | aai-app | Planned | Replacement model sees task discussion and relevant memory | Integration test |
| A-16 | Dispatcher: task to agent run to task status | P0 | A-11, W-03 | aai-workforce | Completed | One unfinished run per task; criteria send work to review, not completion; waiting and blocked runs reflected on the task | `tests/dispatch.rs` (5) |

## Phase 5: AI companies

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| O-01 | Companies, departments, employees | P0 | F-04 | aai-org | In progress | Validated hierarchy; one CEO; no management cycles | Org tests |
| O-02 | Employment states and transitions | P0 | O-01 | aai-org | In progress | Explicit transition table; retire reassigns reports | Org tests |
| O-03 | Company templates | P1 | O-01 | aai-org | In progress | Software Studio, Game Studio, Research Lab, Solo Founder | Org tests |
| O-04 | Recruitment engine | P0 | O-01 | aai-org | In progress | Reuses existing staff; enforces limits and authority; no self-granted permissions | Org tests |
| O-05 | Autonomy presets per employee | P1 | O-01, T-01 | aai-org, aai-tools | Planned | Workspace only, Ask first, Full access; default Ask first | Unit tests |
| O-06 | Model permissions per agent and department | P1 | O-01, R-05 | aai-app | Planned | Owner restricts which providers and models each may use | Integration test |
| O-07 | Model-assisted role proposals | P2 | O-04, A-11 | aai-app | Not started | A manager's model proposes a role; the engine decides | Mock-provider test |

## Phase 6: Work management

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| W-01 | Projects and tasks with state machine | P0 | F-04 | aai-tasks | Completed | Exhaustive transition table | Task tests |
| W-02 | Dependency graph and readiness | P0 | W-01 | aai-tasks | Completed | Cycles rejected with path; completion promotes dependents | Task tests |
| W-03 | Evidence-gated completion | P0 | W-01 | aai-tasks | Completed | Cannot complete without passing evidence per criterion | Task tests |
| W-04 | Scheduler | P0 | W-02 | aai-tasks | Completed | Skill and capacity aware; no duplicate assignment | Task tests |
| W-05 | Progress from real task state | P0 | W-01 | aai-tasks | Completed | No tasks means no percentage; basis stated | Task tests |
| W-06 | Extra statuses (Researching, Developing, Paused) and custom statuses | P1 | W-01 | aai-tasks | In progress | Statuses map onto the core state machine | Unit tests |
| W-07 | Task timeline from system events | P0 | W-01, F-05 | aai-app | Planned | Per-task chronological history built only from recorded events | Integration test |
| W-08 | Task comments and discussion | P0 | C-01 | aai-comms | In progress | Persistent; readable by a replacement model | Comms tests |
| W-09 | Time tracking: start date, actual time spent | P1 | W-01, A-13 | aai-tasks | In progress | Derived from run records, not estimates | Unit tests |
| W-10 | Milestones and development phases | P1 | W-01 | aai-tasks | In progress | Tasks grouped into milestones; roadmap persists | Unit tests |
| W-11 | Authorised dependency override | P2 | W-02, O-01 | aai-tasks | In progress | Only a manager with authority may override; audited | Unit tests |
| W-12 | Task proposals by agents under approval rules | P1 | W-01, T-02 | aai-app | Planned | Proposed tasks wait for approval per policy | Integration test |
| W-13 | Links to commits and pull requests | P1 | W-01, D-05 | aai-app | Planned | Traceability from request to release | Integration test |

## Phase 7: Workforce control centre (desktop)

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| U-01 | App shell, design system, command palette, stop control | P0 | F-06 | desktop | In progress | Real data only; light and dark themes; keyboard accessible | Type check, build, launch |
| U-02 | AI Accounts, Models, Local AI, Workspace chat, Analytics, Activity, Settings | P0 | G-07..G-10 | desktop | In progress | Fully functional against the gateway | Build and launch; vitest |
| U-03 | Overview tab | P0 | U-01, W-05, A-08 | desktop | Planned | Answers: what needs doing, who is on it, what is blocked | UI tests |
| U-04 | Task Board (Kanban and list) | P0 | W-01 | desktop | Planned | Drag updates state through the state machine; never interrupts an active operation silently | UI tests |
| U-05 | Tasklist and roadmap view | P1 | W-10 | desktop | Planned | Milestones and phases; persistent | UI tests |
| U-06 | Agents tab and agent profile | P0 | O-01, A-08 | desktop | Planned | Current model, task, status, workload, handovers, history | UI tests |
| U-07 | Departments tab | P1 | O-01, W-05 | desktop | Planned | Workload, manager, progress per department | UI tests |
| U-08 | Projects tab and project dashboard | P0 | W-05 | desktop | Planned | Counts, progress, risks, milestones from real state | UI tests |
| U-09 | Reviews tab | P1 | W-03, T-02 | desktop | Planned | Approvals, reviews and test results awaiting a decision | UI tests |
| U-10 | Reports tab | P2 | W-05, G-09 | desktop | Planned | Completed work, failures, productivity from records | UI tests |
| U-11 | AI Resources tab | P0 | G-09, G-10, R-02 | desktop | Planned | Health, limits, usage, switches; provider-reported vs estimated clearly marked | UI tests |
| U-12 | Company and org chart screens | P0 | O-01 | desktop | Planned | Create company from template; view and edit hierarchy | UI tests |
| U-13 | Human controls: pause, resume, stop, reassign, approve | P0 | A-09, O-01 | desktop, aai-app | Planned | Agent, department, project and company scope | Integration + UI tests |
| U-14 | Notifications centre and preferences | P1 | C-02 | desktop | Planned | Configurable per kind; quiet hours | UI tests |
| U-15 | Global search and saved views | P2 | W-01, C-01, M-01 | desktop, aai-app | Planned | Tasks, projects, agents, activity, comments | Integration test |
| U-16 | Fallback order editor | P0 | R-06 | desktop | Planned | Ordered chain across providers, per company and per agent | UI tests |

## Phase 8: Tools and development

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| T-01 | Tool registry, permissions, risk levels | P0 | F-03 | aai-tools | In progress | Permission checked in code before any execution | Tool tests |
| T-02 | Approval requests | P0 | T-01 | aai-tools | In progress | Approved runs exactly once; rejected never runs | Tool tests |
| T-03 | Workspace sandbox | P0 | T-01 | aai-tools | In progress | Every path-escape variant rejected | Tool tests |
| T-04 | File, shell, HTTP, toolchain tools | P0 | T-03 | aai-tools | In progress | Timeouts kill the process tree; secrets scrubbed from environment; SSRF blocked | Tool tests |
| D-01 | Local Git wrapper and worktrees | P0 | F-04 | aai-git | In progress | Parallel agents on isolated worktrees; overlap detected | Git tests in temp repos |
| D-02 | Repository policy engine | P0 | D-01 | aai-git | In progress | Blocked paths, keywords with exclusions, secret detection | Git tests |
| D-03 | GitHub provider | P0 | D-01 | aai-git | In progress | Issues, pull requests, checks; rate limits handled | Loopback server tests |
| D-04 | Pull request modes and merge readiness | P0 | D-03, D-02 | aai-git | In progress | Never merges failed or unreviewed work | Readiness matrix tests |
| D-05 | Traceability records | P1 | D-03 | aai-git | In progress | Task to branch to commit to PR to release | Git tests |
| D-06 | Issue watcher | P0 | D-03 | aai-git | In progress | Exactly-once claims; caps; issue text treated as untrusted | Git tests |
| D-07 | Issue to task to fix PR pipeline | P0 | D-06, A-13, W-01 | aai-app | Planned | A watched issue becomes a task, an agent fixes it, a PR opens under policy; stops after two failed attempts | End-to-end test with fake GitHub and mock model |
| D-08 | Development workflow roles (architect, review, QA, release) | P1 | D-07 | aai-app | Not started | Work passes review and QA before release | Integration test |

## Phase 9: Memory and communication

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| M-01 | Six-level memory with provenance | P0 | F-04 | aai-memory | Completed | Scope isolation; sources preserved | Memory tests |
| M-02 | Keyword and vector search, hybrid ranking | P0 | M-01 | aai-memory | Completed | Score breakdown per result | Memory tests |
| M-03 | Deduplication, consolidation, expiry | P1 | M-01 | aai-memory | Completed | No duplicate memories; secrets rejected | Memory tests |
| M-04 | Context assembly within a token budget | P0 | M-02 | aai-memory | Completed | Never exceeds budget; cites sources | Memory tests |
| C-01 | Channels, messages, task discussions, inbox | P0 | F-04 | aai-comms | In progress | Structured work messages; membership enforced | Comms tests |
| C-02 | Notifications and preferences | P1 | C-01 | aai-comms | In progress | Mapping from system events; dedupe; quiet hours | Comms tests |
| C-03 | Model-written memory extraction and summaries | P2 | M-01, C-01, A-11 | aai-app | Not started | Uses a routed model through the summariser traits | Mock-provider test |

## Phase 10 and later

| ID | Title | Pri | Depends | Component | Status | Acceptance criteria | Tests |
|----|-------|-----|---------|-----------|--------|---------------------|-------|
| P-01 | CEO planning loop: objective to project and tasks | P0 | A-13, W-01, O-04 | aai-app | Not started | Objective produces a project, task graph, assignments and acceptance criteria | Mock-provider end-to-end test |
| P-02 | Manager delegation and review | P0 | P-01 | aai-app | Not started | Managers assign, review and escalate | Integration test |
| P-03 | Scheduled routines and event triggers | P1 | A-13 | aai-app | Not started | Time and event triggers; silent "nothing to report" | Integration test |
| P-04 | Visual workflow editor | P2 | P-03 | desktop | Not started | Triggers, actions, conditions, history | UI tests |
| B-01 | Bridge service, pairing, remote tasks and models | P1 | A-13 | aai-bridge | Not started | Mutual authentication; leases prevent duplicate execution | Two-process tests |
| X-01 | Windows and browser automation for real testing | P1 | T-01 | aai-tools | Not started | Launch, interact, capture evidence | Test app fixture |
| L-01 | Outcome-measured improvement and skill creation | P2 | R-04, M-01 | aai-app | Not started | Changes versioned, reversible, approved | Integration test |
| K-01 | Marketplace packages and templates | P3 | O-03, T-01 | aai-app | Not started | Scanned, versioned, permissioned | Unit tests |
| Z-01 | Installer, auto-update, backup and restore, migration | P1 | U-01 | desktop | Not started | Signed installer; restore verified | Restore test |
| Z-02 | Documentation set (guides, per-subsystem architecture) | P2 | - | docs | In progress | Each subsystem documented as built | Review |

## Known issues and risks

- GitHub repository created (private) but nothing pushed: awaiting owner approval.
- `keyring` pinned to 3.6; version 4 restructures the crate.
- Ollama, LM Studio and real provider APIs are covered by wire-format contract
  tests, not yet by live tests against real services.
