# Repositories

The Repositories screen: which connected repositories agents work on, the
branch they work from (for example `dev`), whether the repository is kept up
to date, and per repository its agent branches and PRs with CI status, its
settings, its project setup (the checks that mirror CI locally) and its sync
history. It replaces the planned "Repositories" area (`nav.ts`, id
`repositories`) once wired.

Mounted at `/repositories` by `RepositoriesPage.tsx` with the adapter in
`lib/api-repositories.ts` (v0.1.1). The screen itself never calls Tauri:
everything goes through the `RepositoriesApi` prop, and nothing but loading
and error states is shown until the adapter answers. There is no sample data
outside the test fixtures. `ApprovalsPanel.tsx` lists pushes and cleanups
repository sync waits on a person for; approving a cleanup carries it out,
approving a push starts a sync.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Mirrors of the serde JSON of `aai-reposync`, `aai-ciwatch`, `aai-projectkit` and `aai-git` (snake_case), plus the `RepositoriesApi` adapter interface (each method names its Tauri command). Types no crate defines (`ProjectSetupView`, `ConnectRepositoryInput`, `CleanupRequest`) are marked PROPOSED |
| `logic.ts` | Pure logic: branch-name pattern rendering and validation (a mirror of `aai-reposync` `branches.rs` and `aai-git` `slugify`/`sanitize_branch`, so the preview is the name agents will really get), work-branch confirmation rule, CI badge state, attempt labels, stale-branch cleanup eligibility, sync plan/outcome labels, settings diff and validation, check-plan editing and validation (mirror of `CheckPlan::validate`), build-settings validation, repository input parsing |
| `RepositoriesScreen.tsx` | `RepositoriesScreen` (loads through the adapter) and `RepositoriesBody` (list + detail + connect, once data is in) |
| `RepoList.tsx` | The list: "Selected for agents" checkbox, work branch dropdown, "Keep up to date" tick, last checked/synced, pending conflicts |
| `WorkBranchPicker.tsx` | Work branch dropdown (remote branches read on first focus) and the confirmation dialog that lists the open agent PRs a change affects and lets the owner tick which to move |
| `RepoDetail.tsx` | Tabs: Branches & PRs, Settings, Project setup, Sync history (arrow keys move between tabs) |
| `BranchesTab.tsx`, `SettingsTab.tsx`, `ProjectSetupTab.tsx`, `SyncTab.tsx` | The four tabs; each exports its loader and a body component for tests |
| `RepoCompany.tsx` | "Which company works on this?": the company and project selects (also in the connect dialog), saving them, and the work that keeps a repository where it is |
| `ConnectRepoDialog.tsx` | "Connect a repository": account, `owner/name` or URL, clone folder |
| `FinishChoice.tsx` | "When an employee finishes": open the pull request by itself, or prepare it. The field (connecting, settings), the line under "Employees may work here" and the one-time notice for repositories connected before the choice existed |
| `PullRequests.tsx`, `pullRequestText.ts` | Prepared and opened pull requests with their text, files and "Open pull request"; on the Work tab and on the task |
| `common.tsx` | `useAdapterLoad`, `Loaded`, `Checkbox`, `DerivedFrom`, `CiBadgeMark`, `BranchName` |
| `repositories.css` | Styles, tokens only; imported by the screen |
| `logic.test.ts`, `RepositoriesScreen.test.ts`, `fixtures.test-data.ts` | Tests (pure logic, static rendering) and their fixtures |

## Behaviour the backend must keep

- **Selection.** Deselecting a repository also turns "Keep up to date" off (the screen sends both; `set_settings` does the same). "Keep up to date" needs a local clone; the tick is disabled with the reason otherwise.
- **Work branch.** Changing it always asks. The dialog calls `previewWorkBranch`; a branch missing on the remote blocks the change. Open agent PRs on the old branch stay there unless the owner ticks them; ticked ones go to `confirmRetarget` after `setSettings`. Choosing the default branch sends `work_branch: ""` (`workBranchPatch`), never `null`: `SettingsPatch.work_branch` is `Option<Option<String>>` without a double-option deserializer, so `null` reads as "absent" and the change would be dropped silently. `set_settings` stores `""` as "follow the default branch". The convention is: absent = leave, name = set, `""` = default.
- **Settings tab** sends only changed fields (`SettingsPatch`). Pattern, interval (60 s to 1 day) and fork remote are checked here with the same rules as the backend; the backend stays the authority.
- **Stale branches.** aai-reposync never deletes a branch, and nothing in aai-git deletes a remote branch yet, so `requestCleanup` is optional and the adapter leaves it out: the stale list is then read-only. When a backend exists, "Clean up" (one or all) asks for confirmation and calls `requestCleanup`, which must put a deletion request in the approval queue (or return `approved` if the session already authorised it). Branches an agent worktree still uses cannot be offered.
- **Sync history.** "Preview sync now" is the dry run (`RepoSync::preview`); "Sync now" is `RepoSync::sync_now`, then the list is read again.
- **Project setup.** Before the first detection `profile`, `plan`, `prereqs` and `detected_at` are `null` and the tab offers **Detect now** (build settings can still be set). Missing tools come from `prereqs.items` with `ok: false`; "Install…" appears only for tools with an install recipe (`rust`, `dotnet-sdk-8`, `node`, `pwsh`, `git`) and only calls the `onInstallPrereq(prereq, view)` prop; the popup in `features/prereq-popup` does the rest. Others show the backend's plain-words `message`. The check plan is saved whole with the revision it was loaded at (`saveCheckPlan(id, plan, revision)`); a `conflict` error shows a Reload prompt instead of overwriting. When the owner edited the plan, **Use detected plan** calls `resetCheckPlan`; when CI changed since the edit (`detected_differs`) a banner says so. Steps added by hand start disabled. Build settings use the backend names (`target_dir`, `max_parallel_builds`, `min_free_disk_gb`, whole numbers); the current free space is `free_disk_gb` on the setup view.
- **CI watching.** For repositories selected for agents, the Settings tab shows "Watch CI on agent pull requests" and the fix-attempt cap (1 to 10), read and saved on their own (`ciWatchSettings` / `setCiWatchSettings`).
- **Finished work.** `finishChoices` / `setFinishChoice` read and save the owner's standing permission to open pull requests; only a click changes it and merging is never offered. `openPullRequest` publishes one prepared pull request; the backend checks the rules and the emergency stop again.
- The acting person is never sent from the webview: commands take the session's `HumanActor` (aai-reposync refuses machine actors), as approval commands do.

## Wiring steps

Command names, argument shapes and the backend calls are fixed in
`docs/development/INTEGRATION_PLAN.md` (section 3.6 commands, section 7.6
type differences). Each `RepositoriesApi` method in `types.ts` names its
command.

1. **Types.** `types.ts` matches the crates except the PROPOSED types. The app must add `ProjectSetupView` (composed in aai-app from `ProjectStore::profile`, `plan`, `build_settings`, the free space of the build folder's drive and `check_prerequisites`), build `NewConnectedRepo` from `ConnectRepositoryInput` with default policy and templates after cloning, and add the public `RepoSync::agent_branches` (no base filter).
2. **Add Tauri commands** (Rust, in `apps/desktop/src-tauri/src/commands/{git,repo_sync,ci_watch,project_setup}.rs`, registered in `lib.rs`, listed in `commands.list`, allowed in `capabilities/default.json`). Commands marked HA build the crate's `HumanActor` from the session (`state.owner.current()`); never from the webview.

   | Adapter function | Command | Backend call |
   |---|---|---|
   | `listRepositories()` | `repo_sync_list` | `RepoSync::list_repositories` |
   | `remoteBranches(id)` | `repo_sync_remote_branches` | `RepoSync::remote_branches` |
   | `previewWorkBranch(id, to)` | `repo_sync_work_branch_preview` | `RepoSync::preview_work_branch` |
   | `setSettings(id, patch)` | `repo_sync_settings_set` | `RepoSync::set_settings` (HA); audit the returned `SettingsChange` |
   | `confirmRetarget(id, branches)` | `repo_sync_confirm_retarget` | `RepoSync::confirm_retarget` (HA); audit the `RetargetConfirmation` |
   | `agentBranches(id)` | `repo_sync_agent_branches` | NEW `RepoSync::agent_branches` |
   | `staleBranches(id)` | `repo_sync_stale_branches` | `RepoSync::stale_branches` |
   | `requestCleanup(id, branches)` | none yet | leave it out of the adapter |
   | `previewSync(id)` | `repo_sync_preview` | `RepoSync::preview` |
   | `syncNow(id)` | `repo_sync_now` | `RepoSync::sync_now` (HA) |
   | `syncHistory(id, limit)` | `repo_sync_history` | `RepoSync::history` |
   | `ciStatuses(id)` | `ci_watch_status` | `CiWatcher::status_for_repository` |
   | `ciWatchSettings(id)` | `ci_watch_settings_get` | `CiWatcher::store().settings` |
   | `setCiWatchSettings(id, s)` | `ci_watch_settings_set` | `CiWatcher::set_settings` (person checked in the command; audit) |
   | `projectSetup(id)` | `project_setup_get` | `ProjectSetupView` (see step 1) |
   | `detectProject(id)` | `project_setup_detect` | `read_git_facts` + `detect_project` + `save_profile` + `save_detected_plan`, then as `project_setup_get` |
   | `saveCheckPlan(id, plan, revision)` | `project_plan_save` | `ProjectStore::save_owner_plan` (`by` = session user); `Conflict` maps to code `conflict` |
   | `resetCheckPlan(id)` | `project_plan_reset` | `ProjectStore::reset_plan` |
   | `saveBuildSettings(id, build)` | `project_build_settings_set` | `ProjectStore::set_build_settings`, then `build_settings` |
   | `listAccounts()` | `git_accounts_list` | `GitService::list_accounts` |
   | `connectRepository(input)` | `git_connect_repository` | clone into `local_path`, then `GitService::connect_repository` |
   | `assignRepository(id, companyId, projectId)` | `git_repository_assign` | `AppCore::repository_assign` (HA, audited) |
   | `listCompanies()` | `companies_list`, `projects_list` | joined in the adapter |
   | `listEmployees()` | `org_view` (existing) | map to `{ id, name }` in the adapter |

3. **Write the adapter** in a new `lib/api-repositories.ts` (the other `api-*.ts` files show the `call<T>(command, args)` pattern; top-level arguments camelCase), exporting `repositoriesApi: RepositoriesApi`, created once at module level. Loads are keyed by repository id, so a new adapter object does not trigger a reload by itself.
4. **Mount it** in `app/routes.tsx` at `/repositories`:
   ```tsx
   <RepositoriesScreen
     api={repositoriesApi}
     onInstallPrereq={(prereq) => openPrereqPopup(prereq.id)}
     onOpenTask={(taskId) => navigate(`/tasks/${taskId}`)}
     cloneBase="C:\\Code"
   />
   ```
   `onInstallPrereq` receives this screen's `PrereqStatus`; open the popup for that `id` (the popup reads its own install recipe from the backend).
5. **Navigation.** In `app/nav.ts` change the `repositories` entry's `status` from `"planned"` to live.
6. **Events.** When the backend emits sync, CI or settings events, call the screen's reload (wrap the adapter in React Query later if other screens need the same data). Until then the list is read on open, after a sync and after connecting.
