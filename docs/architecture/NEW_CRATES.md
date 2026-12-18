# New crates (December 2026)

This page covers the crates and modules added after
[ARCHITECTURE.md](../../ARCHITECTURE.md) was written. It is read from each
crate's `Cargo.toml`, `README.md`, `WIRING.md` and `src/lib.rs`. Nothing here
comes from running the tests or the app.

**Snapshot: 2026-12-18, working tree.** Several of these crates were being
written while this page was made. Files appeared during the reading (for
example `aai-notify/src/lib.rs`, `aai-ownerlink/src/` and migration `0048`).
Check the crate itself before relying on a detail here.

Status words are the ones in ARCHITECTURE.md. "Not wired" means no
`aai-app` code and no desktop command calls the crate yet. Every crate below
is not wired unless its entry says otherwise.

## Summary

| Crate / module | Status | Workspace member | Migration |
|---|---|---|---|
| `aai-budget` | Built and tested, not wired | yes | `0033_budgets.sql` |
| `aai-checkup` | Built and tested, not wired | yes | none (read-only) |
| `aai-undo` | Built and tested, not wired | yes | `0039_file_snapshots.sql` |
| `aai-bundle` | Built and tested, not wired | yes | none |
| `aai-digest` | Built and tested, not wired | yes | none (read-only) |
| `aai-runreport` | Built and tested, not wired | yes | none (read-only) |
| `aai-models` | Built and tested, not wired | yes | `0041_model_catalog.sql` |
| `aai-staffing` | Built and tested, not wired | yes | `0042_staffing.sql` |
| `aai-jobs` | Built and tested, not wired | yes | `0043_job_profiles.sql` |
| `aai-retools` | Built and tested, not wired | yes | none |
| `aai-reposync` | Built and tested, not wired | yes | `0044_repo_sync.sql` |
| `aai-projectkit` | In progress (no README, WIRING or tests yet) | yes | `0045_project_profiles.sql` |
| `aai-ciwatch` | Built and tested, not wired | yes | `0046_ci_watch.sql` |
| `aai-ownerlink` | In progress (source being written) | yes | `0047_owner_link.sql` |
| `aai-extagent` | In progress (no `lib.rs` yet) | no | none seen |
| `aai-codeindex` | In progress (no `lib.rs` yet) | no | none seen |
| `aai-notify` | In progress | yes | none (prefs in `settings`) |
| `aai-researchkit` | In progress (no `lib.rs` yet) | no | `0048_research_notebook.sql` |
| `aai-e2e` | Test-only | yes | none |
| `aai-proptests` | Test-only | yes | none |
| `aai-security::grants` | Built, not wired | (module) | `0034_standing_grants.sql` |
| `aai-gateway::profiles` | In progress (dispatcher present, not called by the gateway core yet) | (module) | none |

## The crates

### aai-budget

Caps per company and per employee, daily or monthly, in money or tokens.
A gate is checked before every model call and blocks unattended work that
would pass a cap.

- **Entry points:** `BudgetGate` (`new`, `check`, `reserve`, `check_within`,
  `settle`, `set_cap`, `remove_cap`, `set_allow_unpriced`, incidents),
  `Decision`, `Origin`, `Estimate`, `Limit`, `Money`, `Period`.
- **Depends on:** `aai-core`, `aai-storage`.
- **Migration:** `0033_budgets.sql`.
- **Security rules:** spend is read from `model_usage`, never estimated.
  Unknown prices block unattended work under a money cap unless the company
  allows it. The owner's own chat is only warned, never blocked. A database
  error must fail closed. Every cap change and incident decision needs a
  `HumanActorId` and returns `AuditData`. A cap below current spend is
  refused.

### aai-checkup

"Check my setup": read-only checks of security settings, backups, policies,
MCP servers, skills, Bridge devices, health and costs. It returns findings
with stable ids, severities and optional fix descriptors.

- **Entry points:** `run_checkup(db, config, context)`, `CheckupConfig`,
  `CheckContext`, `Report`, `Finding`, `Fix`, `FixAction`, `Severity`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-org`, `aai-security`,
  `aai-skills`, `aai-bridge`, `aai-runtime`, `aai-backup` (dev: `aai-mcp`).
- **Migration:** none. It writes nothing.
- **Security rules:** it never applies a fix. A fix runs only after the
  owner clicks, one fix per click, through existing authorised commands.
  Every fix makes the setup stricter or opens a screen. A group that cannot
  read its data says "could not check", never "all clear". Server-supplied
  error text is not repeated. It reads other crates' tables directly, as a
  documented exception.

### aai-undo

Snapshots a file before an employee first writes it in a run. The owner can
see a diff per run and restore one file or the whole run.

- **Entry points:** `Undo` (`new`, `snapshot_before_write`,
  `record_after_write`, `finish_run`, `recent_runs`, `changes`,
  `restore_run`, `restore_file`, `set_kept`, `prune`), `UndoConfig`,
  `Roots`, `unified_diff`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-security`.
- **Migration:** `0039_file_snapshots.sql`.
- **Security rules:** paths must be absolute, without `..`, and resolve
  inside a configured root (links included). A write must be refused if the
  snapshot fails. Files over 64 MiB are refused. Only a human actor may
  restore. A file the owner changed after the run is a conflict and is left
  alone unless forced; whatever a restore overwrites is kept.

### aai-bundle

Exports a company setup as versioned JSON and imports one. Import is two
steps: a preview, then apply.

- **Entry points:** `BundleServices` (`export_company`, `preview`, `apply`),
  `parse_bundle`, `validate_payload`, `to_json`, `ImportPlan`, `Limits`.
- **Depends on:** `aai-core`, `aai-org`, `aai-skills`, `aai-automation`,
  `aai-mcp`, `aai-security` (dev: `aai-storage`).
- **Migration:** none.
- **Security rules:** never exports memory, transcripts, task history,
  audit records, accounts, keys, secret references or Bridge devices.
  Secrets and local paths become placeholders. Import needs a verified
  `HumanActor`. Imported items start safe: employees offline with no
  account or file access, skills off, automations paused, MCP servers
  disabled and untrusted. The SHA-256 checks corruption, not authorship.

### aai-digest

Reads what needs the owner's attention, the "waiting on you" badges and the
Today summary. No model is used and nothing is written.

- **Entry points:** `DigestReader` (`needs_attention`, `badges`,
  `waiting_on_you`, `today`), `AttentionOptions`, `BadgeOptions`,
  `TodayOptions`, `OWNER`, `day_window`.
- **Depends on:** `aai-core`, `aai-storage`.
- **Migration:** none.
- **Security rules:** read-only. Every query has a `LIMIT`; capped counts
  say so. Spend is the recorded sum, marked unpriced when costs are missing.
  It reads other crates' tables directly (documented in `lib.rs`).

### aai-runreport

Builds a fact-based report of what one run did, from recorded data only. The
employee's own claim is kept apart and checked against the evidence.

- **Entry points:** `build(db, run_id)`, `RunReport` (`to_markdown`,
  `check_evidence`, `completion_report`, `claims_vs_evidence`),
  `ReportError`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-runtime`, `aai-gateway`,
  `aai-tasks`.
- **Migration:** none.
- **Security rules:** exit codes are read only from the tool layer's own
  lines, so a command cannot fake one by printing it. Cost is never guessed.
  Unknown results stay unknown. Failed checks become failing evidence, which
  blocks evidence-gated completion.

### aai-models

A catalogue of every model the owner can use, per account or per provider.
It holds capabilities with their source, prices, access tier and owner
settings.

- **Entry points:** `CatalogStore` (`sync`, `apply_listing`,
  `record_listing_failure`, `add_manual`, `hints_snapshot`),
  `CatalogHints`, `HintsSnapshot`, `ModelQuery`, `FamilyTable`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-gateway`.
- **Migration:** `0041_model_catalog.sql`.
- **Security rules:** nothing is seeded. An unknown tier is never "free".
  A failed listing changes nothing. The gateway must not depend on this
  crate (that would be a cycle).

### aai-staffing

Rates models in tiers and decides which models each position may use. It
proposes a fallback chain per employee from what the owner connected.

- **Entry points:** `Tier`, `Position`, `Requirements`, `eligible`,
  `EligibilityPolicy`, `propose_chain`, `Chain`, `suggest_tier`,
  `StaffingStore`, the staffing service and `PolicySnapshot`, the traits
  `ModelCatalogue` and `ReviewStatsSource`. Chain JSON format:
  `CHAIN_FORMAT.md`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-security`.
- **Migration:** `0042_staffing.sql`.
- **Security rules:** unrated models never fill a boss position without an
  audited per-employee override. When nothing eligible is left, the answer
  is "wait and ask the owner", never a downgrade. A proposed chain never
  applies itself. Unknown prices stay unknown. No imported benchmark numbers.

### aai-jobs

Job profiles (Researcher, Reverse Engineer, Security Auditor and others) as
data. It matches work to profiles and builds hire proposals.

- **Entry points:** `JobLibrary`, `builtin_profiles`, `builtin_profile`,
  `validate_spec`, `policy_flags`, `matching_profiles`, `hire_proposal`,
  `employee_instructions`, `AnalysisAuthorisation`, `MinTier`.
- **Depends on:** `aai-core`, `aai-org`, `aai-storage`, `aai-security`.
- **Migration:** `0043_job_profiles.sql`.
- **Security rules:** never hires anyone and never calls a model. Only a
  signed-in owner or admin edits custom profiles. Unknown tool ids are
  rejected. Tools above company policy are flagged; the company policy
  applies. Reverse Engineer and Security Auditor work needs the owner's
  recorded purpose and a "I have the right to analyse these files" check.

### aai-retools

Read-only reverse-engineering tools for the Reverse Engineer job: file type,
headers, strings, hexdump, entropy, diff and ZIP listing. Each one is an
`aai_tools::Tool` behind the normal gatekeeper.

- **Entry points:** `register_re_tools`, `register_re_tools_with`,
  `ReLimits`, `TOOL_IDS`, `perm::RE_ANALYZE`, `detect_external_tools`.
- **Depends on:** `aai-core`, `aai-tools` (dev: `aai-storage`).
- **Migration:** none.
- **Security rules:** nothing is executed, loaded, unpacked or written.
  External tools (Ghidra, radare2, ...) are only detected. Paths stay in
  the run's workspace and the registered roots. Files over 64 MiB are
  refused. All output is untrusted and fenced. Hostile files give errors,
  not panics. All tools need the `re.analyze` permission.

### aai-reposync

Keeps agent branches, worktrees and open pull requests up to date with a
repository's work branch. It also holds the owner's per-repository settings.

- **Entry points:** `RepoSync` (`tick`, `sync_now`, `set_settings`,
  `preview`, `history`, `agent_work_base`, `branch_permission`,
  `new_branch_name`, `assign_branch`), `RepoSyncConfig`, `SyncGuard`,
  `TaskServiceRebaseTasks`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-git`, `aai-tasks`.
- **Migration:** `0044_repo_sync.sql`.
- **Security rules:** never rewrites the work, default or protected branch.
  Never touches branches without an owning employee. Never merges, opens or
  retargets a PR without the owner. Never deletes branches. Force-push only
  with a lease on agent-owned branches. Respects the emergency stop and
  pauses. Settings changes need a `HumanActor` and are audit-ready.

### aai-projectkit

Detects how a repository is built, tested and contributed to, and mirrors
its CI as an owner-approved check plan. It also finds missing tools and
guards disk and build load on huge workspaces.

- **Entry points:** `detect_project`, `ProjectProfile`, `parse_workflow`,
  `CheckPlan`, `check_prerequisites`, the `install` module
  (`InstallService`, `recipe_for`, `DismissalBook`), `render_rules_pack`,
  `validate_commit_message`, `pr_body`, `how_i_tested`, `BuildGate`,
  `ProjectStore`.
- **Depends on:** `aai-core`, `aai-storage`, `aai-git`, `aai-tools`.
- **Migration:** `0045_project_profiles.sql`.
- **Security rules:** repository content is untrusted data, never
  instructions. Nothing is executed here; check steps go through the
  approval-gated `shell.run`. Probes use fixed programs, no shell and a
  scrubbed environment. An install needs a human click; that click approves
  one fixed winget command, once, within 30 minutes, bound to its SHA-256.
  Windows UAC prompts are never suppressed. Note: `lib.rs` refers to a
  `WIRING.md` that does not exist yet.

### aai-ciwatch

Watches GitHub Actions on agents' pull requests. When CI fails, the owning
employee gets one bounded fix task with a fenced log excerpt.

- **Entry points:** `CiWatcher` (`new`, `tick`, `status`), `RestGitHub`,
  `GitHubApi`, `CiStore`, `WatchConfig`, `WatchSettings`, the seam traits
  (`WorkGate`, `OwnerNotifier`, task sink, repo selection).
- **Depends on:** `aai-core`, `aai-storage`, `aai-git`, `aai-tasks`,
  `aai-tools`.
- **Migration:** `0046_ci_watch.sql`.
- **Security rules:** read-only on GitHub: it never re-runs, comments or
  pushes. Logs are fenced as untrusted. One task per PR head. After three
  attempts it tells the owner instead. Respects the emergency stop and
  pauses.

### aai-ownerlink

An optional owner channel, Telegram first and the phone app later. It
carries approvals, notices and the emergency stop, with one paired sender.

- **Entry points:** not settled; the source was being written.
- **Depends on:** `aai-core`, `aai-storage`, `aai-security`, `aai-gateway`
  (for the OS `SecretStore`).
- **Migration:** `0047_owner_link.sql`.
- **Security rules:** off by default. The bot token lives only in the OS
  credential store. Approval tokens and pairing codes are stored only as
  SHA-256 digests. Each button token is single use, and using one voids its
  siblings. Outbound text is redacted. One paired sender only.

### aai-extagent

Runs a vendor's own coding-agent CLI (Claude Code, Gemini CLI, ...) inside an
employee's worktree. This is how an owner can use a subscription without an
API key.

- **Entry points:** not settled; `ExternalAgentSpec` (`spec.rs`) and
  `ExtAgentError` exist.
- **Depends on:** `aai-core`, `aai-storage`, `aai-tools`, `aai-gateway`.
- **Migration:** none seen.
- **Security rules:** the spec is owner data, never model output, and is
  validated before every launch. No shell; the prompt never goes on the
  command line. Secret-looking environment names are refused; keys travel
  only through the API-key auth mode. An auth mode the vendor's terms do not
  allow is refused. Owner approval is bound to the spec's SHA-256. Nothing is
  installed. Paths stay inside the worktree. Results are fenced and the diff
  is reviewable. The process tree can be killed.

### aai-codeindex

An incremental symbol index, repo map and read-only code tools for large
worktrees. Symbols come from line patterns, so results are approximate.

- **Entry points:** not settled (no `lib.rs` yet).
- **Depends on:** `aai-core`, `aai-tools` (dev: `aai-storage`).
- **Migration:** none seen.
- **Security rules:** read-only. The walker never follows links and
  reports what it could not read.

### aai-notify

Decides which waiting-on-you items raise a desktop toast, when, and how they
are worded. The toast itself comes from the app.

- **Entry points:** `NotifyPolicy`, `NotifyPrefs`, `QuietHours`, `Toast`,
  `NotificationSink`, `deliver_all`, `sanitize_title`, `badge_suggestion`,
  `load_prefs`, `save_prefs`.
- **Depends on:** `aai-storage` only.
- **Migration:** none; preferences are stored under a `settings` key.
- **Security rules:** fixed titles. The only untrusted text is an item
  title, cleaned of control characters, markup, links and credential-like
  text. Critical items skip quiet hours only if the owner enabled it.

### aai-researchkit

A research notebook per task: questions, sources, quotes and claims. It lints
citations and exports cited Markdown for Researcher employees.

- **Entry points:** not settled (no `lib.rs` yet).
- **Depends on:** `aai-core`, `aai-storage`, `aai-tools`.
- **Migration:** `0048_research_notebook.sql`.
- **Security rules:** sources are deduplicated by normalised URL and
  content hash; credentials and tracking parameters are dropped from URLs.

### aai-e2e (test-only)

Whole scenarios through `AppCore`'s public API, as the desktop app drives
it, with scripted mock providers. Scenarios: full slice, planning, approval
refusal, emergency stop, usage limit, untrusted content.

- **Depends on (dev only):** `aai-app`, `aai-core`, `aai-gateway`,
  `aai-org`, `aai-tasks`, `aai-runtime`, `aai-tools`, `aai-security`,
  `aai-planner`, `aai-storage`.

### aai-proptests (test-only)

Property-based tests for code that handles untrusted input: fences, data
markers, SSE, Bridge frames and webhook signatures.

- **Depends on (dev only):** `aai-tools`, `aai-mcp`, `aai-planner`,
  `aai-gateway`, `aai-bridge`, `aai-git`.

### aai-security::grants (module)

Scoped approvals: "Allow for this run" and "Always allow" for one exact tool
call. A fixed list of actions is refused at every autonomy level.

- **Entry points:** `GrantPolicy::evaluate` returning `Outcome` (`Refused`,
  `Allowed`, `NeedsHuman`), `end_run`, `record_one_time_approval`,
  `set_forbid_standing`, `hard_refusal`, `HARD_REFUSED`, `fingerprint`,
  `inherit_policy`, `assess_approval_claim`.
- **Depends on:** inside `aai-security` (`aai-core`, `aai-storage`).
- **Migration:** `0034_standing_grants.sql`.
- **Security rules:** only a signed-in person with the right to approve
  that risk can create a grant. Destructive and critical actions never get
  a grant. Standing grants expire. Text such as "approved" in model or tool
  output is never an approval. Delegated work never exceeds the delegator's
  autonomy. Every grant use is audited before the call runs; an audit
  failure means no run. The emergency stop beats a grant. Suggestions are
  never applied by themselves. Wiring: `aai-tools` gets a `GrantCheck`
  trait and `aai-app` implements it, so `aai-tools` does not depend on
  `aai-security`.

### aai-gateway::profiles (module)

One file per provider with pure functions: error classification, model-list
parsing, price units and request fixes. Also `local_detect` for finding
local model servers.

- **Entry points:** `profile_for`, `Profile`, `parse_models`,
  `adjust_request`, `price_spec`, `PriceSpec`, `local_detect::detect`.
  About 43 provider files, including `anthropic`, `gemini`, `deepseek`,
  `mistral`, `openai`, `ollama`.
- **Depends on:** inside `aai-gateway`.
- **Migration:** none.
- **Security rules:** no I/O in profiles. Local detection runs only on
  request, never on a timer, on loopback only, with no keys, no proxy, no
  redirects and a 1 MiB cap. Adding a detected server stays a separate,
  user-confirmed step (`LOCAL_WIRING.md`).

## Dependency diagram

New crates only, with edges to existing crates. Dev-only edges are left out.
Dotted nodes are existing crates. `aai-core` and `aai-storage` edges are left
out to keep the graph readable; almost every crate has them.

```mermaid
graph LR
  classDef existing stroke-dasharray: 4 4;
  classDef wip fill:#eee;

  budget[aai-budget]
  checkup[aai-checkup]
  undo[aai-undo]
  bundle[aai-bundle]
  digest[aai-digest]
  runreport[aai-runreport]
  models[aai-models]
  staffing[aai-staffing]
  jobs[aai-jobs]
  retools[aai-retools]
  reposync[aai-reposync]
  projectkit[aai-projectkit]:::wip
  ciwatch[aai-ciwatch]
  ownerlink[aai-ownerlink]:::wip
  extagent[aai-extagent]:::wip
  codeindex[aai-codeindex]:::wip
  notify[aai-notify]:::wip
  researchkit[aai-researchkit]:::wip

  org[aai-org]:::existing
  security[aai-security]:::existing
  skills[aai-skills]:::existing
  bridge[aai-bridge]:::existing
  runtime[aai-runtime]:::existing
  backup[aai-backup]:::existing
  automation[aai-automation]:::existing
  mcp[aai-mcp]:::existing
  gateway[aai-gateway]:::existing
  tasks[aai-tasks]:::existing
  tools[aai-tools]:::existing
  git[aai-git]:::existing

  checkup --> org & security & skills & bridge & runtime & backup
  undo --> security
  bundle --> org & skills & automation & mcp & security
  runreport --> runtime & gateway & tasks
  models --> gateway
  staffing --> security
  jobs --> org & security
  retools --> tools
  reposync --> git & tasks
  projectkit --> git & tools
  ciwatch --> git & tasks & tools
  ownerlink --> security & gateway
  extagent --> tools & gateway
  codeindex --> tools
  researchkit --> tools
```

`aai-budget`, `aai-digest` and `aai-notify` depend on `aai-core` and/or
`aai-storage` only. No new crate depends on another new crate. The two
test-only crates depend on many crates as dev-dependencies, which the rule
does not cover.

## Dependency-rule findings (for review)

The rule in ARCHITECTURE.md: domain crates depend only on `aai-core`,
`aai-storage` and, for neutral model types, `aai-gateway`. Only
`aai-workforce`, `aai-app` and `aai-toolkit` may depend on several domain
crates. Measured against that rule:

| Crate | Extra workspace dependencies | Note |
|---|---|---|
| `aai-checkup` | org, security, skills, bridge, runtime, backup | A read-only aggregator. It also reads other crates' tables (documented exception). Treat as an adapter crate, or record the exception in ARCHITECTURE.md |
| `aai-bundle` | org, skills, automation, mcp, security | Reads through each crate's service. Adapter-like; not listed as an allowed adapter |
| `aai-runreport` | runtime, tasks | Uses `RunStore` and produces `aai_tasks::Evidence` |
| `aai-jobs` | org, security | Uses `aai_org` tools list and `Recruiter` types |
| `aai-reposync` | git, tasks | Creates rebase tasks through `TaskService` |
| `aai-ciwatch` | git, tasks, tools | Creates fix tasks; uses `fence_untrusted` |
| `aai-projectkit` | git, tools | Uses `aai_tools::process` for probes |
| `aai-retools` | tools | Implements `aai_tools::Tool` |
| `aai-codeindex` | tools | Tool crate, same pattern as `aai-retools` |
| `aai-researchkit` | tools | Tool crate, same pattern |
| `aai-extagent` | tools | Uses `aai-tools` process control and cancellation |
| `aai-undo`, `aai-staffing`, `aai-ownerlink` | security | `aai-security` is not in the allowed list. It may need to be named a foundation crate, like `aai-core` |
| `aai-ownerlink`, `aai-extagent` | gateway | For the OS `SecretStore`, not for neutral model types as the rule says |

Suggested decision for review: either (a) add a "tool crate" class (crates
that implement `aai_tools::Tool` may depend on `aai-tools`), name
`aai-security` a foundation crate, and list `aai-checkup`, `aai-bundle`,
`aai-runreport`, `aai-reposync` and `aai-ciwatch` as adapter crates; or (b)
replace those dependencies with small traits implemented in `aai-app`, as
`aai-security::grants` already does for `aai-tools`.

Other findings:

- `aai-ownerlink` is a workspace member. When first read it had no
  `src/` at all; later files appeared, still without `lib.rs`. A member without a library
  breaks `cargo build` for the whole workspace until it lands.
- `aai-extagent`, `aai-codeindex` and `aai-researchkit` are in `crates/` but
  not yet in the root `Cargo.toml` members. `aai-notify`, `aai-e2e` and
  `aai-proptests` were added as members while this page was written.
- `aai-models` WIRING warns that `aai-gateway` must never depend on
  `aai-models` (cycle). The catalogue call must sit in `aai-app`.
- `aai-checkup` and `aai-digest` query other crates' tables directly. Both
  document why. `docs/development/CONVENTIONS.md` forbids this in general.

## Feature → crate(s) → UI folder

UI folders are under `apps/desktop/src/features/`. "None yet" means no folder
was found for it.

| Feature | Crate(s) | UI folder |
|---|---|---|
| Agents tab (sign in with a provider subscription, or use an API key) | `aai-gateway` (accounts, `profiles`), `aai-models`, `aai-extagent` (vendor CLI with its own sign-in) | `agents/`, `accounts/`, `provider-dashboard/` |
| Boss + fallback agents | `aai-staffing` (`propose_chain`, `Chain`), `aai-router` fallback, `aai-org` | `company-wizard/` (`bossChainApi.ts`), `fallback-blocks/` |
| Right model per position | `aai-staffing` (tiers, eligibility), `aai-models` (catalogue) | `model-catalog/`, `fallback-blocks/` |
| Budget caps | `aai-budget` (`aai-checkup` CST checks report) | `companies/` (budget field today); no caps screen yet |
| Scoped approvals | `aai-security::grants`, `aai-tools` (gatekeeper) | `reviews/` |
| Repo keep-up-to-date | `aai-reposync`, `aai-git` | `repositories/` (`SyncTab`, `BranchesTab`, `WorkBranchPicker`) |
| CI watcher | `aai-ciwatch`, `aai-git` | `repositories/` (`SettingsTab`) |
| Project rules | `aai-projectkit` (`rules`, `commit`, `prbody`, `CheckPlan`) | `repositories/` (`ProjectSetupTab`) |
| Missing-tool popup | `aai-projectkit` (`prereq`, `install`) | `prereq-popup/` |
| Job profiles | `aai-jobs` | `hire-from-profile/` |
| Reverse engineering | `aai-retools`, `aai-jobs` (Reverse Engineer, `AnalysisAuthorisation`) | `hire-from-profile/`; none yet for results |
| Research | `aai-researchkit`, `aai-jobs` (Researcher), `aai-browser` | None yet |
| Phone approvals integration | `aai-ownerlink` (Telegram first, phone app later), `aai-security::grants` | None yet (an integrations section in `settings/` is the likely home) |
| Notifications | `aai-notify` (toasts, badge), `aai-digest` (attention, badges, Today), `aai-comms` | `home/` (`TodayPanel`), `settings/` for preferences |
