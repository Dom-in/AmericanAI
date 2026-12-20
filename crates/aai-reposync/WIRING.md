# Wiring aai-reposync into the application

Status (v0.1.1): wired. `aai-app/src/repos.rs` builds `RepoSync` with
`AppGuards` (`repos/guard.rs`: emergency stop, aai-org pauses, the run
registry, the company approval policy, an owner-approval queue in
`repo_sync_approvals` (migration 0053), notifications, PR retargeting through
`GitService::update_pull_request_base`) and ticks it every 60 s from
`AppCore::spawn_background`. The `repo_sync_*` Tauri commands call it; the
Repositories screen is mounted at `/repositories`. aai-git additions 1, 4, 5,
8 and 9 below are done; 2, 6 and 7 are still open.

## Construction (aai-app)

```rust
let sink = Arc::new(TaskServiceRebaseTasks::new(task_service.clone(), db.pool().clone()));
let repo_sync = Arc::new(RepoSync::new(&db, git_service.clone(), guard, sink));
```

`guard` implements `SyncGuard`:

| Method | Backed by |
|--------|-----------|
| `emergency_stopped` | `App::is_stopped()` / the emergency-stop flag |
| `employee_paused` | aai-org scoped pauses (employee, department, company) |
| `worktree_busy` | the run registry: a run whose task/employee owns the worktree is active and not at a checkpoint |
| `push_needs_approval` / `request_push_approval` | the company approval policy (aai-core `ApprovalPolicy`) and the approvals inbox. After approval, call `sync_now` |
| `notify_owner` | notifications / inbox (`NoticeKind::PollingStopped`) |
| `retarget_pull_request` | needs a new aai-git call (below); until then return `RetargetResult::Unsupported` |
| `request_cleanup_approval` / `approval_granted` | the approvals queue (Reviews): one item per cleanup request |

Scheduler: call `repo_sync.tick(now)` from the existing background timer
(every 30-60 s is fine; each tick checks at most `max_repos_per_tick` due
repositories once and returns; it never loops). Ticks during an emergency
stop return immediately.

## Tauri commands and the screen's adapter

The Repositories screen (`apps/desktop/src/features/repositories/types.ts`,
`RepositoriesApi`) takes an adapter; each method maps onto one call. The
screen never sends the acting person: the command takes the `Actor` from
the session.

| `RepositoriesApi` | Command | `RepoSync` call | Notes |
|-------------------|---------|-----------------|-------|
| `listRepositories()` | `repo_sync_list` | `list_repositories()` | `RepoSyncView` rows |
| `remoteBranches(id)` | `repo_sync_remote_branches` | `remote_branches(repo)` | Fetches first; work-branch dropdown |
| `previewWorkBranch(id, to)` | `repo_sync_work_branch_preview` | `preview_work_branch(repo, to)` | Exists on remote? PRs left on the old branch |
| `setSettings(id, patch)` | `repo_sync_settings_set` | `set_settings(repo, SettingsPatch, &Actor)` | Audit the `SettingsChange` |
| `confirmRetarget(id, branches)` | `repo_sync_confirm_retarget` | `confirm_retarget(repo, &branches, &Actor)` | Audit the `RetargetConfirmation` |
| `agentBranches(id)` | `repo_sync_agent_branches` | `agent_branches(repo)` | Every agent branch on any base; a confirmed, done retarget reports its new base |
| `staleBranches(id)` | `repo_sync_stale_branches` | `stale_branches(repo)` | Merged/closed agent branches still present |
| `requestCleanup(id, branches)` | `repo_sync_request_cleanup` | `request_branch_cleanup(repo, &branches, &Actor)` | Files an approval item through `SyncGuard::request_cleanup_approval`; deletes nothing; refuses branches that are not stale or that a worktree uses |
| (Reviews, on approval) | `repo_sync_execute_cleanup` | `execute_branch_cleanup(request_id, &Actor)` | Only after `approval_granted`; once per request; re-checks each branch; returns an audit-ready `CleanupResult`. Local branches are deleted; remote ones are reported `remote_left` until aai-git can delete remote branches |
| `previewSync(id)` | `repo_sync_preview` | `preview(repo)` | Fetches; changes no branch |
| `syncNow(id)` | `repo_sync_now` | `sync_now(repo, &Actor)` | Respects the emergency stop |
| `syncHistory(id, limit)` | `repo_sync_history` | `history(repo, limit)` | Newest first, limit clamped to 1..=200 |
| (task screen) | `repo_sync_assign_branch` / `repo_sync_release_branch` | `assign_branch` / `release_branch` | "Use branch X" per task when agents may not create branches; audit the `BranchAssignmentRecord` |

Differences from the screen's types:

- `CleanupRequest` matches (`request_id`, `branches`, `status`:
  `pending_approval` | `approved`). `approved` only when the guard's approval
  ticket says the session already authorised it; deletion still needs
  `repo_sync_execute_cleanup`.
- `SyncRun.id` and `request_id` are UUID strings.
- `has_local_clone` is computed from `ConnectedRepo::local_path`; the screen's
  `ConnectRepositoryInput` (clone on connect) is not in this crate.

Every owner action takes the session's `&aai_security::Actor`; the crate
refuses anything but `Actor::Human` (`require_person`) and records the user
and session ids as an `ActorRecord` (the screen's `HumanActor` type; same
JSON). `ActorRecord` is only a record: no entry point accepts one. Role
checks (`aai_security::authorize`) stay in the command layer.

## Agent flow (aai-toolkit / aai-workforce)

1. One clone per repository at `ConnectedRepo::local_path`, a normal clone
   with the work branch checked out; one worktree per active task, not one
   clone per agent.
2. On task start: `agent_work_base(repo)` gives `base_ref` for
   `NewWorktree::base_ref` and `pr_base` for `PullRequestRequest::base`.
   With `allow_new_branches`, name the branch with `new_branch_name(repo,
   BranchVars)` and pass it as `NewWorktree::branch`. Without it, use the
   branch assigned to the task (`assign_branch`).
3. Before every agent push: `branch_permission(repo, branch, employee,
   Some(task))`; refuse unless `Allowed`. This keeps agents off the work
   branch, the default branch, protected branches and the owner's branches.
4. Record PRs with `TraceStore::link_branch` (with `base_branch` = the work
   branch) and `set_pull_request`, as `GitService::open_pull_request` does.

## Repositories screen

One row per connected repository:

- **Use for agents** checkbox (`selected_for_agents`).
- **Keep up to date** tick (disabled until selected and a local clone exists).
- **Work branch** dropdown from `repo_sync_remote_branches`; changing it shows
  `preview_work_branch`: PRs on the old branch are listed with a checkbox
  each and a "Move selected PRs" button (`confirm_retarget`). Unchecked ones
  stay where they are.
- **Mode**: Direct / Fork (upstream remote name, upstream URL).
- **Strategy**: Rebase / Merge, with a warning when the policy forbids
  force-with-lease and the strategy is Rebase ("pushed branches will be
  reported blocked").
- **Agents may create new branches** toggle and **Branch pattern** field
  (live example from the pattern).
- Status line: last checked, last synced (SHA, time), next check, last error,
  "Stopped: authentication failed 3 times" with a Resume button (saving
  settings resumes), pending conflicts (links to the rebase tasks), stale
  branches count.
- **Preview** (table of branches with class and push plan, plus the clone /
  fork work-branch line), **Sync now**, **History** (runs with settings and
  per-branch outcomes).

## aai-git API additions

1. Done: `Repo::remote_branches` / `GitService::remote_branches`
   (`for-each-ref`); the dropdown uses it. `probe::remote_branches` (direct
   ref-store read) is no longer used by the crate.
2. `Repo::ls_remote(remote, branch, auth)` and/or
   `GitProvider::branch_head(repo, branch, etag) -> NotModified | Sha`: cheaper
   change detection with GitHub conditional requests instead of a fetch.
3. Done (security review M2): `Repo::push_with_lease` and
   `GitService::push_with_lease` push with
   `--force-with-lease=refs/heads/<branch>:<expected>` and
   `--force-if-includes`, using the remote head the sync plan recorded, so a
   fetch between planning and pushing cannot widen the lease. A refused lease
   becomes a rebase task for the owning employee.
4. Done: `GitProvider::update_pull_request_base` and
   `GitService::update_pull_request_base`; the app's guard retargets with it.
5. Done: `Repo::push_refspec(remote, src, dst, auth)` (never forced). The
   work-branch fast-forward still checks the branch out in the clone.
6. `WorktreeManager::create_for_existing_branch`: owner-assigned branches
   (and PRs whose worktree was removed) need a worktree on an existing
   branch; `create` always makes a new branch.
7. `Repo::reset_to(sha)` (or `update-ref`): restore a branch whose rebase
   could not be pushed (lease lost in the fetch-to-push window). Today the
   branch stays rebased locally and the employee is asked to reconcile.
8. Done: `GitService::push_onto` / `push_with_lease_onto` compare with the
   PR base; the sync pushes agent branches against the work branch.
9. Done: `GitService::delete_remote_branch` (refuses the default and
   protected branches). `execute_branch_cleanup` deletes the remote branch
   too (`remote_deleted`); a failure is `remote_left` with the reason.
