# Wiring aai-ciwatch into the app

Status (v0.1.1): wired. `aai-app/src/repos.rs` builds the watcher with
`StoredAccountClients`, `TaskServiceSink`, `RepoSyncSelection` and the app's
`AppGuards` (work gate and owner notifier, `repos/guard.rs`), ticks it every
60 s with repository sync, and the `ci_watch_*` Tauri commands call it. The
Repositories screen shows the CI badges and the settings switch.

## What the app constructs

```rust
let watcher = Arc::new(CiWatcher::new(
    db.pool().clone(),
    Arc::new(StoredAccountClients::new(db.pool().clone(), token_store.clone())), // aai_git::TokenStore
    Arc::new(TaskServiceSink::new(task_service.clone(), db.pool().clone())),
    Arc::new(AppOwnerNotifier { .. }),   // see "Owner notification"
    Arc::new(AppWorkGate { .. }),        // see "Emergency stop and pauses"
    Arc::new(RepoSyncSelection::new(db.pool().clone())),
));
```

### Scheduler

Call `watcher.tick(aai_core::now())` from the app scheduler every 60 s. A tick
is bounded (`WatchConfig::max_prs_per_tick`, default 20) and only polls PRs
whose `next_check_at` has passed, so the real cadence per PR is:

| CI state | Next poll |
|---|---|
| pending, none yet, waiting for approval | 3 min |
| passed, failed and handled | 10 min |
| cancelled, infrastructure failure | 15 min |
| poll error | 3 min doubling per consecutive error, max 1 h |
| rate limited | the whole repository waits until GitHub's reset time |

Overlapping calls are safe: a second concurrent `tick` returns `busy`. Log
each `TickReport` entry at debug level; `errors` and `Err` outcomes at warn.

### Emergency stop and pauses (`WorkGate`)

- `emergency_stopped()`: read the same persisted flag the title-bar Stop
  sets. While it is engaged a tick makes no GitHub request and creates nothing.
  It is re-checked between repositories and between PRs.
- `employee_paused(employee)`: true when an active `org_pauses` row covers the
  employee, the employee's department (or a parent) or the company. Use the
  same aai-org query the worker uses. A failure found while paused is not
  claimed; the PR is polled again and the task is created after resuming.

### Owner notification (`OwnerNotifier`)

`attempts_exhausted(&OwnerAlert)` is called once per failing streak when the
attempt cap is reached. Implement it with the existing notification/inbox
path (`aai-comms` owner notification), using `alert.message()` as the text and
linking `alert.last_task`. `alert.failing` holds job and step names from the
PR's workflow files: render as plain text, never as markup. Returning `Err`
un-claims the failure so the next poll tries again.

### Fix tasks (`TaskServiceSink`)

Creates the task as `Actor::System` with origin `ci_watch:<repository id>`,
status Ready, priority High, assigned to the employee who opened the PR, in
the employee's company and the source task's project. Loop guards that look at
`origin` can recognise these tasks. The description fences all CI text with
`aai_tools::fence_untrusted` (source `github-actions-ci`).

## App commands (Tauri)

| Command | Calls | Notes |
|---|---|---|
| `ci_watch_settings_get(repository_id)` | `watcher.store().settings(repo)` | `{enabled, max_fix_attempts}` |
| `ci_watch_settings_set(repository_id, enabled, max_fix_attempts)` | `watcher.set_settings(..)` | owner only; audit-log it like other repository settings |
| `ci_watch_status(repository_id)` | `watcher.status_for_repository(repo)` | list for the PR list |
| `ci_watch_pr_status(repository_id, pr_number)` | `watcher.status(repo, pr)` | detail |

No command re-runs a workflow: the crate is read-only on GitHub on purpose.

## UI: CI badges on the agent PR list

Per row, from `PrCiStatus`:

- Badge from `state`: `pending` (spinner), `passed` (green), `failed` (red),
  `cancelled` / `infrastructure` (grey, tooltip "not counted against the
  agent; checking again later"), `action_required` (amber, "a maintainer must
  approve the run on GitHub"), `none` / `unknown` (no badge).
- `failing`: list of `job › step` names under a failed badge (plain text).
- `fix_task`: link to the task (`/tasks/<id>`), with `attempts / max_attempts`
  ("fix 2 of 3").
- `owner_notified_at`: a "needs you" marker: the cap was reached.
- `possibly_flaky`: "flaky?" chip listing the steps that failed and then
  passed on a re-run of the same commit.
- `last_error` and `next_check_at`: small print ("GitHub rate limit, next
  check 14:05").

Repository settings screen: a "Watch CI on agent PRs" switch and an attempts
field (1 to 10, default 3), shown only for repositories selected for agents.

## Shared repository selection with aai-reposync

aai-reposync owns the owner's choice of repositories agents work on
(`repo_sync_settings.selected_for_agents`, plus its keep-up-to-date tick and
work branch). This crate does not duplicate it:

- A repository is watched only when `ci_watch_settings.enabled = 1` **and**
  `RepoSelection::selected` is true. `RepoSyncSelection` reads
  `repo_sync_settings.selected_for_agents` (only that column and
  `repository_id`), so deselecting a repository in the reposync UI stops CI
  watching without touching this crate's setting; re-selecting resumes it.
- Present the CI switch in the same repository card as reposync's "Selected
  for agents" / "Keep up to date" switches.
- When reposync rebases or merges an agent branch and pushes, the PR head SHA
  changes; this crate sees the new head on its next poll, drops what it knew
  about the old head, and the attempt counter carries over (a push that is
  not a fix does not reset the streak; only a green head does).
- If aai-reposync later exposes a typed selection API, implement
  `RepoSelection` over it instead of the SQL read.

## Which PRs are watched

Open PRs in `git_trace` with `pr_state = 'open'` and an `employee_id` (written
by `aai_git::GitService` when an employee opens a PR). PRs opened by people are
never watched. A PR stops being watched when GitHub reports it closed or
merged, or when `git_trace` says so.

## Should move into aai-git

`aai_git`'s REST client (`provider::http::ApiClient`) is crate-private, so
this crate has its own small `GitHubApi` trait and `RestGitHub` on the same
reqwest + rustls stack with the same rules (no redirects with the token,
versioned headers, typed rate-limit errors, URLs stripped from errors). Once
aai-git's token handling settles, move `get_json` (conditional GET) and
`job_log_tail` (redirect to signed storage without the token, `Range` tail,
download cap) into `GitProvider` and implement `ClientFactory` over
`ProviderFactory`.

## Bounds and safety summary

- Per failed job, at most the last 64 KiB of the log is fetched (`Range`); if
  the server ignores `Range`, at most 16 MiB is downloaded and only the tail
  kept. Per step at most 8 KiB of excerpt; per task at most 24 KiB of error
  lines and excerpts together; at most 4 failed runs and 6 failed jobs.
- Tokens: the Authorization header is marked sensitive, never sent to the
  signed log URL, and errors carry only status and GitHub's message. The API
  base must be https; plain http is accepted only for a loopback address
  (local stand-ins), and a log redirect may be http only from and to loopback.
- Secrets in logs: GitHub masks only registered secrets, so the whole CI
  report (error lines, excerpts, check titles) goes through
  `aai_security::redact::redact` before it is fenced and stored in the task.
- One task per (PR, head SHA), claimed in `BEGIN IMMEDIATE`; a failed task
  creation un-claims and does not count the attempt.

## Review comments (`comments/`, migration 0100)

`CiWatcher::tick` checks review comments after CI, with the same client, gate,
repository selection and back-off; there is no second timer. It has its own
switch (`pr_comment_settings`), so it works with CI watch off.

- Who counts: the accounts the owner listed, from the moment they were listed.
  A login is looked up once, when it is listed (`users::find_user`), and
  authors are matched by GitHub's numeric id. An entry without an id matches
  nobody and is not shown; the owner lists it again.
- What is read: `GET /pulls/{n}/reviews` and `GET /pulls/{n}/comments`, all
  pages up to 1000 entries (past that the PR reports an error instead of
  silently missing the newest). The general conversation is not read. GitHub's
  REST API does not say whether a thread was resolved, so a resolved comment
  that was never handled still becomes a task.
- When: after 2 quiet minutes (15 at most), and not while the last comment
  task is still ready, assigned or in progress.
- Cap: `max_fix_tasks` per PR, then one owner notification. An approval by a
  listed reviewer resets the count. The text of an approval is not a request.
- Once per comment: `pr_comment_handled`. A later edit of a handled comment is
  not read again.
- App side: `aai-app/src/repos/pr_comments.rs`, commands `pr_comments_*`.

Another feature that reads GitHub lists can use `api::GitHubApi`,
`comments::parse::fetch_list` (conditional, all pages) and
`comments::Reviewers` (allow-list with a start time).
