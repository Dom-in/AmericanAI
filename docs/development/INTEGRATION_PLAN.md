# Integration plan: wiring the new crates and UI folders

Status: plan only. Nothing below is wired. Written 2026-12-18 from the
WIRING.md / README.md files of each crate and UI folder, from
`crates/aai-app/src/lib.rs` and from `apps/desktop/src-tauri/src`.
Several crates were still changing while this was written. Re-run the checks
in section 9 before starting each batch.

## 0. Ground truth: how the app is wired today

| Piece | Where | What matters for integration |
|---|---|---|
| Composition root | `crates/aai-app/src/lib.rs`, `AppCore::assemble` | The only place services are built. Order: security → gateway → org/tasks → router → tool registry (+ git, toolkit, MCP, skills) → engine → dispatcher → automation → planner → assistant. `GitService` is **moved** into `CompanyGit` (lib.rs ~L255-283) and `secrets` is not kept. Both must be kept on `AppCore` for reposync, ciwatch, extagent and ownerlink. |
| Background loops | `AppCore::spawn_resource_watch` (`crates/aai-app/src/work.rs` ~L576) started from `src-tauri/src/lib.rs` `setup` | The template for every new tick: `tokio::time::interval` plus `MissedTickBehavior::Skip`. |
| Shutdown | `src-tauri/src/lib.rs` `RunEvent::Exit`: `state.stop_automation()`, `core.shutdown_mcp()` | New runners (ownerlink, ticks) need a shutdown handle here. |
| Commands | `src-tauri/src/commands/*.rs`, one `pub mod` each in `commands/mod.rs` | Thin wrappers: get the actor with `state.owner.current().await?.actor()`, then make one AppCore call. |
| Command registry | `src-tauri/commands.list` (170 lines), `capabilities/default.json`, `tauri::generate_handler![...]` in `src-tauri/src/lib.rs` | Test `command_list_capability_and_handler_agree`: the capability list must equal commands.list **in the same order**. Every listed name must appear as `::name,` in lib.rs. The number of `commands::` handler lines must equal the list length. |
| Assistant command test | `src-tauri/src/lib.rs` test `frontend_assistant_commands_match_the_command_list` | It asserts **exactly 8** `assistant_*` commands and compares them with `ASSISTANT_COMMANDS` in `apps/desktop/src/lib/api-assistant.ts`. Adding assistant commands means updating that count and the TS list in the same commit. |
| Event kinds | `crates/aai-core/src/event.rs` `EventKind` (ends at `NotificationCreated`) and `apps/desktop/src/lib/api.ts` `EVENT_KINDS` (~L413) | Test `frontend_event_kinds_match_the_backend_enum`: same variants in the **same order**. `apps/desktop/src/lib/events.ts` `BY_KIND` maps kinds to query prefixes. `events.test.ts` requires every kind to refresh `activity`. |
| Error bridge | `src-tauri/src/error.rs` (`impl From<X> for ApiError`) | Each new crate error needs a `From`, or the aai-app method must return `CoreResult`. Prefer the second: budget, digest and runreport already convert into `CoreError`. |
| Routes / nav | `apps/desktop/src/app/routes.tsx` `LIVE_ROUTES`, `apps/desktop/src/app/nav.ts` `NAV_AREAS` | `/agents` and `/agents/:runId` are already the **runs** pages. Run links to `/agents/{id}` are built in `aai-digest/src/model.rs:93`, `aai-notify/src/link.rs:94` and `aai-checkup/src/checks/health.rs:180`, and about 10 TS files. See section 5 for how this is resolved. |

Workspace membership: every crate in this plan is now a member of the root
`Cargo.toml`. That includes `aai-extagent`, `aai-codeindex`, `aai-notify`,
`aai-researchkit` and `aai-proptests`. `crates/aai-app/Cargo.toml` depends on
**none** of the new crates yet. Neither does `apps/desktop/src-tauri/Cargo.toml`,
which is outside the workspace and uses path dependencies.

### Wiring documents found and missing

| Crate / folder | Document read | Note |
|---|---|---|
| aai-budget | README.md "Wiring it in" | |
| aai-security grants | src/grants/WIRING.md | also INTEGRATION.md |
| aai-router | FALLBACK_WIRING.md | |
| aai-skills | PROPOSALS_WIRING.md, README.md | |
| aai-automation | HEALTH_WIRING.md | |
| aai-org | PAUSE_WIRING.md | |
| aai-checkup, aai-undo, aai-bundle, aai-digest, aai-runreport | README.md wiring sections | |
| aai-assistant | PROPOSALS_WIRING.md | |
| aai-models, aai-staffing (+CHAIN_FORMAT.md), aai-jobs, aai-retools, aai-reposync, aai-ciwatch, aai-projectkit, aai-notify, aai-ownerlink | WIRING.md | aai-projectkit, aai-notify and aai-ownerlink appeared during this work |
| **aai-extagent** | **missing** | Plan derived from `src/lib.rs`, `connect.rs`, `store.rs`, `policy.rs`, `runner.rs` |
| **aai-codeindex** | **missing** | `register_code_tools(registry, roots, cache_dir)` in `src/lib.rs` |
| **aai-researchkit** | **missing** | `register_research_notebook(registry, &db)` in `src/lib.rs` |
| aai-gateway profiles | src/profiles/LOCAL_WIRING.md | |
| **aai-gateway providers/BEDROCK_WIRING.md** | **missing** | `src/providers/bedrock/` exists; no dispatch note |
| fallback-blocks, prereq-popup, hire-from-profile, model-catalog, provider-dashboard, repositories, company-wizard | README.md | provider-dashboard, repositories and company-wizard READMEs appeared during this work |

---

## 1. Dependency order

Wire in tiers. A tier may start when the tiers it depends on have merged.
Within a tier, items are independent.

```
Tier 0  skeleton: Cargo deps, AppCore fields, EventKind + EVENT_KINDS, command stubs, routes
Tier 1  aai-models (catalogue)            tool-only crates: aai-retools, aai-codeindex, aai-researchkit
        aai-extagent store + connect      read-only: aai-digest, aai-runreport, aai-checkup
Tier 2  aai-staffing (needs the Tier 1 pool: catalogue + extagent + gateway accounts)
        aai-jobs (needs staffing for min tier and eligible models)
        router fallback in aai-workforce (choose_for_employee; needs StaffingFilter + CostCatalog)
Tier 3  aai-budget gate (needs the router's chosen candidate for the estimate)
        aai-org pause/wake in worker + dispatcher    grants in aai-tools    undo in aai-tools fs.*
        automation health    skills proposals    assistant proposals (execution needs org/automation/budget)
Tier 4  aai-reposync → aai-ciwatch (RepoSyncSelection reads repo_sync_settings) → aai-projectkit (detect on select, prereqs)
        aai-extagent runner (LaunchGate needs pauses from Tier 3)
Tier 5  consumers: aai-notify (digest + budget + checkup + EmergencyStop), aai-ownerlink (approvals, budget, stop;
        needs aai-security owner_channel_actor), aai-bundle
```

Concrete ordering constraints (each one is a "must come after"):

1. **aai-models before the staffing palette and the company wizard.**
   `StaffingService::model_options(&dyn ModelCatalogue)` and the
   `ConnectedPool` (`aai-staffing/src/pool.rs`) read catalogue entries
   (`aai-staffing/WIRING.md` §1, §5). Without the catalogue the pool falls
   back to the gateway `ModelInfo` with no owner `enabled`/`allowed_companies`.
2. **The catalogue listing hook before `catalog_refresh`.**
   `Gateway::discover_models` returns only `DiscoveryReport{models_found}`.
   `aai-models` must not be a gateway dependency, because that would make a
   cycle (`aai-models/WIRING.md` §1). Add either a listing observer callback
   on `Gateway`, which aai-app installs, or a `discover_models_listing` that
   returns the `Vec<ModelInfo>`. This is a gateway change and must merge
   before Batch B's `catalog_refresh`.
3. **aai-staffing `EligibilityPolicy` into aai-router.** Build `Router` with
   `.with_candidate_filter(Arc<StaffingFilter>)` and
   `.with_cost_catalog(Arc<CatalogCosts>)` (`aai-router/src/fallback/service.rs:84,91`)
   **before** it is cloned into `RoutedModels`, the assistant, the planner
   and the toolkit (`aai-app/src/lib.rs` L239 → L316, L372, L379). The filter
   must hold a refreshable snapshot, `Arc<RwLock<Arc<PolicySnapshot>>>`.
   Rebuild it on `StaffingChanged`, `AccountUpdated`, `ModelsDiscovered`,
   `CatalogModelsAdded`, `EmployeeHired` and `EmployeeUpdated` (see the
   `aai-staffing/WIRING.md` §2 rule that a snapshot fails closed).
4. **Router `choose_for_employee` in aai-workforce before the budget gate.**
   The budget estimate is `Candidate::estimated_cost_usd`, known only after
   selection (`aai-budget/README.md` §2). Order inside a model call: choose
   (router + staffing filter) → `BudgetGate::check_within` → pause check
   between steps → call → `router.record_success/failure`.
5. **Migrate `routing.fallback_order` to `router.default_fallback_chain` once**
   (`FALLBACK_WIRING.md` "aai-workforce" §1), then retire
   `fallback_order_set`. Keep `fallback_order_set` registered until the
   Resources page uses `router_default_chain_set`.
6. **aai-org pause before reposync, ciwatch, extagent and projectkit
   installs.** Their guards (`SyncGuard::employee_paused`,
   `WorkGate::employee_paused`, `LaunchGate::employee_paused`) all call
   `OrgService::is_paused`.
7. **aai-reposync before aai-ciwatch.** `RepoSyncSelection` reads
   `repo_sync_settings.selected_for_agents` (`aai-ciwatch/WIRING.md` "Shared
   repository selection"). **aai-projectkit** detection is triggered when a
   repo is selected and when reposync moves the base branch.
8. **aai-jobs after aai-staffing.** A hire from a profile needs a
   per-employee minimum tier, which does not exist yet (see §7, H6). Ship
   jobs with the command-side tier filter first.
9. **The aai-security `SessionAuthority::owner_channel_actor` before
   ownerlink phone approvals.** Until then `DecisionSink` must return
   `Refused` (`aai-ownerlink/WIRING.md` "DecisionSink"). Pairing, notices
   and `/stop` can ship earlier.
10. **aai-digest before aai-notify.** Notify polls `needs_attention()` and
    `badges()`.
11. **The aai-extagent runner after staffing.** A chain block naming a
    `subscription` connection must be routed to the extagent runner. Until
    that exists, the router treats such blocks as unavailable
    (`aai-staffing/WIRING.md` §5). Ship connect, login and status first
    (Agents tab); this is the user's "sign in with my subscription" path.

---

## 2. Per-crate wiring

Conventions for this section:
- **Field** means a new `pub` field on `AppCore` (`crates/aai-app/src/lib.rs`).
- **Needs** lists the services the constructor takes.
- **Tick** means a periodic call, spawned like `spawn_resource_watch` from
  `src-tauri/src/lib.rs` `setup`, **after** `recover_interrupted_work` and
  `start_automation`.
- **Stop/pause** lists what must check the emergency stop
  (`AppCore::is_stopped` / `emergency_stop` flag) and `OrgService::is_paused`.

Common prerequisite changes to `AppCore::assemble`:
- keep `secrets: Arc<dyn SecretStore>` as a field;
- `let git_service = GitService::new(..)`, keep `git: git_service.clone()` before handing it to `CompanyGit` (GitService is `Clone`, `aai-git/src/service.rs:29`);
- keep `git_tokens: Arc<dyn aai_git::TokenStore>` and `git_cli`;
- derive `data_dir = workspaces.parent()` for the `undo/` and `codeindex/` folders (in-memory instances: the temp folder);
- an owner UTC offset from `chrono::Local::now().offset().fix()`, shared by the budget, the digest and the automation `day_zone`.

### 2.1 aai-models (catalogue). Batch B
- **Field** `catalog: aai_models::CatalogStore`, built with `CatalogStore::new(db.pool().clone())` (`aai-models/src/store/mod.rs:40`).
- **Hooks:**
  - after `Gateway::discover_models`, call `catalog.sync(Scope::account(id, kind), listing)`, which needs the listing hook from §1.2;
  - `Gateway::add_manual_model` also calls `catalog.add_manual`;
  - publish `CatalogModelsAdded` when `SyncReport.added` is non-empty.
- **Router:** `CatalogCosts` implements `aai_router::CostCatalog` over `catalog.hints_snapshot()`, refreshed on `CatalogModelsAdded` and `ModelsDiscovered`.
- **Tick:** none. Discovery stays owner-triggered and startup-triggered as today.
- **Stop/pause:** none. It reads only.

### 2.2 aai-staffing. Batch B (commands); Batch A (router filter, boss tool)
- **Field** `staffing: aai_staffing::StaffingService`, built with `StaffingService::new(&db)` (`service.rs:112`).
- **Adapters, new in `crates/aai-app/src/staffing.rs`:**
  - `StaffingSubject` from `Employee` (WIRING §1);
  - `AppPool`, which builds a `ConnectedPool` from gateway accounts + catalogue + `ext_agents` (WIRING §5) and calls `with_tiers(tier_book)`;
  - `AppReviewStats` (`ReviewStatsSource`) over `task_status_history` + `model_usage`;
  - `StaffingFilter` (`CandidateFilter`) with a refreshable `PolicySnapshot`.
- **Router:** `Router::new(..).with_candidate_filter(filter).with_cost_catalog(costs)`. Convert staffing `Chain` → router `FallbackChain` using the table in WIRING §2 (always `only_listed = true`).
- **Boss tool:** register `staffing.set_up_hire_models` (WIRING §5). It calls `submit_boss_assignment(&Actor::Employee(boss), ...)`. Register next to `register_workforce_tools` (lib.rs ~L270), plus read-only `staffing.model_options` / `staffing.eligibility` tools for bosses.
- **Audit:** tier changes, overrides and chain saves are appended to the security audit log by the command layer.
- **Events:** `StaffingChanged` after any write; `BossProposalCreated` from `submit_boss_assignment` when the outcome is pending.
- **Tick:** none.
- **Stop/pause:** `submit_boss_assignment` runs inside a boss run, which is already stop-gated by the tool registry.

### 2.3 aai-router fallback. Batch A
- **No new field.** Same `router`, built with the filter and cost catalogue.
- **Workforce (`crates/aai-workforce/src/models.rs` `RoutedModels`):**
  - replace the sort of `explain` with `router.effective_chain(chain)` then `choose_for_employee`;
  - call `record_failure` / `record_success` on every gateway call;
  - replace `RetryConfig` with `fallback::after_failure`;
  - map `NoEligibleOption` to `CoreError::ApprovalRequired` (waiting for the owner).
  - Source: FALLBACK_WIRING.md.
- **Account saves:** `account_update` / `account_reset_health` also call `router.clear_account_breakers(account)` (`src-tauri/src/commands/accounts.rs`).
- **Stop/pause:** unchanged. The runtime checks the stop flag before each step.

### 2.4 aai-budget. Batch A (gate); Batch D (commands)
- **Field** `budget: aai_budget::BudgetGate`, built with `BudgetGate::new(db.pool().clone(), owner_offset)` (`gate.rs:52`).
- **Hooks in aai-workforce:**
  - `reserve` at run start;
  - `check_within` before each model call;
  - `settle` at run end;
  - `Origin::Owner` only for desk chat (`aai-app/src/chat.rs`) and assistant replies to the owner;
  - `Block` → the run waits, with `resumes_at`;
  - a check error fails closed for unattended work.
- **Events:** `BudgetWarning`, `BudgetBlocked`, `BudgetIncidentResolved`, only when `IncidentRef::newly_opened`.
- **Company cap migration:** migrate `companies.monthly_budget_usd` once into a monthly money cap. The Companies page edits caps through `budget_set_cap` (README §5, recommended option).
- **Tick:** none. Blocked runs wake through the existing `spawn_resource_watch`, which calls `resume_waiting_if_resources_changed`; add "budget period rolled over" to that check.
- **Stop/pause:** n/a. The gate is itself a stop.

### 2.5 aai-security grants. Batch A (gatekeeper); Batch D (commands)
- **Field** `grants: aai_security::GrantPolicy`, built with `GrantPolicy::new(security.clone())` (`grants/mod.rs:88`). Call `.with_app_data_dir(data_dir)` when the data folder was moved.
- **aai-tools:**
  - new `GrantCheck` trait and `ToolContext.grant_check`, `attendance`, `delegated_by`;
  - in `ToolRegistry::invoke`, call it after `vet` and before `approval_policy.decide`;
  - the emergency stop is checked first (grants/WIRING.md §1-3).
  - Implement `AppGrantCheck` in `crates/aai-app/src/adapters.rs`.
- **Runtime:** call `grants.end_run(&Actor::System, run)` when a run finishes, fails or is cancelled (workforce run end).
- **Reviews:** `approval_approve` also calls `record_one_time_approval`. Its return gains an optional `suggestion: GrantProposal` (keep the old fields so the UI is not broken).
- **Events:** `GrantCreated`, `GrantRevoked`.

### 2.6 aai-org pause, wake rules, quiet runs. Batch A (worker); Batch D (commands)
- **No new field** (`org` exists).
- **Worker:**
  - `Worker::pass`: after the stop check, `is_paused(assignee)`; fail closed; add a `PassReport::paused` list;
  - dispatcher: re-check between steps and park the run;
  - wake: `coalesce_wakes` + `admit` (PAUSE_WIRING.md §1-2);
  - timer wakes: add `employee wake timer` to the worker tick, or an automation.
- **Delegation and automations:** refuse delegation to a paused employee; automations skip paused employees.
- **Views:** `views.rs` `EmployeeRow` / `RunSummary` gain `quiet: Normal|Amber|Red` (server-computed with `quiet_thresholds`).
- **Events:** `WorkPaused` / `WorkResumed` (instead of reusing `EmployeeUpdated`, as the WIRING suggests). Payload: `{company_id, employee_id?, scope, pause}`.

### 2.7 aai-automation health. Batch D
- **No new field.**
- **`assemble` changes:**
  - `aai_automation::EngineConfig { day_zone: owner_tz, .. }` (lib.rs ~L350);
  - `.probe(Arc<AppProbes>)` on the builder;
  - switch template creation in `aai-app/src/automations/mod.rs` to `automation.import(spec)`.
- **aai-workforce:** `uses_model(false)` on model-free actions in the catalog.
- **Notifications:** notify on `WorkflowFailed` with `incident_new == true` (in `aai-comms` mapping or `aai-notify`).
- **Tick:** the automation engine's own; nothing new.

### 2.8 aai-skills proposals. Batch D
- **No new field.**
- **Hooks:**
  - `AppCore::learn_from_review` (`aai-app/src/learning.rs`) calls `skills.propose_from_task` after `LearningResult::Recorded` for `Accepted`. Log errors and never fail the review;
  - `skills.release_interrupted_proposals()` after `install_builtin_skills()` (lib.rs ~L298).
- **Curator:** a weekly starter automation, `curator_plan` then `apply_curator_plan` only if auto upkeep is on.
- **Events:** keep the existing `SettingsChanged` + `payload.subsystem = "skills"`.

### 2.9 aai-assistant proposals. Batch D
- **No new field.** `assistant` exists. `AssistantBuilder::staff_limits` defaults are fine.
- **Execution:** an accepted `StaffAction` runs through `admin_*` methods as the accepting human, then `record_staff_outcome` (PROPOSALS_WIRING.md §3). `RaiseBudget` → `budget_set_cap` once §2.4 has migrated the company field; until then → `update_company(monthly_budget_usd)`.
- **Schedule:** `review_company` daily per company, as a starter automation, plus a "Review this company" button.
- **Events:** `StaffProposalCreated`.

### 2.10 aai-checkup. Batch D
- **No field.** `AppCore::checkup(&CheckupConfig)` calls `run_checkup(&db, ..)`. Store the config under the settings key `checkup.config`.
- **Fixes:** `checkup_apply_fix` dispatches to existing `admin_*`, `backup_create`, `mcp_set_tool_approval` and `skill_package_set_enabled`. Hide `revoke_bridge_peer`: no command exists.
- **Event:** optional `CheckupCompleted`.

### 2.11 aai-undo. Batch A (tool hook); Batch D (commands)
- **Field** `undo: aai_undo::Undo`, built with `Undo::new(&db, UndoConfig::new(data_dir.join("undo"), vec![workspaces.clone()]))` (`lib.rs:58`, `types.rs:25`).
- **aai-tools `builtin/fs.rs`:** `ToolContext` gets `Option<Arc<dyn PreWriteHook>>`. Call `snapshot_before_write` before `fs.write/edit/delete/move` and `record_after_write` after. A failed snapshot refuses the write.
- **Workforce:** call `finish_run` at run end.
- **Retention:** run `prune` at startup and daily, as part of the 1 h housekeeping tick (§2.24).
- **Audit and events:** each `RestoreRecord` goes to the security audit as `files.restore`. Event `FilesRestored`.

### 2.12 aai-bundle. Batch D
- **Field** `bundle: aai_bundle::BundleServices` (from `org`, `skills`, `automation`, `mcp`).
- **AppState:** `bundle_plans: Mutex<HashMap<Uuid, ImportPlan>>`. `ImportPlan` is not `Deserialize` on purpose.
- **Audit:** `bundle_imported` / `bundle_exported` in the security audit.
- **Stop/pause:** imports create everything paused, disabled or offline.

### 2.13 aai-digest. Batch D
- **Field** `digest: aai_digest::DigestReader`, built with `DigestReader::new(&db)`.
- **UI:**
  - the Home "Today" panel uses `digest_today`;
  - the status bar badge uses `digest_badges` (replaces `pending_approvals + reviewing_tasks`);
  - refresh on events, no polling.

### 2.14 aai-runreport. Batch D
- **No field.**
- **Workforce:** at a run's terminal status, `aai_runreport::build(&db, run)`. Then `result.evidence.extend(report.check_evidence())` and `completion_report.get_or_insert_with(..)`, and post `to_markdown()` as a task comment. This is a Batch A edit in aai-workforce.
- **Command:** `run_report`.

### 2.15 aai-jobs. Batch B
- **Field** `jobs: aai_jobs::JobLibrary`, built with `JobLibrary::new(&db)` (`store.rs:84`).
- **Hire:** `Recruiter::evaluate` / `execute(.., Some(Approver::Owner))`, only from `job_hire_confirm`. After the hire:
  - `employee_change_manager` when a manager was chosen;
  - `staffing.save_chain([try account, ask_owner])`;
  - keep `stated_purpose` for `AnalysisAuthorisation::record` on the first task.
- **Planner:** `StaffingGap::suggested_profile`, an aai-planner change that can wait.
- **Assistant:** `HireEmployee.profile_id`, an aai-assistant change. Needed for suggested hires (see §7, H8).

### 2.16 aai-retools, aai-codeindex, aai-researchkit (tools only). Batch A
In `assemble`, after `register_workforce_tools` and before `Arc::new(registry)` (lib.rs ~L284-299):
```rust
std::fs::create_dir_all(&workspaces)?;
aai_retools::register_re_tools(&mut registry, &[workspaces.clone()])?;            // re.* , perm re.analyze
aai_codeindex::register_code_tools(&mut registry, &[workspaces.clone()], data_dir.join("codeindex"))?; // code.*
aai_researchkit::register_research_notebook(&mut registry, &db)?;                   // research.notebook
```
`aai-workforce/src/tools.rs` `role_permissions`: add
`"re.analyze" => &["re.analyze"]` and the codeindex and researchkit `perm::*`
grants. No commands and no ticks. The registry gatekeeper applies the stop.

### 2.17 aai-reposync. Batch C
- **Field** `repo_sync: Arc<aai_reposync::RepoSync>`, built with `RepoSync::new(&db, git.clone(), Arc<AppSyncGuard>, Arc<TaskServiceRebaseTasks>)` (`service.rs:74`).
- **`AppSyncGuard` (in `crates/aai-app/src/repos.rs`):**
  - `emergency_stopped` → `is_stopped()`;
  - `employee_paused` → `org.is_paused`;
  - `worktree_busy` → `work::WorkState` active runs;
  - `push_needs_approval` / `request_push_approval` → company `ApprovalPolicy` + approvals inbox;
  - `notify_owner` → `notifications`;
  - `retarget_pull_request` → `RetargetResult::Unsupported` until aai-git gains `update_pull_request_base`.
- **Tick:** `repo_sync.tick(now)` every **60 s**. Bounded by `max_repos_per_tick`; returns at once while stopped.
- **Workforce (Batch A):**
  - `agent_work_base` at worktree creation;
  - `branch_permission` before every agent push.
- **aai-git API gaps:** the nine items in reposync/WIRING.md are owned by aai-git. None blocks the first wiring.

### 2.18 aai-ciwatch. Batch C
- **Field** `ci_watch: Arc<aai_ciwatch::CiWatcher>`, built with `CiWatcher::new(pool, StoredAccountClients::new(pool, git_tokens), TaskServiceSink::new(tasks, pool), AppOwnerNotifier, AppWorkGate, RepoSyncSelection::new(pool))` (`watcher.rs:59`).
- **Tick:** `ci_watch.tick(now)` every **60 s**. A concurrent call returns `busy`.
- **Stop/pause:** `AppWorkGate` → `is_stopped()` and `org.is_paused`.
- **Events:** `CiStatusChanged` when a tick changes a PR's state or creates a fix task.

### 2.19 aai-projectkit. Batch C
- **Fields:**
  - `projects: aai_projectkit::ProjectStore` (`ProjectStore::new(&db)`);
  - `installs: aai_projectkit::install::InstallService` (`InstallService::new(&db, AppAssignees, AppInstallTasks, AppInstallNotifier)`);
  - `dismissals: Arc<DismissalBook>` (in memory, per session);
  - `build_gate: BuildGate`.
- **Hooks:**
  - detection on select-for-agents and after a reposync base move: `read_git_facts` → `detect_project` (`spawn_blocking`) → `save_profile` / `save_detected_plan`;
  - Batch A: `RunPreparer` for the rules pack, pre-push checks, `validate_commit_message`;
  - Batch A, aai-tools gatekeeper: `use_preapproval` before a `shell.run` hold.
- **Events:** `ProjectDetected`, `PrereqMissingChanged`, `PrereqInstallStatus`, which the prereq popup's `refreshKey` reacts to.
- **Tick:** none (no timer probes, rule 10).

### 2.20 aai-extagent. Batch B (connect, store); Batch A (runner)
- **Fields:**
  - `ext_agents: aai_extagent::ExtAgentStore` (`ExtAgentStore::new(db.clone())`, `store.rs:84`);
  - later `ext_runner: ExternalRunner::new(store, Arc<AppLaunchGate>, secrets)` (`runner.rs:124`).
- **`AppLaunchGate`:** stop flag, `org.is_paused` (company and employee), employee permission, company `ApprovalPolicy` (`policy.rs:29`).
- **Built-in specs:** the specs for the agents the user requires (`docs/integrations/MUST_SUPPORT.md`):

  | Agent | Spec |
  |---|---|
  | Claude | Claude Code, vendor login allowed |
  | Antigravity | `agy`, vendor login allowed; Gemini subscription users go here |
  | Gemini | API key (gateway) |
  | DeepSeek | API key |
  | Mistral | API key (plan allowance) |
  | Freebuff | vendor login **not allowed** (terms forbid unattended use) |
  | Muse Spark | unclear, and missing from `ProviderKind`: **blocker, ask Meta** |

  Ship the specs as data in aai-extagent, seeded on startup and never overwriting owner edits.
- **Stop:** the runner kills the Job Object on the stop flag. Hook it into `set_emergency_stop` through `RunCancellation`.
- **Event:** `ExternalAgentStatusChanged` after login or status changes.

### 2.21 aai-notify. Batch D
- **Not on AppCore** (desktop concern). The `AppState` fields:
  - `notify: Mutex<aai_notify::NotifyPolicy>` (`NotifyPolicy::new(load_prefs(..))`);
  - `focus: Mutex<FocusState>`.
- **Dependencies (owner approval needed):** `tauri-plugin-notification = "2"` and `aai-notify` in `src-tauri/Cargo.toml`, plus `.plugin(tauri_plugin_notification::init())`. **Grant no `notification:*` permission to the webview.**
- **Inputs:**
  - `NotificationService::subscribe()`;
  - bus `EmergencyStop` and `Budget*`;
  - a digest poll for new attention items;
  - `checkup` missing tools.
- **Tick:** flush every **30 s** (`NotifyPolicy::flush`) and set the taskbar badge from `digest.badges()`.
- **Focus:** update on `WindowEvent::Focused`.

### 2.22 aai-ownerlink. Batch D
- **Field** `owner_link: Arc<aai_ownerlink::OwnerLink>`, built with `OwnerLink::new(pool, secrets, Arc<TelegramFactory>, Hooks{decisions, stop, audit}, SystemClock, LinkConfig::default())`. The runner `aai_ownerlink::spawn(link)` goes in `setup`; keep its `RunnerHandle` in `AppState` and shut it down on Exit.
- **Hooks:**
  - `EmergencyStop::engage` → `core.set_emergency_stop(true)` + `security.record_emergency_stop`;
  - `AuditSink` → `AuditEntry::custom`;
  - `DecisionSink` → `Refused` until aai-security adds `owner_channel_actor` (§1.9).
- **Feeds:**
  - `link.notify(Notice::Approval)` where approvals are held (the tool registry approval event);
  - `approval_closed` on decide;
  - `Notice::TaskFinished` and `Notice::Budget`.
- **UI:** Settings > Integrations ("Telegram phone approvals"; "AmericanAI phone app": not available, greyed out). This is an integration the owner sets up; no phone app now.
- **Event:** `OwnerLinkStatusChanged`.
- **Stop:** `/stop` engages the stop; release is desk-only.

### 2.23 aai-gateway profiles. Batch B
- **Local detection:** `aai-app/src/local.rs` `probe_all_local` → `local_detect::detect(&LoopbackClient::new()?)` (LOCAL_WIRING.md). No new command; `local_probe_all` keeps its name, with a new return shape (see §7).
- **Provider kinds:** the catalogue has 45 `ProviderKind`s. The UI unions have 20 (§7, P1).
- **Bedrock:** no wiring note. Treat Bedrock as "adapter not ready" in the UI until its owner writes one.

### 2.24 Ticks summary (all spawned from `src-tauri/src/lib.rs` `setup`, after `start_automation`)

| Tick | Interval | Call | Skips while |
|---|---|---|---|
| resource watch (exists) | 30 s | `resume_waiting_if_resources_changed` + budget period rollover | – |
| repo sync | 60 s | `repo_sync.tick(now)` | stopped (inside crate) |
| CI watch | 60 s | `ci_watch.tick(now)` | stopped (inside crate) |
| owner link | own loop | `aai_ownerlink::spawn` | off, paused, unpaired |
| notify flush + badge | 30 s | `NotifyPolicy::flush`, `badge_suggestion` | – |
| housekeeping | 1 h | `undo.prune(retention)`, `grants` expiry, `assistant.expire_staff_proposals()` | – |
| automation health | engine | nothing new (pre-check backoff is inside the engine) | – |

Implement them as one `AppCore::spawn_background(BackgroundConfig)` in a new
`crates/aai-app/src/background.rs`, so `src-tauri/src/lib.rs` gets one line
and the four batches do not edit `setup`.

---

## 3. Master command table

Every row needs:
- a line in `commands.list`;
- `allow-<name with - for _>` in `capabilities/default.json`, at the same position;
- `commands::<module>::<name>,` in `generate_handler!`.

Naming rule used to resolve mismatches: **backend WIRING name, except where
the UI name is clearer and the WIRING says "suggested"**. Rejected names are
listed so nobody re-introduces them.

Abbreviations:
- **A** = human actor from `state.owner.current().await?.actor()`.
- **HA(x)** = that crate's own `HumanActor::new(user_id, session_id)`.

### 3.1 Model catalogue: module `commands/model_catalog.rs`. Batch B

| Command | Crate method | Args → return | UI adapter fn | Rejected names |
|---|---|---|---|---|
| `catalog_search` | `CatalogStore::search` | `query: ModelQuery` → `ModelPage` | `modelCatalogApi.search` | |
| `catalog_get` | `get` | `key: ModelKey` → `CatalogEntry` | provider-dashboard `listAccounts` (limits) | |
| `catalog_listing_status` | `listing_statuses` | – → `Vec<ScopeListingStatus>` | `modelCatalogApi.listingStatus` | per-scope `listing_status(scope)` |
| `catalog_refresh` | aai-app `refresh_catalog`: `discover` + `sync` per enabled account | – → `RefreshResult{outcomes:[{scope,outcome:SyncOutcome}]}` (new struct in aai-app) | `modelCatalogApi.refresh` | |
| `catalog_add_manual` | `add_manual` (+ `Gateway::add_manual_model` for account scope) | `scope: Scope, model: ManualModel` → `CatalogEntry` | `addManualModel` | |
| `catalog_edit` | `edit_model` | `key, patch: ManualPatch` → `CatalogEntry` | `editManualModel` | |
| `catalog_reset_capability` | `reset_capability` | `key, capability` → `CatalogEntry` | (new, optional) | |
| `catalog_remove_manual` | `remove_manual` | `key` → `()` | `removeManualModel` | |
| `catalog_set_settings` | `update_settings` | `key, patch: SettingsPatch` → `CatalogEntry` | `setFavourite`, `setEnabled`, `setLimits`; provider-dashboard `setModelLimits` | `catalog_settings` (WIRING) |
| `catalog_set_price` | `set_price` | `key, price: Option<PriceInput>` → `CatalogEntry` | (provider dashboard, later) | |
| `catalog_set_tier` | `set_access_tier` | `key, tier: TierInput` → `CatalogEntry` | (provider dashboard, later) | |

### 3.2 Agents tab (provider dashboard + subscription login): `commands/ext_agents.rs`. Batch B
Existing commands reused unchanged: `provider_catalog`, `accounts_list`,
`account_add`, `account_update`, `account_remove`, `account_reset_health`,
`models_list`, `models_discover`, `model_set_overrides` and `usage_summary`.
Balance and rate limits are stubbed **in the adapter**
(`{kind:"not_available"}`, `{source:"none",...}`); there are no commands for them.

| Command | Crate method | Args → return | UI adapter fn |
|---|---|---|---|
| `ext_agents_list` | `ExtAgentStore::list_specs` + `connect::detect` + `connection_status` | – → `Vec<ExtAgentView{stored, detection, status}>` | `providerDashboardApi.listExternalAgents` |
| `ext_agent_save` | `save_spec` | `spec: ExternalAgentSpec` → `StoredSpec` (A; owner only) | `addSubscription` (subscriptions never go through `addAccount`) |
| `ext_agent_set_enabled` | `set_enabled` | `id: String, enabled: bool` → `()` (A) | `updateAccount` |
| `ext_agent_remove` | `delete_spec` | `id` → `bool` (A) | `removeAccount` |
| `ext_agent_status` | `connect::connection_status(spec, secrets)` | `id` → `ConnectionStatus` | `vendorLoginStatus` |
| `ext_agent_open_login` | `connect::open_login_window(spec)` | `id` → `u32` (pid; returns immediately) | `startVendorLogin` (contract change, §7) |
| `ext_agent_approvals` | `pending_approvals` | – → `Vec<ApprovalRecord>` | Reviews page (later) |
| `ext_agent_decide` | `decide` | `id, approve: bool` → `ApprovalRecord` (A) | Reviews page (later) |

Rejected: a `vendor_login` value sent to `account_add`. The gateway refuses it ("requires an API key", `gateway.rs:142`).

### 3.3 Staffing, fallback editor and company wizard: `commands/staffing.rs`. Batch B

| Command | Crate method | Args → return | UI adapter fn | Rejected names |
|---|---|---|---|---|
| `staffing_get_chain` | `chain(employee)` + org lookup | `employee_id` → `ChainContext{employee:{id,name,role_label}, chain, version}` | `fallbackChainApi.getChain` | |
| `staffing_save_chain` | `save_chain` / `save_chain_for_many` | `employee_id, chain: Chain, scope: "employee"\|"company", expected_version: Option<i64>` → `SaveResult` (A) | `saveChain` | |
| `staffing_propose_chain` | `propose_chain` | `employee_id` → `ChainProposal` | `proposeChain` | |
| `staffing_check_chain` | `eligibility_report` | `employee_id, chain` → `EligibilityReport` | `checkEligibility` (editor) | `staffing_check_eligibility` (README), which is too close to `staffing_eligibility` |
| `staffing_model_options` | `model_options(pool)` | – → `Vec<ModelOption>` | `listModels` | reusing `models_list` (README step 2: it lacks staffing tiers) |
| `staffing_chain_history` | `chain_history` | `employee_id` → `Vec<StoredChain>` | (undo, later) | |
| `staffing_revert_chain` | `revert_chain` | `employee_id, to_version, expected_version` → `StoredChain` (A) | (later) | |
| `staffing_eligibility` | `eligibility_for(subject, pool)` | `employee_id` → `Vec<ModelEligibility>` | Employee page model list | |
| `staffing_list_tiers` | `list_tiers` | – → `Vec<TierAssignment>` | model catalogue tier column (later) | |
| `staffing_set_tier` | `set_tier` | `provider, model_id, tier, note` → `TierChange` (A) | | |
| `staffing_tier_history` | `tier_history` | `provider, model_id` → `Vec<TierChange>` | | |
| `staffing_suggest_tiers` | `suggest_tiers(pool, reviews)` | – → `Vec<SuggestionRow>` | | |
| `staffing_get_requirements` / `staffing_set_requirements` | `requirements` / `set_requirements` | – / `reqs` → `Requirements` | | |
| `staffing_get_family_hints` / `staffing_set_family_hints` | `family_hints` / `set_family_hints` | → `Vec<FamilyHint>` | | |
| `staffing_get_suggest_rules` / `staffing_set_suggest_rules` | `suggest_rules` / `set_suggest_rules` | → `SuggestRules` | | |
| `staffing_grant_override` | `grant_override` | `employee_id, provider, model_id, reason` → `UnratedOverride` (A) | | |
| `staffing_revoke_override` | `revoke_override` | `employee_id, override_id, reason` → `()` (A) | | |
| `staffing_list_overrides` | `overrides_of` | `employee_id` → `Vec<UnratedOverride>` | | |
| `staffing_connected_pool` | `AppPool::build` + `with_tiers(tier_book)` | – → `ConnectedPool` | `companyWizardApi.listConnectedPool` | |
| `staffing_check_draft_chain` | `eligibility_report` with a synthetic subject | `position: Position, chain: Chain` → `EligibilityReport` | `companyWizardApi.checkEligibility` | `staffing_check_draft_eligibility`, `staffing_eligibility_report_for_position` |
| `staffing_propose_draft_chain` | `propose_chain` with a synthetic subject; boss block first | `position, boss: BossChoice` → `ChainProposal` | `companyWizardApi.proposeChain` | `staffing_propose_for_position` |
| `staffing_get_boss_setup` / `staffing_set_boss_setup` | `boss_setup_mode` / `set_boss_setup_mode` | `company_id` [, `mode`] → `BossSetupMode` (A on set) | company settings | |
| `staffing_list_boss_proposals` | `boss_proposals` | `company_id` → `Vec<BossProposal>` | owner inbox (later) | |
| `staffing_decide_boss_proposal` | `decide_boss_proposal` | `proposal_id, approve, note` → `BossProposal` (A) | | |
| `staffing_reset_boss_retries` | `reset_boss_retries` | `employee_id` → `()` (A) | | |
| `company_create_with_boss` | aai-app `create_company_with_boss`: `admin_create_company[_from_template]` → hire CEO if blank → `save_chain` (real CEO id) → `set_boss_setup_mode` → audit | `request: CreateCompanyRequest` → `CreatedCompany` (A) | `companyWizardApi.createCompany` | |

### 3.4 Router fallback: `commands/router.rs`. Batch B

| Command | Crate method | Args → return | UI adapter fn |
|---|---|---|---|
| `router_fallback_status` | `Router::fallback_status` | `employee_id` → `Option<FallbackState>` | Employee page "On fallback since" (new `api-staffing.ts`) |
| `router_breakers` | `Router::breakers` | – → `Vec<Breaker>` | Resources page (`api-resources.ts`) |
| `router_default_chain_get` / `router_default_chain_set` | `default_fallback_chain` / `set_default_fallback_chain` | – / `chain: FallbackChain` (A) | Resources page; later replaces `fallback_order_set` |

### 3.5 Jobs and hiring: `commands/jobs.rs`. Batch B

| Command | Crate method | Args → return | UI adapter fn |
|---|---|---|---|
| `job_profiles_list` | `JobLibrary::list` | – → `Vec<JobProfile>` | `hireApi.listProfiles` |
| `job_profile_get` | `get` | `id` → `JobProfile` | `getProfile` |
| `job_profile_check` | `validate_spec` + `policy_flags` | `spec, company_id` → `{problems, flags: Vec<PolicyFlag>}` | (editor live check) |
| `job_profile_create` | `create` | `spec: JobSpec` → `JobProfile` (A) | `createProfile(spec, null)` |
| `job_profile_clone` | `clone_profile` then `update(id, 1, spec)` | `source_id, spec` → `JobProfile` (A) | `createProfile(spec, clonedFrom)` |
| `job_profile_update` | `update` | `id, version: i64, spec` → `JobProfile` (A) | `updateProfile` |
| `job_profile_delete` | `delete` | `id, version` → `()` (A) | `deleteProfile` |
| `job_known_tools` | `aai_jobs::tools::known_tools()` + `retools::TOOLS` | – → `{grants: Vec<String>, re_tool_ids: Vec<String>}` | replaces `STANDARD_TOOLS`/`RE_TOOLS` constants |
| `job_hire_models` | `staffing.eligibility_for` joined with the pool, plus a min-tier filter | `profile_id, company_id, department_id?` → `Vec<EligibleModel>` | `listEligibleModels` |
| `job_hire_preview` | `hire_proposal` + `Recruiter::evaluate` | `profile_id, company_id, department_id?` → `{proposal: HireProposal, decision: RecruitmentDecision}` | (optional) |
| `job_hire_confirm` | `hire_proposal(..).named()` → `evaluate` → `execute(Some(Approver::Owner))` → manager change → `save_chain` | `request: HireRequest` → `HireOutcome` (A) | `hire` |
| `job_hire_proposals_list` | `assistant.staff_proposals(StaffFilter{status: pending, company, ..})` filtered to `hire_employee` | `company_id` → `Vec<SuggestedHire>` | `listHireProposals` |
| `job_hire_proposal_decide` | accept: `job_hire_confirm` + `accept_staff_proposal` + `record_staff_outcome`; reject: `reject_staff_proposal` | `id, decision` → `HireOutcome \| ()` (A) | `decideHireProposal` |

### 3.6 Repositories, CI and project setup: `commands/{git,repo_sync,ci_watch,project_setup,prereqs}.rs`. Batch C

| Command | Crate method | Args → return | UI adapter fn | Rejected names |
|---|---|---|---|---|
| `git_accounts_list` | `GitService::list_accounts` | – → `Vec<GitAccount>` | `repositoriesApi.listAccounts` | |
| `git_connect_repository` | `Repo::clone_repo` + `GitService::connect_repository(NewConnectedRepo{defaults})` | `input: ConnectRepositoryInput` → `ConnectedRepo` (A) | `connectRepository` | |
| `repo_sync_list` | `RepoSync::list_repositories` | – → `Vec<RepoSyncView>` | `listRepositories` | `reposync_list` (UI README) |
| `repo_sync_remote_branches` | `remote_branches` | `repository_id` → `Vec<String>` | `remoteBranches` | `reposync_*` |
| `repo_sync_work_branch_preview` | `preview_work_branch` | `repository_id, to` → `WorkBranchPreview` | `previewWorkBranch` | `reposync_preview_work_branch` |
| `repo_sync_settings_set` | `set_settings` | `repository_id, patch: SettingsPatch` → `SettingsChange` (HA(reposync); audit) | `setSettings` | `reposync_set_settings` |
| `repo_sync_confirm_retarget` | `confirm_retarget` | `repository_id, branches: Vec<String>` → `RetargetConfirmation` (HA; audit) | `confirmRetarget` | |
| `repo_sync_agent_branches` | **new** `RepoSync::agent_branches` (public, no base filter) | `repository_id` → `Vec<OpenAgentBranch>` | `agentBranches` | |
| `repo_sync_stale_branches` | `stale_branches` | `repository_id` → `Vec<StaleBranch>` | `staleBranches` | |
| `repo_sync_preview` | `preview` | `repository_id` → `SyncPlan` | `previewSync` | |
| `repo_sync_now` | `sync_now` | `repository_id` → `SyncRun` (HA) | `syncNow` | `reposync_sync_now` |
| `repo_sync_history` | `history` | `repository_id, limit: u32` → `Vec<SyncRun>` | `syncHistory` | |
| `repo_sync_assign_branch` / `repo_sync_release_branch` | `assign_branch` / `release_branch` | `repository_id, branch, task_id, employee_id` / `repository_id, branch` (HA; audit) | (no UI yet) | |
| `ci_watch_status` | `CiWatcher::status_for_repository` | `repository_id` → `Vec<PrCiStatus>` | `ciStatuses` | `ciwatch_statuses` |
| `ci_watch_pr_status` | `status` | `repository_id, pr_number: u64` → `Option<PrCiStatus>` | (detail) | |
| `ci_watch_settings_get` | `store().settings` | `repository_id` → `WatchSettings` | `ciWatchSettings` (new in UI) | |
| `ci_watch_settings_set` | `set_settings` | `repository_id, settings: WatchSettings` → `()` (A checked in the command; audit) | `setCiWatchSettings` (new in UI) | |
| `project_setup_get` | `ProjectStore::profile` + `plan` + `build_settings` + `check_prerequisites` | `repository_id` → `ProjectSetupView` (new DTO in aai-app) | `projectSetup` | `projectkit_get` |
| `project_setup_detect` | §2.19 detection | `repository_id` → `ProjectSetupView` | `detectProject` | `projectkit_detect` |
| `project_plan_save` | `save_owner_plan` | `repository_id, plan: CheckPlan, revision: i64` → `PlanRecord` (A → `by`) | `saveCheckPlan` | `projectkit_save_plan` |
| `project_plan_reset` | `reset_plan` | `repository_id` → `PlanRecord` (A) | (Use detected banner) | |
| `project_build_settings_set` | `set_build_settings` then `build_settings` | `repository_id, settings: BuildSettings` → `BuildSettings` (A) | `saveBuildSettings` | `projectkit_save_build` |
| `project_prereqs_check` | `check_prerequisites` | `repository_id` → `PrereqReport` | (Check again) | |
| `project_preview_rules` | `render_rules_pack` | `repository_id` → `String` | (Employee preview) | |
| `prereqs_list_missing` | `check_prerequisites` per selected repo → `missing_prereqs` → `merge_missing` | – → `Vec<MissingPrereq>` | `prereqApi.listMissingPrereqs` | |
| `prereqs_request_install` | `InstallService::request_install` (company resolved from the repo) | `prereq_id, assignee: Assignee, accept_licence: bool` → `InstallRequest` (HA(projectkit)) | `requestInstall` | |
| `prereqs_install_status` | `status` | `request_id: Uuid` → `InstallStatus` | `installStatus` | |
| `prereqs_cancel_install` | `cancel` | `request_id` → `InstallRecord` (HA) | (Hide → Cancel, later) | |
| `prereqs_dismiss` | `DismissalBook::dismiss` | `prereq_id, until` → `()` | `dismissPrereq` | |
| `prereqs_list_assignees` | `list_assignees(company)` | `prereq_id` → `Vec<AssigneeOption>` | `listAssignees` | |
| `prereqs_open_download_page` | `recipe_for(id).fallback_url` + shell opener | `prereq_id` → `()` | `openDownloadPage` | |

Not added: `requestCleanup`, because deleting remote branches has no backend
yet (reposync/WIRING.md "aai-git API additions" #9). The UI button stays
hidden.

### 3.7 Owner safety, insight and integrations. Batch D

| Command | Module | Crate method | Args → return | UI adapter fn |
|---|---|---|---|---|
| `budget_caps` | budget.rs | `BudgetGate::caps` | `company_id?` → `Vec<Cap>` | new `api-budget.ts` (Companies / Settings) |
| `budget_status` | budget.rs | `status` | `company_id, employee_id?` → `BudgetStatus` | " |
| `budget_set_cap` | budget.rs | `set_cap` | `scope, period, limit` → `Cap` (A → `HumanActorId`; audit) | " |
| `budget_remove_cap` | budget.rs | `remove_cap` | `cap_id` → `()` (A; audit) | " |
| `budget_set_allow_unpriced` | budget.rs | `set_allow_unpriced` | `company_id, allow` → `()` (A; audit) | " |
| `budget_incidents` | budget.rs | `incidents` | `company_id?, open_only` → `Vec<Incident>` | Home / Reviews banner |
| `budget_resolve_incident` | budget.rs | `resolve_incident` | `incident_id, choice` → `Incident` (A; audit) | " |
| `grants_list` | grants.rs | `GrantPolicy::list` | `company_id, employee_id?, include_inactive` → `Vec<Grant>` (A) | Employee page |
| `grant_allow_for_run` | grants.rs | `decide_approval` + `allow_for_run` | `approval_id, note?` → `Grant` (A) | Reviews "Allow for this run" |
| `grant_create_standing` | grants.rs | `create_standing` | `approval_id, scope: ArgScope, days, note?` → `Grant` (A) | Reviews "Always allow" |
| `grant_revoke` | grants.rs | `revoke` | `grant_id, reason` → `()` (A) | Employee page |
| `grant_set_forbid_standing` | grants.rs | `set_forbid_standing` | `company_id, forbid, reason` → `()` (A) | Company settings |
| `grants_hard_refused` | grants.rs | `HARD_REFUSED` | – → `Vec<String>` | Settings > Approvals |
| `org_pause` | pauses.rs | `OrgService::pause` | `scope: PauseScope, reason` → `PauseRecord` (A; `security.require`; audit) | Employee / Department / Company header |
| `org_resume` | pauses.rs | `resume` | `scope, note?` → `PauseRecord` (A; audit) | " |
| `org_active_pauses` | pauses.rs | `active_pauses` | `company_id` → `Vec<PauseRecord>` | " |
| `org_paused_employees` | pauses.rs | `paused_employees` | `company_id` → `Vec<(EmployeeId, PauseReason)>` | org chart badges |
| `org_pause_history` | pauses.rs | `pause_history` | `company_id, limit` → `Vec<PauseRecord>` | Company settings |
| `employee_wake_rules` / `employee_wake_rules_set` | pauses.rs | `wake_rules` / `set_wake_rules` | `employee_id` [, `rules`] → `WakeRules` (A on set) | Employee > Settings |
| `company_quiet_thresholds` / `company_quiet_thresholds_set` | pauses.rs | `quiet_thresholds` / `set_quiet_thresholds` | `company_id` [, `t`] → `QuietThresholds` (A on set) | Company settings |
| `automation_health_summary` | automations.rs (existing file) | `health_summary` | `company_id?` → `HealthSummary` | `api-automations.ts` |
| `automation_health` | automations.rs | `health` | `id` → `AutomationHealth` | " |
| `automation_incidents` | automations.rs | `incidents` | `id?, open_only, limit` → `Vec<Incident>` | " |
| `automation_acknowledge_incident` | automations.rs | `acknowledge_incident` | `incident_id` → `()` (A → `HumanActor`; audit) | " |
| `automation_company_model_cap` / `automation_company_model_cap_set` | automations.rs | `company_model_runs` / `set_company_model_cap` | `company_id` [, `cap: Option<Option<u32>>`] (A; audit) | " |
| `skill_proposals_list` | skill_proposals.rs | `skill_proposals` | `filter` → `Vec<SkillProposal>` | `api-extensions.ts` |
| `skill_proposal_get` | skill_proposals.rs | `skill_proposal` | `id` → `SkillProposal` | " |
| `skill_proposal_edit` | skill_proposals.rs | `edit_skill_proposal` | `id, revision, skill_md` → `SkillProposal` (A) | " |
| `skill_proposal_approve` | skill_proposals.rs | `security.require_and_record(PackageInstall)` + `approve_skill_proposal` | `id, approval: ProposalApproval` → `SkillProposal` (A) | " |
| `skill_proposal_reject` | skill_proposals.rs | `reject_skill_proposal` | `id, reason` → `SkillProposal` (A) | " |
| `skill_save_run` | skill_proposals.rs | `save_run_as_skill` | `run_id, suggested_name` → `SkillProposal` (A) | Task / run page button |
| `skill_curator_plan` / `skill_curator_apply` | skill_proposals.rs | `curator_plan` / `apply_curator_plan` | – / `plan` (A) | Skills page |
| `skill_upkeep` | skill_proposals.rs | `skill_upkeep` | – → upkeep rows | " |
| `skill_requirements` | skill_proposals.rs | `check_requirements_for(scope, SystemHost)` | `scope` → `Vec<RequirementReport>` | Skills page, skill picker |
| `assistant_delegation_history` | assistant.rs (existing) | `delegation_history` | `company_id?, limit` → `Vec<DelegationRecord>` | `api-assistant.ts` |
| `assistant_clarifications` | assistant.rs | `clarifications` | `awaiting_only` → `Vec<Clarification>` | " |
| `assistant_choose_company` | assistant.rs | `choose_company` | `id, company_id` → `Vec<AssistantMessage>` (A) | " |
| `assistant_dismiss_clarification` | assistant.rs | `dismiss_clarification` | `id` → `()` (A) | " |
| `assistant_review_company` | assistant.rs | `review_company` | `company_id` → `StaffReview` (A) | " |
| `assistant_staff_proposals` | assistant.rs | `staff_proposals` | `filter: StaffFilter` → `Vec<StaffProposal>` | " |
| `assistant_accept_staff_proposal` | assistant.rs | `accept_staff_proposal` → execute → `record_staff_outcome` | `id, note?, enable_automation?` → `AcceptedStaffProposal` (A) | " |
| `assistant_reject_staff_proposal` | assistant.rs | `reject_staff_proposal` | `id, note?` → `StaffProposal` (A) | " |
| `checkup_run` | checkup.rs | `AppCore::checkup` | `config?: CheckupConfig` → `Report` | Settings "Safety check" |
| `checkup_apply_fix` | checkup.rs | dispatch to the existing admin calls | `fix: FixAction` → `Report` (A) | " |
| `undo_recent_runs` | undo.rs | `recent_runs` | `limit` → `Vec<UndoRun>` | Task / run page |
| `undo_changes` | undo.rs | `changes` | `run_id` → `Vec<FileChange>` | " |
| `undo_restore_run` | undo.rs | `restore_seen_run` | `run_id, seen, force` → `Vec<RestoreRecord>` (A; audit) | " |
| `undo_restore_file` | undo.rs | `restore_file` | `run_id, path, force` → `RestoreRecord` (A; audit) | " |
| `undo_set_kept` | undo.rs | `set_kept` | `run_id, kept` → `()` (A) | " |
| `bundle_export` | bundle.rs | `BundleServices::export` | `company_id` → `{json, notes}` (A; audit) | Companies "Export setup" |
| `bundle_preview` | bundle.rs | `preview_text` → store the plan | `json` → `{plan_id, plan}` (A) | Companies "Import setup" |
| `bundle_set_value` / `bundle_exclude` / `bundle_rename` | bundle.rs | `plan.set_value` / `exclude` / `set_company_name` | `plan_id, ...` → `ImportPlanView` (A) | " |
| `bundle_apply` | bundle.rs | `apply(plan, HumanActor)` | `plan_id` → `ApplyReport` (A; audit) | " |
| `digest_needs_attention` | digest.rs | `needs_attention(OWNER, now, default)` | – → `Vec<AttentionItem>` | Home Today panel |
| `digest_badges` | digest.rs | `badges` | – → `Badges` | status bar, rail |
| `digest_today` | digest.rs | `today` | `date: String, utc_offset_minutes: i32` → `TodayDigest` | Home Today panel |
| `run_report` | runs.rs | `aai_runreport::build` | `run_id` → `RunReport` | Run page (`/agents/:runId`) |
| `notify_prefs_get` / `notify_prefs_set` | notify.rs | `load_prefs` / `save_prefs` | – / `prefs: NotifyPrefs` (A) | Settings > Notifications |
| `notify_focus` | notify.rs | `FocusState::set` | `screen, id?` → `()` | AppShell route-change effect |
| `ownerlink_status` | ownerlink.rs | `status` | – → `StatusView` | Settings > Integrations |
| `ownerlink_setup` | ownerlink.rs | `enable(token)` | `token` → `StatusView` (A) | " |
| `ownerlink_pair` | ownerlink.rs | `begin_pairing` | – → `PairingCode` (A) | " |
| `ownerlink_cancel_pairing` | ownerlink.rs | `cancel_pairing` | (A) | " |
| `ownerlink_unpair` | ownerlink.rs | `unpair` | (A) | " |
| `ownerlink_pause` / `ownerlink_resume` | ownerlink.rs | `pause` / `resume` | (A) | " |
| `ownerlink_test` | ownerlink.rs | `send_test` | (A) | " |
| `ownerlink_disable` | ownerlink.rs | `disable(confirmed)` | `confirmed: bool` (A) | " |
| `ownerlink_events` | ownerlink.rs | `events(limit)` | `limit: i64` → `Vec<StoredEvent>` | " |

**Totals:**
- catalogue: 11;
- agents tab: 8;
- staffing and wizard: 30 (counting the get/set pairs as two);
- router: 4;
- jobs: 13;
- repositories, CI, project setup and prereqs: 32;
- Batch D: 80.

That is about **178 new commands**, so `commands.list` grows from 170 to about 348.

**Required test edits:**
- `frontend_assistant_commands_match_the_command_list`: `assert_eq!(listed.len(), 8)` becomes **16**, and `ASSISTANT_COMMANDS` in `apps/desktop/src/lib/api-assistant.ts` gains the 8 new names.

---

## 4. New event kinds

Append **at the end** of `EventKind` (`crates/aai-core/src/event.rs`, after
`NotificationCreated`) and of `EVENT_KINDS` (`apps/desktop/src/lib/api.ts`),
in this order, in **one commit** (Batch A, Tier 0). The order test compares
positions.

| # | Rust variant | TS string | Published by | `events.ts` BY_KIND query prefixes to refresh |
|---|---|---|---|---|
| 1 | `BudgetWarning` | `budget_warning` | aai-app budget hook | `budget`, `home` |
| 2 | `BudgetBlocked` | `budget_blocked` | " | `budget`, `home`, `agents` |
| 3 | `BudgetIncidentResolved` | `budget_incident_resolved` | budget commands | `budget`, `home` |
| 4 | `WorkPaused` | `work_paused` | pause commands | `team`, `employees`, `companies`, `agents` |
| 5 | `WorkResumed` | `work_resumed` | " | same |
| 6 | `GrantCreated` | `grant_created` | grants commands | `grants`, `reviews` |
| 7 | `GrantRevoked` | `grant_revoked` | " | `grants` |
| 8 | `CatalogModelsAdded` | `catalog_models_added` | `refresh_catalog` | `catalog`, `models`, `staffing` |
| 9 | `StaffingChanged` | `staffing_changed` | staffing commands, boss tool | `staffing`, `employees` |
| 10 | `BossProposalCreated` | `boss_proposal_created` | boss tool | `staffing`, `home` |
| 11 | `StaffProposalCreated` | `staff_proposal_created` | assistant review | `assistant`, `home` |
| 12 | `FilesRestored` | `files_restored` | undo commands | `undo`, `tasks` |
| 13 | `RepoSynced` | `repo_synced` | reposync tick / sync_now | `repositories` |
| 14 | `RepoSyncConflict` | `repo_sync_conflict` | reposync (rebase task created) | `repositories`, `tasks` |
| 15 | `CiStatusChanged` | `ci_status_changed` | ciwatch tick | `repositories`, `tasks` |
| 16 | `ProjectDetected` | `project_detected` | projectkit detection | `repositories` |
| 17 | `PrereqMissingChanged` | `prereq_missing_changed` | prereq check / install completion | `prereqs` (prereq popup `refreshKey`) |
| 18 | `PrereqInstallStatus` | `prereq_install_status` | `InstallService` notifier | `prereqs` |
| 19 | `ExternalAgentStatusChanged` | `external_agent_status_changed` | ext_agent commands / login poll | `accounts`, `ext-agents`, `staffing` |
| 20 | `OwnerLinkStatusChanged` | `owner_link_status_changed` | ownerlink hooks | `settings` |
| 21 | `CheckupCompleted` | `checkup_completed` | `checkup_run` | `checkup`, `home` |

Notes:
- Skills keep `SettingsChanged` with `payload.subsystem == "skills"`.
- Automation incidents keep `WorkflowFailed`, whose payload gained the incident fields. Router switches keep `ModelFallback` and `AccountHealthChanged` (`source: "router_breaker"`).
- After adding the variants, run `cargo check --workspace`. Any exhaustive `match` on `EventKind` fails there and needs an arm. Candidates: `crates/aai-comms/src/notification/mapping.rs`, `crates/aai-app/src/activity.rs`, `crates/aai-app/src/resources.rs`, `crates/aai-assistant/src/follow.rs`.
- Add the new kinds to `aai-analytics/src/activity.rs` string matching only if they should count as incidents (budget_blocked: yes).
- `events.test.ts` needs nothing new as long as BY_KIND entries do not drop `activity`, which is always added.

---

## 5. Routes and nav entries

The run pages already own `/agents`, and three crates build `/agents/{run}`
links. Moving the run pages is a 13-file churn plus three crate changes, so
**the run pages stay at `/agents`**. Changes:
- the existing nav area `agents` is relabelled **"Runs"**;
- the user's "Agents" tab (connections) gets path **`/connections`** with label **"Agents"**.

| UI folder | Mount point | File(s) changed | Nav (`app/nav.ts`) |
|---|---|---|---|
| provider-dashboard (Agents tab) | route `/connections` → `<ProviderDashboard api={providerDashboardApi} onOpenFallback=… onInstallPrereq=… onChanged=…/>`; `/accounts` → `<Navigate to="/connections" replace/>` | `routes.tsx` | Replace area `accounts` with `{id:"connections", path:"/connections", label:"Agents", hub:"resources", keywords:"providers api keys subscription sign in claude gemini antigravity deepseek mistral"}`. Relabel `agents` → "Runs". Keep `local` (Local AI) beside it. |
| model-catalog | route `/models/catalog` → `<ModelCatalog api={modelCatalogApi}/>` | `routes.tsx` | new area `{id:"model-catalog", path:"/models/catalog", label:"Model catalogue", hub:"resources"}`. Once the catalogue covers overrides, `/models` redirects there. |
| fallback-blocks | tab "Models and fallback" on `features/organisation/EmployeePage.tsx`: `<FallbackChainEditor api={fallbackChainApi} employeeId={id} onSaved=…/>` | `EmployeePage.tsx` | none (README option A) |
| company-wizard | route `/companies/new` → `<CompanyWizard api={companyWizardApi} onOpenAgents={() => navigate("/connections")} …/>`; the "New company" button in `features/companies/CompaniesPage.tsx` navigates there. Remove `CreateCompanyDialog` once the wizard covers templates. | `routes.tsx`, `CompaniesPage.tsx` | none (sub-route of `companies`). `onOpenAgents` must point at `/connections`, not the README's `/agents`. |
| hire-from-profile | "Hire from a job" button + `<HireDialog>` and `<SuggestedHiresPanel>` on `features/organisation/OrgPage.tsx`; `<JobProfilesManager>` at route `/employees/jobs` | `OrgPage.tsx`, `routes.tsx` | new area `{id:"job-profiles", path:"/employees/jobs", label:"Job profiles", hub:"company"}`. `areaForPath` uses the longest prefix, so `/employees/jobs` wins over `/employees/:employeeId`. Check that the route order puts `/employees/jobs` before `/employees/:employeeId`. |
| prereq-popup | once in `app/AppShell.tsx`, next to `<Toasts/>`, only when `hasBackend()` and outside the lock screen: `<PrereqPopup api={prereqApi} refreshKey={prereqEvents}/>` | `AppShell.tsx` | none |
| repositories | route `/repositories` → `<RepositoriesScreen api={repositoriesApi}/>` | `routes.tsx` | area `repositories`: `status: "planned"` → `"live"` |
| (no folder) Integrations: Telegram | section in `features/settings/SettingsPage.tsx` | `SettingsPage.tsx` | add keywords "telegram phone approvals integrations" to `settings` |
| (no folder) Safety check, Notifications | sections in `SettingsPage.tsx` | `SettingsPage.tsx` | |

The command palette (`app/CommandPalette.tsx`) builds from `NAV_AREAS`, so
the new areas appear automatically. Verify `palette.test.ts` after the
relabel.

Adapters, one module-level object each so its identity is stable:

| File | Exports |
|---|---|
| `lib/api-model-catalog.ts` | `modelCatalogApi` |
| `lib/api-provider-dashboard.ts` | `providerDashboardApi` |
| `lib/api-staffing.ts` | `fallbackChainApi`, `staffingApi` |
| `lib/api-company-wizard.ts` | `companyWizardApi` |
| `lib/api-jobs.ts` | `hireApi` |
| `lib/api-repositories.ts` | `repositoriesApi` |
| `lib/api-prereqs.ts` | `prereqApi` |
| `lib/api-budget.ts`, `lib/api-safety.ts` | Batch D: budget, grants, pauses, undo, checkup, bundle, digest, ownerlink, notify |

---

## 6. Migration number check

Directory: `crates/aai-storage/migrations` (embedded with `sqlx::migrate!`,
`crates/aai-storage/src/lib.rs:23`).

| # | File | Owner | Tracked in git |
|---|---|---|---|
| 0027 | task_history_origin | aai-tasks | yes |
| **0028** | **missing** | – | never existed in history |
| 0029 | bridge_offloads | aai-workforce (bridge_work.rs) | **untracked** |
| 0030 | assistant | aai-assistant | yes |
| 0031 | indexes | storage / performance | yes |
| 0032 | task_search | aai-tasks | **untracked** |
| 0033 | budgets | aai-budget | untracked |
| 0034 | standing_grants | aai-security grants | untracked |
| 0035 | router_fallback | aai-router | untracked |
| 0036 | skill_proposals | aai-skills | untracked |
| 0037 | automation_health | aai-automation | untracked |
| 0038 | pauses | aai-org | untracked |
| 0039 | file_snapshots | aai-undo | untracked |
| 0040 | assistant_proposals | aai-assistant | untracked |
| 0041 | model_catalog | aai-models | untracked |
| 0042 | staffing | aai-staffing | untracked |
| 0043 | job_profiles | aai-jobs | untracked |
| 0044 | repo_sync | aai-reposync | untracked |
| 0045 | project_profiles | aai-projectkit | untracked |
| 0046 | ci_watch | aai-ciwatch | untracked |
| 0047 | owner_link | aai-ownerlink | untracked |
| 0048 | research_notebook | aai-researchkit | untracked |
| 0049 | external_agents | aai-extagent | untracked |
| (0050) | notify_prefs | aai-notify WIRING mentions it as **unused** | does not exist; keep it that way, prefs live in `settings` |

Findings:
- **No duplicate numbers. One gap: 0028.** sqlx does not require contiguous versions, so the gap is harmless. Do not fill it later: a new 0028 would run out of order on existing databases.
- **Out-of-order risk:** 0029 and 0032 are untracked while 0030 and 0031 are committed. A database migrated with the committed tree has 0030 and 0031 and will later apply 0029 and 0032 after them. sqlx applies any unapplied version, and both are additive (new table and new index table), so this should work. **Check it once:** build a DB at HEAD (`git stash` not needed; use a worktree at HEAD), open it with the working tree's `Db::open`, and run `cargo test -p aai-storage migrations_apply_to_fresh_file_database` plus an "upgrade from HEAD" test.
- Every new table is created by its owning crate's migration and nothing else. `aai-checkup`, `aai-digest`, `aai-runreport` and `aai-notify` add none; `aai-codeindex` stores JSON files.
- The **next free number is 0050**. Reserve 0050+ through the integration lead (Batch A) to avoid two agents both taking 0050. Likely candidates:
  - `model_usage.run_id` (runreport known limit);
  - `model_usage(employee_id, at)` index (budget known limit);
  - staffing per-employee `min_tier` (§7, H6);
  - suggested-hire `profile_id` if stored outside assistant proposals.

---

## 7. Type mismatches (UI `types.ts` against backend serde)

Fix column:
- **UI** = change `types.ts` / `logic.ts`.
- **BE** = backend change.
- **AD** = conversion in the adapter or command.

### 7.1 fallback-blocks (aai-staffing)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| F1 | `ChainContext` | `{employee:{id,name,role_label}, chain}` | `chain()` → `Option<StoredChain>` with `version` (`chain.rs:224`) | AD: command builds `role_label` from `Position`; add `version: number\|null` to UI `ChainContext` and send it back as `expected_version` |
| F2 | `saveChain` result | `SaveResult` | `save_chain` → `StoredChain`; rejection = `Err(ChainRejected(Vec<ChainProblem>))` | AD: `Ok` → `{saved:1, skipped:[]}`. BE: add `problems?: ChainProblem[]` to `ApiError` (`src-tauri/src/error.rs`) so blocks are highlighted by `step_id` |
| F3 | scope `"company"` | one call | `save_chain_for_many(&[StaffingSubject])` | AD: command builds the subjects for the whole company |
| F5 | `listModels` source | README: registry `ModelEntry` | `model_options(pool)` (`chains.rs:46`) | Use `staffing_model_options`; fix README step 2 |
| F6 | `no_route` → `usage_limit` (`logic.ts:86`) | mapped | CHAIN_FORMAT.md:197: no mapping | UI: delete the case |
| F7 | duplicate Try (`logic.ts:272`) | warning, adjacent only | `validate_chain`: error anywhere; account-after-provider = loop error | UI: make both errors |
| F8 | `local` target on a non-local account | allowed | rejected in `check.rs` resolve | UI: add the check |

### 7.2 company-wizard (aai-staffing, aai-org)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| W1 | `ConnectionKind` (`types.ts:23`, also provider-dashboard `types.ts:31`) | `api_key\|vendor_login\|local` | `pool.rs:18`: `api_key\|subscription\|local` | UI: `vendor_login` → `subscription` in both folders (one name everywhere) |
| W2 | `PoolStatus` (`types.ts:35`) | `ready\|limited\|signed_out\|offline\|disabled` | `pool.rs:29`: `ready\|needs_sign_in\|limit_reached\|unavailable\|disabled` | UI: use the backend strings; treat `limit_reached` as **not** usable (`logic.ts:121`), because the backend pool excludes it |
| W3 | `ConnectedPoolItem` (flat) | `id, account_id, account_name, provider, model_id, status_message, capabilities{tools,structured_output,vision}` | `PoolEntry{connection_id, kind, connection_name, provider_name, facts{key{provider,model_id}, capabilities{..,reasoning}, price, ..}, status, tier}` | AD: flatten (`id = connection_id + ":" + model_id`). BE: add `status_message` to `PoolEntry` |
| W4 | `ConnectedPool` | `{items, checked_at}` | `{entries}` | AD: rename; add `checked_at` |
| W5 | draft chain `employee_id = "draft-ceo"` (`logic.ts:25`) | non-UUID string | `Chain.employee_id: EmployeeId` (UUID) | AD: send a nil UUID; `company_create_with_boss` rewrites it to the real CEO id before `save_chain` |
| W6 | `checkEligibility(position, chain)` | no employee | needs `StaffingSubject` | AD: synthetic subject in `staffing_check_draft_chain` |
| W7 | `poolProbeChain` (`logic.ts:140`) | probes non-ready items too | non-ready → `eligible:false` with an unrelated reason | UI: check status before verdict (`logic.ts:176-179`) or probe ready items only |
| W8 | `proposeChain(position, boss)` | boss honoured | `ProposalPrefs` has no preferred first model | AD: put the boss block first in `staffing_propose_draft_chain`; later BE: `ProposalPrefs.first` |
| W9 | `BossAssignment` (`types.ts:95`) | "which model is boss" | `boss.rs:48` `BossAssignment{hire_id, chain, reason}` (a different concept) | UI: rename to `BossChoice` |
| W10 | `BossStaffingMode` | `ask_me\|automatic\|manual` | `BossSetupMode`: `ask_me\|auto_within_rules\|off` | UI: use the backend strings (`logic.ts:302-318`, `emptyDraft`) |
| W11 | `WizardTemplate.mission` | `string\|null` | `TemplateSummary` has no `mission` | BE: add `mission` to `aai-org` `TemplateSummary` |
| W12 | `CreateCompanyRequest` | one call | none (composite) | BE/AD: `company_create_with_boss` (§3.3). Map an empty mission to `None`. Blank companies need a CEO hire. Not atomic: on a chain-save failure, report the created company with a warning instead of rolling back |
| W13 | `CreatedCompany.hired` | number | `InstantiatedCompany.employees` | AD: `employees.len()` (1 for blank) |

### 7.3 hire-from-profile (aai-jobs, aai-org, aai-retools)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| H1 | `RE_TOOLS` (`types.ts:143`) | `re.identify, re.hashes, re.headers, re.symbols, re.strings, re.hexdump, re.disassemble` | grant id `re.analyze` (`aai-jobs/src/tools.rs:22`). Real tools (`aai_retools::TOOL_IDS`): `re.identify, re.headers, re.strings, re.hexdump, re.entropy, re.diff, re.archive_list, re.tools_detect` | UI: grants list uses `re.analyze`; show the 8 tool ids as display only; better, load both from `job_known_tools`. **Today the UI flags the built-in Reverse Engineer as invalid, and its clones cannot be saved.** Also fix the stale list in `aai-jobs/WIRING.md` "Tool ids" |
| H2 | `HireOutcome` (`tag="status"`) | `hired\|use_existing\|needs_approval\|denied` | `RecruitmentDecision` (`tag="decision"`: `approved\|needs_approval\|use_existing\|denied`) + `execute` → `Employee` | AD: map in `job_hire_confirm` |
| H3 | `HireRequest.manager_id` | chosen | `RecruitmentRequest` has none | AD: `employee_change_manager` after `execute` |
| H4 | `ModelRef{provider, model_id}` | no account | chain blocks can name an account/local | UI: add `account_id` to `ModelRef`/`EligibleModel`; AD: save chain `[try account, ask_owner]` |
| H5 | `EligibleModel` (per account) | `{provider, model_id, display_name, source_label, tier, vision, local, eligible, reason}` | `ModelEligibility{model, display_name, tier, eligibility{status, reasons[{code,message}]}}` (per model) | AD: join with pool entries; `reason` = messages joined by "; " |
| H6 | per-employee min tier | expected | `StaffingSubject` has no `min_tier` | BE: add `min_tier: Option<Tier>` to `StaffingSubject` + storage (migration 0050+). Until then AD: filter `tier.at_least(min)` in `job_hire_models` |
| H7 | `createProfile(spec, clonedFrom)` | one call | `clone_profile(src, title)` copies the source and takes no spec | AD: `job_profile_clone` = clone then `update(id, 1, spec)` |
| H8 | `SuggestedHire`, `listHireProposals`, `decideHireProposal` | expected | no store | AD: back them with assistant `staff_proposals` of kind `hire_employee`. BE: add `profile_id: Option<String>` to `StaffAction::HireEmployee` (aai-assistant) |

### 7.4 model-catalog (aai-models, aai-gateway)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| M1 | `ProviderKind` (`types.ts:12-55`, also `lib/api.ts:108-128`) | closed union of 20 | 45 variants (`aai-gateway/src/catalog.rs:31-87`); note `deepinfra, sambanova, siliconflow, minimax, litellm, gpt4all` have no underscore | UI: make it `string` and take labels from `provider_catalog`. `api.ts` `Protocol` also lacks `bedrock`, `watsonx` |
| M2 | `ManualPatch`/`LimitsPatch` clear | comment says `null` cannot clear (`types.ts:233-234`, README:41, models WIRING §3) | `tristate` deserializer already applied (`types.rs:290-300`, `manual.rs:34-45`, `settings.rs:19-31`) | Docs/UI comment only: `null` clears; delete the stale notes |
| M3 | `ScopeListingStatus.status` | `ListingStatus\|null` | never null | UI: tighten (harmless) |
| M4 | `RefreshResult` | `{outcomes:[{scope,outcome}]}` | no Rust type | BE: new struct in aai-app |
| M5 | `listingStatus` | – | use `listing_statuses()` (`listing.rs:124`), not per scope | command choice |

### 7.5 provider-dashboard (aai-gateway, aai-extagent)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| P1 | `ConnectionKind` | `vendor_login` | staffing `subscription`; extagent `AuthMode::VendorLogin` | UI: `subscription` (W1). A subscription connection is an **extagent spec, not a gateway account** |
| P2 | `NewAccount` / `AccountPatch` extras (`region, azure_deployments, cloudflare_account_id, connection`) | sent | `gateway.rs:48-58` `NewAccount` has no `deny_unknown_fields`, so extra fields are **silently dropped** | AD: `region` → `base_url` from `descriptor.regions`; Cloudflare id → `base_url_template`; deployments → `model_add_manual` per name. BE (optional): `deny_unknown_fields`. **Missing BE:** no command removes a manual model from the gateway registry (needed for deployment diffs) |
| P3 | `ProviderAccount` extras (`connection, region, month_spend_usd, models`) | expected | not on `ProviderAccount` | AD: derive (region by reverse-matching `base_url`; spend from `usage_summary`; models from `models_list`) |
| P4 | `ProviderInfo` UI-only fields (`group, status_page_url, setup, balance_api, billing, connection_kinds, vendor_login`) | expected | absent; Rust has `regions, key_test, adapter_ready, plans_not_to_use` not mapped | AD: defaults per the README. UI: add `adapter_ready` (disable Add) and `plans_not_to_use` |
| P5 | `ConnectionTestResult` | `{ok, models_found, latency_ms, failure_kind, message}` | `DiscoveryReport{account_id, models_found}`; `ApiError{code,message,provider_kind,retry_after_secs}` | AD: time it client-side; `failure_kind = provider_kind`. `KeyTest::Get/MinimalChat` are never run (later BE) |
| P6 | `VendorLoginInfo.terms_url` | URL | `AuthConfig.terms_source` (free text, may be a doc section) | UI: rename to `terms_source`, render as text |
| P7 | `VendorLoginStatus.state` | `signed_in\|not_signed_in\|app_not_installed` + `account_label` | `ConnectionStatus` (tag `state`): `signed_in, not_signed_in, key_set, key_not_set, cli_missing{looked_for}, not_allowed_by_vendor_terms{mode,reason}, unknown{reason}`; no account label (by design) | UI: add `not_allowed`, `unknown`, `key_set`, `key_not_set`; map `cli_missing` → `app_not_installed`; drop `account_label` |
| P8 | `ExternalAgent` keyed by `provider` | `ProviderKind` | `Detection{agent_id, ..}` keyed by spec id | BE: optional `provider: Option<ProviderKind>` on `ExternalAgentSpec`; else AD map (`claude-code` → `anthropic`, `antigravity` → `gemini`) |
| P9 | `startVendorLogin` contract | resolves when login finishes | `open_login_window` returns the pid at once | UI: resolve immediately, then poll `vendorLoginStatus` |
| P10 | `setModelEnabled` | toggle | `model_set_overrides` replaces the whole overrides JSON (`registry.rs:97-111`) | AD: read-modify-write `ModelEntry.overrides`; also mirror to `catalog_set_settings{enabled}` |

### 7.6 repositories (aai-reposync, aai-ciwatch, aai-projectkit, aai-git)

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| R1 | `SettingsPatch.work_branch = null` (`WorkBranchPicker.tsx:130`) | "back to default" | `Option<Option<String>>` with no double-option deserializer (`model.rs:178-189`), so `null` = leave alone and the change is **silently ignored** | AD quick fix: send `""` (`settings.rs:133` maps it to `None`); BE: tristate deserializer as in aai-models |
| R2 | `BuildSettings` | `{build_dir, max_concurrent_builds, min_free_disk_gb, free_disk_gb}` | `{target_dir, max_parallel_builds, min_free_disk_gb: u32}` (`buildres.rs:21-30`) | UI: use backend names; `free_disk_gb` computed in the command; UI validation `Number.isInteger` (`logic.ts:617`) |
| R3 | `ProjectSetup` | `{profile, plan, plan_edited, build, missing_prerequisites, detected_at}`, all present | `ProfileRecord`, `PlanRecord{effective, detected, owner_edited, detected_differs, revision, ..}` (both `Option`) | BE: `ProjectSetupView` DTO in aai-app; UI: `plan_edited` → `owner_edited`, add `revision`, `detected_differs`, handle "not detected yet" (`ProjectSetupTab.tsx:43,74`) |
| R4 | `saveCheckPlan(id, plan)` → `CheckPlan` | no revision | `save_owner_plan(.., expected_revision)` → `PlanRecord` | UI: `saveCheckPlan(id, plan, revision): Promise<PlanRecord>`; reload on `Conflict` |
| R5 | `MissingPrerequisite` | `{required_version, found_version, source}` | `PrereqStatus{required, found, ok, message}` | UI: use the backend names; drop `source`; add `message`, `ok` |
| R6 | `ConnectRepositoryInput` | `{account_id, owner, name, local_path}` | `NewConnectedRepo` (not `Deserialize`, more fields) | AD: build in the command with defaults + clone |
| R7 | `CleanupRequest` | expected | none | Hide the button (no backend) |
| R8 | `agentBranches()` | all branches | only crate-private `agent_branches_on(.., base)` | BE: public `RepoSync::agent_branches` |
| R9 | CI watch settings | missing in UI | `WatchSettings{enabled, max_fix_attempts}` | UI: add type + two adapter methods |
| R10 | `listEmployees()` | flat list | no command | AD: map from `org_view` |

### 7.7 prereq-popup (aai-projectkit)

Every type matches (`install/mod.rs`). Two behaviours differ:

| # | Field | UI | Backend | Fix |
|---|---|---|---|---|
| Q1 | shown command vs run command | shows `command` | with the licence tick the run adds `--accept-package-agreements --accept-source-agreements` (`service.rs:111`) | BE: add `command_with_licence` to `MissingPrereq`; UI shows it when ticked |
| Q2 | company | not sent | `request_install` / `list_assignees` need `CompanyId` | AD: command keeps a `prereq_id → company` map from the list build |

---

## 8. Batches for four integration agents

Principle: **one agent owns each shared file**. Batch A goes first and
creates every shared-file edit for everyone: dependencies, AppCore fields,
event kinds, command registrations as stubs, routes and nav. Batches B, C
and D then touch only files they own, so they can run in parallel without
merge conflicts. A's second phase works inside `aai-workforce` / `aai-tools`,
which nobody else touches.

### Batch A: foundation and runtime hooks (integration lead)

**Phase A1 (blocking, do first, one PR):**

| File | Change |
|---|---|
| `Cargo.toml` (root) | already lists every crate; verify only |
| `crates/aai-app/Cargo.toml` | add `aai-budget, aai-undo, aai-bundle, aai-digest, aai-runreport, aai-models, aai-checkup, aai-staffing, aai-jobs, aai-retools, aai-reposync, aai-ciwatch, aai-projectkit, aai-ownerlink, aai-extagent, aai-codeindex, aai-researchkit` (all `.workspace = true`) |
| `apps/desktop/src-tauri/Cargo.toml` | path deps for the crates whose types appear in command signatures: `aai-models, aai-staffing, aai-jobs, aai-reposync, aai-ciwatch, aai-projectkit, aai-extagent, aai-budget, aai-bundle, aai-checkup, aai-digest, aai-undo, aai-runreport, aai-ownerlink, aai-notify`, plus `tauri-plugin-notification` (**needs the owner's approval**) |
| `crates/aai-app/src/lib.rs` | every AppCore field and constructor in §2: `secrets`, `git`, `git_tokens`, `catalog`, `staffing`, `jobs`, `budget`, `grants`, `undo`, `digest`, `bundle`, `repo_sync`, `ci_watch`, `projects`, `installs`, `dismissals`, `build_gate`, `ext_agents`, `owner_link`. Router built `.with_candidate_filter(..).with_cost_catalog(..)`. Tool registration for retools / codeindex / researchkit. Declare empty modules `catalog, staffing, jobs, ext_agents, repos, project_setup, safety, background` for B/C/D to fill. |
| `crates/aai-app/src/background.rs` | `spawn_background` with all ticks from §2.24 (each calls a method the owning batch implements; stub methods return `Ok(())`) |
| `crates/aai-core/src/event.rs`, `apps/desktop/src/lib/api.ts` (EVENT_KINDS only), `apps/desktop/src/lib/events.ts` | §4, all 21 kinds |
| `apps/desktop/src-tauri/src/lib.rs` | `generate_handler!` entries for **all** §3 commands; `spawn_background` and ownerlink runner in `setup`; shutdown on Exit; notification plugin; test edit (assistant count 16) |
| `apps/desktop/src-tauri/commands.list`, `capabilities/default.json` | all §3 commands, grouped under `# catalogue`, `# agents`, `# staffing`, ... comments in `commands.list`, and in the same order in the capability file |
| `apps/desktop/src-tauri/src/commands/mod.rs` | `pub mod` for every new module |
| `apps/desktop/src-tauri/src/commands/<new>.rs` | **stub bodies** with final signatures, returning `Err(CoreError::Internal("not wired yet"))`. B/C/D replace the bodies. |
| `apps/desktop/src-tauri/src/error.rs` | `From` impls / `problems` field (F2) |
| `apps/desktop/src-tauri/src/state.rs` | `AppState` fields: `bundle_plans`, `notify`, `focus`, `owner_link_runner` |
| `apps/desktop/src/lib/api-assistant.ts` | `ASSISTANT_COMMANDS` += 8 |
| `apps/desktop/src/app/routes.tsx`, `nav.ts`, `AppShell.tsx` | every §5 route, nav and popup mount, importing adapters from `lib/api-*.ts`. A creates each adapter file with the object typed by the feature's API interface. |

Exit criteria for A1:
- `cargo test -p americanai-desktop` (handler, capability and event-kind tests) passes;
- `cargo check --workspace` passes;
- `pnpm test` passes;
- every new screen renders its loading or error state from the stubs.

**Phase A2 (parallel with B, C, D). Runtime hooks, owned files only in `crates/aai-workforce/**`, `crates/aai-tools/**`, `crates/aai-app/src/adapters.rs`:**
- router `choose_for_employee`, `record_*`, `after_failure` (§2.3), and the `routing.fallback_order` migration;
- budget `reserve` / `check_within` / `settle` (§2.4);
- pause and wake in `Worker::pass` and the dispatcher (§2.6);
- `GrantCheck` in `ToolRegistry::invoke` and `end_run` (§2.5);
- undo `PreWriteHook` in `builtin/fs.rs` and `finish_run` (§2.11);
- projectkit rules-pack `RunPreparer`, pre-push checks, commit validation, `use_preapproval` (§2.19);
- reposync `agent_work_base` / `branch_permission` (§2.17);
- runreport evidence at run end (§2.14);
- boss tool `staffing.set_up_hire_models` (§2.2);
- `role_permissions` for `re.analyze` / `code.*` / `research.*`;
- `uses_model(false)` on model-free automation actions (§2.7).

### Batch B: models, agents, staffing, hiring, company creation

| Owns | |
|---|---|
| aai-app | `src/catalog.rs`, `src/staffing.rs` (pool, filter, subjects, review stats, `create_company_with_boss`), `src/jobs.rs`, `src/ext_agents.rs`, `src/local.rs` (LOCAL_WIRING) |
| commands | `model_catalog.rs`, `ext_agents.rs`, `staffing.rs`, `router.rs`, `jobs.rs`, `accounts.rs` (breaker clear) |
| UI adapters | `lib/api-model-catalog.ts`, `api-provider-dashboard.ts`, `api-staffing.ts`, `api-company-wizard.ts`, `api-jobs.ts` |
| UI folders | `features/{model-catalog, provider-dashboard, fallback-blocks, company-wizard, hire-from-profile}/**` (type fixes W*, F*, H*, M*, P*) |
| Pages | `features/organisation/EmployeePage.tsx`, `OrgPage.tsx`, `features/companies/CompaniesPage.tsx` |
| Small BE edits in other crates | aai-gateway listing hook (§1.2); aai-org `TemplateSummary.mission` (W11); aai-staffing `PoolEntry.status_message` (W3), `StaffingSubject.min_tier` (H6); aai-assistant `HireEmployee.profile_id` (H8); aai-extagent built-in specs + optional `provider` |

### Batch C: repositories and engineering

| Owns | |
|---|---|
| aai-app | `src/repos.rs` (SyncGuard, CI gate/notifier, git connect), `src/project_setup.rs` (detection, `ProjectSetupView`, prereq traits, company map) |
| commands | `git.rs`, `repo_sync.rs`, `ci_watch.rs`, `project_setup.rs`, `prereqs.rs` |
| UI adapters | `lib/api-repositories.ts`, `lib/api-prereqs.ts` |
| UI folders | `features/{repositories, prereq-popup}/**` (R*, Q*) |
| Small BE edits | aai-reposync: public `agent_branches`, tristate `work_branch`; aai-projectkit: `command_with_licence` |

### Batch D: owner safety, insight, integrations

| Owns | |
|---|---|
| aai-app | `src/safety.rs` (budget, grants, pauses, undo, checkup), `src/assistant.rs` (staff proposal execution), `src/learning.rs` (skill proposals), `src/automations/mod.rs` (import, probes, day zone), `src/bundle.rs`, `src/views.rs` (quiet level, pause badges) |
| commands | `budget.rs`, `grants.rs`, `pauses.rs`, `automations.rs`, `skill_proposals.rs`, `assistant.rs`, `checkup.rs`, `undo.rs`, `bundle.rs`, `digest.rs`, `runs.rs` (run_report), `notify.rs`, `ownerlink.rs`, `reviews.rs` (grant suggestion on approve) |
| UI | `lib/api-budget.ts`, `lib/api-safety.ts`; `features/settings/SettingsPage.tsx` (Safety check, Notifications, Integrations/Telegram); `features/home/*` (Today, digest); `features/reviews/*` (grant buttons); `features/automations/*` (health); `features/skills/*` (proposals); `features/assistant/*` |
| Small BE edits | aai-security `owner_channel_actor` (needs the security owner; until then phone decisions are refused) |

Shared-page rule:
- Batch D needs pause, wake and grants controls on `EmployeePage.tsx` and export/import and pause on `CompaniesPage.tsx`. Both pages are owned by B.
- D builds them as self-contained components (`features/safety/EmployeeSafetyPanel.tsx`, `features/safety/CompanySafetyActions.tsx`).
- B adds the one-line mount after D's PR merges.

Merge order: A1 → (A2, B, C, D in any order) → B's one-line mounts for D's
panels → final full test run.

---

## 9. Checks before and after each batch

```text
cargo check --workspace
cargo test -p aai-storage                      # migrations incl. the HEAD-upgrade check (§6)
cd apps/desktop/src-tauri && cargo test        # handler/capability/event-kind/assistant tests
cd apps/desktop && pnpm exec vitest run        # feature folders + events.test.ts + palette.test.ts
grep -c . apps/desktop/src-tauri/commands.list # must equal handler count (test does this)
```

---

## 10. Blockers and open questions

1. **Muse Spark** has no `ProviderKind` and no known login or API route
   (`docs/integrations/MUST_SUPPORT.md`). It cannot be supported until Meta
   publishes one.
2. **Gemini subscription and Freebuff:** vendor-CLI subscription login is
   not allowed. Gemini CLI subscription login ended on 2026-06-18, and
   Freebuff's terms forbid unattended use. Gemini subscribers go through
   Antigravity. The Agents tab must show the "not allowed" state, not hide it.
3. **The subscription runner is not routed.** Chains can name subscription
   connections, but neither the router nor the runtime sends them to the
   aai-extagent runner yet (§1.11). Connections and sign-in can ship first;
   using a subscription for employee work needs this.
4. **Phone approvals need aai-security work.** Without
   `SessionAuthority::owner_channel_actor`, Telegram approvals are refused;
   pairing, notices and `/stop` work.
5. **`tauri-plugin-notification`** is a new dependency and needs the owner's
   approval (aai-notify/WIRING.md §1).
6. **Missing wiring docs:** aai-extagent, aai-codeindex, aai-researchkit and
   the gateway's BEDROCK_WIRING.md. This plan derives them from source, and
   their owners should confirm.
7. **The Gateway has no listing hook (§1.2), and no command removes a manual
   model from the gateway registry (P2).**
8. **`H1` RE tool ids:** the current hire UI rejects the built-in Reverse
   Engineer profile. Fix it before mounting.
9. **Silent data loss** in two places:
   - repositories `work_branch: null` (R1);
   - provider dashboard extra fields dropped by `NewAccount` (P2).
10. **Name collision:** the existing `/agents` route is the runs page. This
    plan puts the user's Agents tab at `/connections`; changing that later
    means moving run links in three crates.
