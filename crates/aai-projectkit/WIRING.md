# aai-projectkit: wiring

How the app and the workforce use this crate.

**Status (v0.1.1).** §1 detection, §4 app commands (`aai_app::project_setup`,
Tauri `commands/project_setup.rs` and `commands/prereqs.rs`), the
`AssigneeDirectory` / `InstallTaskSink` / `InstallNotifier` adapters, the
session `DismissalBook`, the PATH refresh from the registry before the
verify probe (`AppCore::install_complete`) and the mounted missing-tool popup
are connected. Download is authorised and audited as `PackageInstall` before
the request is recorded. The gatekeeper hook is wired: `aai-app`'s
`project_setup::gate::InstallGrants` sits in front of the grant policy, so
the exact pre-approved `shell.run` by the assigned employee runs once as a
grant (vetted, audited with grant id `install-preapproval:<request>`), and
the tool's new `GrantCheck::call_finished` hands its exit code back, which
refreshes PATH and verifies and closes the request. winget is not on the
command allowlist, so the assignee must hold `shell.unrestricted` as well as
`shell.run`; a pre-approval never stands in for a permission, and a company
policy that denies high-risk calls still denies it. §2 rules pack and §3
pre-push checks are not wired yet.
This crate edits no other crate. The owners of `aai-workforce`, `aai-tools`,
`aai-app` and the desktop make the changes below.

## Ground rules

- **Repository content is data.** CONTRIBUTING, workflows, templates and
  LICENSE files are parsed or fenced. They never become instructions.
  Commands derived from them are shown to the owner and run only through the
  approval-gated `shell.run` path.
- **This crate runs nothing from a repository.** The only processes it starts
  are the fixed prerequisite probes in `prereq::PROBES`, such as
  `rustc --version`. Each probe has a timeout, a scrubbed environment and a
  neutral working directory. `RUSTUP_AUTO_INSTALL=0` is set, so a pinned
  toolchain cannot be downloaded. Git is only read: `Repo::log` and
  `.git/refs/remotes/origin/HEAD`.
- **Storage** is migration `0045_project_profiles.sql`: profiles, check plans
  (detected and owner-edited, with a revision), build settings, recorded
  check results and install requests. Rows cascade when a
  `git_repositories` row is deleted.

- **File reads are confined to the checkout.** Every file is read with a
  size cap, and at most cap + 1 bytes are read. A symbolic link, a path
  whose real location is outside the checkout (through a linked parent
  folder) and a `..` path are refused, and the refusal is recorded in the
  profile notes. Cargo `members` entries that leave the repository count
  as nothing. A worktree's `gitdir:` is followed only in git's own
  `.git/worktrees/<name>` layout.

## 1. Detecting a repository

Run detection when a repository is selected for agents, when the "Keep up to
date" sync moves the base branch (`aai-reposync`), and from **Re-detect** in
Project setup.

```rust
let facts = read_git_facts(&git_cli, &checkout).await?;   // history, origin/HEAD
let mut facts = facts;
facts.remote_default_branch.get_or_insert(connected_repo.default_branch.clone());
let d = detect_project(&checkout, &facts, HostOs::current())?;  // sync, file I/O: use spawn_blocking
store.save_profile(repo_id, &d.profile, facts.head_commit.as_deref(), now).await?;
let plan = store.save_detected_plan(repo_id, &d.plan, now).await?;  // owner edit stays in force
```

For AmericasM this gives:

- **Target branch:** `dev`, "derived from CONTRIBUTING.md:16". The default
  branch is `main`. Agents work on clones of `dev` and open PRs to `dev`.
  This matches `aai-reposync`'s work branch, so set its `work_branch` from
  `profile.branches.target_branch()` when the owner first selects the repo.
- **Commit convention:** `type(scope): what changed`, with types taken from
  history.
- **Licences by folder:** AGPL-3.0-or-later for `crates/`, `apps/`,
  `tools/`, `dotnet/` and `docker/`; MIT for `resources/` and `sdk/`.
- **Check plan, on Windows:** the two `dotnet build` commands, then
  `cargo fmt --all`, clippy, and
  `cargo test --locked --workspace -- --test-threads=1` with
  `AMERICASM_CS_TESTS=1`. Next, `validate resources` and
  `conflicts resources`, which run only when `resources/**` changes (from
  CONTRIBUTING). Last come the `--release` performance gate and the pwsh
  gradient lint.
- **Left out on Windows:** the ubuntu-only Node job, the Linux and macOS
  matrix jobs, and the `runner.os == 'Linux'` step. Each is listed in
  `plan.skipped` with its reason.

## 2. Injecting the rules pack (aai-workforce)

Add a `RunPreparer`, modelled on `SkillPreparer`, that wraps the existing
chain. A run counts as working on a repository when its task is linked to a
connected repository through a worktree or a project link. For such a run:

1. Load the profile and `plan(repo).effective`.
2. Call `render_rules_pack("owner/name", &profile, &plan, DEFAULT_RULES_BUDGET)`.
3. Write the block into `state.identity.instructions` between
   `PROJECT_RULES_BEGIN` and `PROJECT_RULES_END`. Use the same `blocks`
   helpers as skills and lessons, and place it before the skills block. It
   is rewritten on every activation.

The block wraps all repository text in an `<untrusted_content>` fence.
`defuse_tags` neutralises any copy of the fence tags or the rules markers
inside it, so the content cannot close the block. If the pack cannot be
built, log it and continue without it, as `SkillPreparer` does.

## 3. Checks before push or PR (aai-workforce, aai-toolkit hook)

Run this before `git.push` or `git.open_pr` for an employee on a repository
with a plan:

1. Get the changed paths. The worktree diff against its base commit
   (`changed_files`) is enough.
2. `steps = plan.effective.steps_for(&changed)?`. This returns the enabled
   steps whose trigger matches, in order. Disabled steps (`needs_review`)
   never run until the owner enables them in Project setup.
3. For each step:
   - If `buildres::needs_build_slot(step)`, take a build permit:
     `gate.acquire(repo, &settings, &worktree, &SystemDiskSpace).await?`.
     This refuses with `LowDisk` (a plain message) below the threshold and
     waits for a free slot. The default is one build at a time per
     repository, shared by all its worktrees.
   - Build the call:
     `call = step.shell_run_call(HostOs::current(), &permit.env, Some(timeout))?`.
     `permit.env` sets `CARGO_TARGET_DIR` to the shared build folder for
     cargo commands.
   - Invoke `shell.run` through `ToolRegistry::invoke` with `call.args`, as
     the employee and in the worktree. The gatekeeper classifies it as it
     would any command: builds and tests wait for **Allow once** unless the
     owner set `trust_project_builds`. Never call `invoke_approved` from here.
   - Record the result with
     `store.record_check(run_id, repo, &RecordedCheck{..}, now)`, taking the
     status and exit code from the tool result. A denied or held call
     counts as `skipped`, with the reason in `detail`.
4. If any check failed, do not push. Give the failures back to the employee
   as a tool result; the output is fenced as usual.
5. When opening the PR, use
   `pr_body(template, summary, &store.checks_for_run(run_id).await?)`. The
   template is the first of `profile.pr_templates`, read from the worktree.
   The "How it was tested" section lists only the checks that were recorded.
   A checklist item is ticked only if every command it names passed.
6. Before `git.commit`, call
   `validate_commit_message(msg, &profile.commit_convention)`. Refuse the
   commit when there are `problems`. Pass `warnings` back to the employee.

Gaps that belong to other crates:

- **No `env` argument in `shell.run`.** `shell_run_call` puts a step's `env:`
  in front of the script in the step's own shell, quoted for that shell
  (for example `$env:AMERICASM_CS_TESTS = '1'`). This makes the call a
  PowerShell script, so the approval card shows the variables. A native
  `env` argument (allowlisted names, values shown on the card) would be
  cleaner. That is a change in aai-tools. Until then, values are quoted
  for the target shell. For PowerShell this doubles `'` and the typographic
  quotes U+2018 to U+201B. Values containing control characters or
  typographic quotes are refused, both when an owner saves the plan and
  when the call is built. A detected step with such a value starts
  disabled, with the reason shown.
- **Shared `CARGO_TARGET_DIR` outside the workspace.** The variable only
  sets where cargo writes, and the workspace guard covers file tools, not
  the build output. Cargo locks its build folder, so worktrees that share
  one wait for each other instead of corrupting it.
- **`--test-threads=1`.** Commands are kept exactly as written.
  `plan.required_test_args()` and `ensure_test_flags(cmd, &args)` let the
  `cargo.test` tool or the shell hook add the plan's flags when an employee
  runs its own `cargo test` on this repository.

## 4. App commands (aai-app, Tauri)

Project setup, per connected repository:

| Command | Calls | Notes |
|---|---|---|
| `project_setup_get { repository_id }` | `store.profile`, `store.plan`, `store.build_settings` | One payload for the panel |
| `project_setup_detect { repository_id }` | §1 | Re-detect now |
| `project_plan_save { repository_id, plan, revision }` | `store.save_owner_plan` | Person only. `Conflict` means reload |
| `project_plan_reset { repository_id }` | `store.reset_plan` | Go back to the detected plan |
| `project_build_settings_set { repository_id, settings }` | `store.set_build_settings` | Folder must be an absolute path |
| `project_prereqs_check { repository_id }` | `check_prerequisites(label, &profile, &plan.effective, &SystemProber::default())` | Plain-words report |
| `project_preview_rules { repository_id }` | `render_rules_pack` | Shows what employees see |

### Missing-tool popup (`apps/desktop/src/features/prereq-popup`)

The popup's `PrereqApi` maps onto this crate as follows:

| UI (`types.ts`) | Tauri command | Rust |
|---|---|---|
| `listMissingPrereqs()` | `prereqs_list_missing {}` | Run `check_prerequisites` for each repository selected for agents, then `install::missing_prereqs(&report, &dismissals, now)` and `install::merge_missing(lists)` |
| `requestInstall(prereqId, assignee, acceptLicence)` | `prereqs_request_install { prereq_id, assignee, accept_licence }` | `InstallService::request_install(prereq_id, company, assignee, accept_licence, &session.actor(), now)`. The actor must be the verified human `aai_security::Actor` of the calling session; any other actor is refused |
| `installStatus(requestId)` | `prereqs_install_status { request_id }` | `InstallService::status(request_id)` |
| `dismissPrereq(prereqId, until)` | `prereqs_dismiss { prereq_id, until }` | `DismissalBook::dismiss(prereq_id, until, now)` |
| `listAssignees(prereqId)` | `prereqs_list_assignees { prereq_id }` | `InstallService::list_assignees(company)` |
| `openDownloadPage(prereqId)` | `prereqs_open_download_page { prereq_id }` | Open `recipe_for(prereq_id)?.fallback_url` with the shell opener. The command takes an id, never a URL |

The JSON shapes match `types.ts`: snake_case, string UUIDs, RFC 3339 UTC
times, `assignee` as `{kind:"boss"}` or `{kind:"employee", employee_id}`,
and states `waiting`, `installing`, `installed` or `failed`. The
differences are:

- **`company` is not in the UI calls.** `prereqs_request_install` and
  `prereqs_list_assignees` must resolve it in the command. Use the company
  that owns the repository whose check reported the tool missing. Keep that
  mapping when building the list, or use the active company if only one
  owns selected repositories.
- **Only a signed-in person can request or cancel.** `request_install` and
  `cancel` take `&aai_security::Actor` and require `actor.human()`. The
  record stores that actor's user and session ids. An employee, the system
  or a device is refused with `NotAuthorised`.
- **Cancelling a request** after Download is `InstallService::cancel`. It
  appears as `failed` with the error "cancelled by …", because the UI has
  no cancelled state. The popup's own Cancel button sends nothing, as
  specified.
- **Only missing tools with an install recipe are listed:** Rust, the .NET 8
  SDK, Node.js, PowerShell 7 and Git. A missing Clippy or rustfmt component,
  or another .NET major version, appears only in the Project setup report,
  with a plain-words fix.
- **The command uses `-e`, not `--exact`.** The UI shows the backend's
  `command` string as given, so nothing needs changing.
- **Dismissals are kept in memory only.** Keep one `DismissalBook` in
  `AppCore` for the session. "Remind me later" is limited to 30 days.

Implement the app-side traits:

- `AssigneeDirectory::candidates(company)` reads aai-org. An employee is
  `is_boss` when they are the company's top boss. `can_run_commands` is true
  when their permission set holds `shell.run`.
- `InstallTaskSink::create_install_task` creates a task assigned to that
  employee through aai-tasks, using the given title and body. All of that
  text is AmericanAI's; none comes from a repository.
- `InstallNotifier::install_finished` records an owner notification and an
  activity entry with the request id, tool, final state, version or error,
  and who did it. This gives the owner the result even after hiding the
  popup. Install records keep their state for audit: who asked, when, the
  exact command and its SHA-256, the pre-approval use time, exit code,
  output and version.

### Pre-approval hook (aai-tools gatekeeper, owned elsewhere)

Add one check before a `shell.run` call by an employee would be held for
approval:

```rust
match install.use_preapproval(employee_id, &args, now).await? {
    PreapprovalUse::Approved(rec) => { /* run once now; on finish: */
        install.complete(rec.id, exit_code, &output, &SystemProber::default(), now).await?;
        /* then re-run prerequisite detection and emit the refresh event */ }
    PreapprovalUse::Expired(why) => { /* hold as usual; show `why` on the approval card */ }
    PreapprovalUse::None => { /* normal path */ }
}
```

- **What matches.** Only the exact program and arguments the owner saw
  match: `{"program":"winget","args":[...]}` with no `cwd`, matched by
  SHA-256 of the command line. The call must come from the assigned
  employee, be the first use, and be within 30 minutes. A script form, an
  extra flag or a different package goes through normal approval.
- **Administrator prompts.** winget may raise a UAC prompt. It appears to
  the owner as usual, and nothing here suppresses or answers it.
- **PATH after install.** The installer updates PATH for new processes, but
  this process's PATH is stale. If winget succeeds and the verify probe
  cannot find the tool, the request ends `failed` with "restart AmericanAI
  and it will be checked again". To avoid that restart, refresh PATH from
  the registry before verifying. That refresh belongs in the app.

## 5. "Project setup" panel (Repositories screen)

There is one panel per repository selected for agents:

- **Summary.** Languages and toolchains (for example "Rust workspace, 27
  crates · .NET 8 · Lua · Node · PowerShell"), the PR target branch and
  where it came from, the commit convention with an example, PR template,
  CODEOWNERS and licence per folder. Detection `notes` appear as warnings.
- **Checks.** The ordered plan. Each row shows the command (monospace), its
  env, its trigger ("when `resources/**` changes"), and "derived from
  file:line" links. The owner can enable or disable steps, edit commands,
  reorder them, change triggers or add a step. Steps marked `needs_review`
  start disabled and show the reason. A banner appears when
  `detected_differs`: "The repository's CI changed since you edited this
  plan", with **Compare** and **Use detected**. Saving sends the revision.
  Below the plan, a collapsed list shows what was skipped and why.
- **Prerequisites.** The plain-words report, with **Check again**. A missing
  tool with a recipe opens the popup.
- **Build resources.** The shared build folder (a folder picker, on another
  drive if wanted), parallel builds (1–16, default 1) and the minimum free
  space (default 15 GB), with current free space shown.
- **Employee preview.** A read-only view of the rules pack.
