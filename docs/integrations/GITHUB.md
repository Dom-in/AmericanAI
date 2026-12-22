# Git and GitHub

`aai-git` wraps the local `git` command line, manages one worktree per agent,
applies a per-repository change policy, and talks to GitHub's REST API for
pull requests, merges, releases and issue pickup.

**Status: Built and tested against local git and a loopback stand-in for
GitHub; not wired.** The crate was committed on the day this was written
(`738a415`), after most of this document was drafted from the working tree.
Nothing in `aai-app`, `aai-tools`, `aai-workforce` or the desktop uses it: an agent cannot run git operations and the Repositories
screen is a placeholder. Test files (not run for this document):
[local_git.rs](../../crates/aai-git/tests/local_git.rs) (12) and
[worktrees.rs](../../crates/aai-git/tests/worktrees.rs) (6), which need a
`git` executable; [github_provider.rs](../../crates/aai-git/tests/github_provider.rs)
(11), against a loopback server that imitates the REST endpoints;
[service.rs](../../crates/aai-git/tests/service.rs) (11);
[watcher.rs](../../crates/aai-git/tests/watcher.rs) (13). **github.com is
never contacted by any test**, so behaviour against the real API is
unverified.

## Parts

| Module | Role |
|--------|------|
| [local/](../../crates/aai-git/src/local/) | `GitCli`, `Repo`: status, branches, commit with an employee `Identity`, diff with size caps, merge, rebase, clone, fetch, push |
| [worktree.rs](../../crates/aai-git/src/worktree.rs) | `WorktreeManager`: an isolated worktree and branch per agent, persisted in `git_worktrees` |
| [policy/](../../crates/aai-git/src/policy/) | `RepoPolicy`, `evaluate_change(ChangeSet) -> PolicyReport` with `Violation`s |
| [provider/](../../crates/aai-git/src/provider/) | `GitProvider` trait; `GitHubProvider` and `ForgejoProvider` |
| [accounts.rs](../../crates/aai-git/src/accounts.rs), [token.rs](../../crates/aai-git/src/token.rs) | Connected accounts and repositories; tokens in a `TokenStore` under `git-account:<id>` |
| [pr/](../../crates/aai-git/src/pr/) | `PrMode`, `merge_readiness`, PR templates, `TraceStore` |
| [watch/](../../crates/aai-git/src/watch/) | Issue watcher and webhook signature check |
| [untrusted.rs](../../crates/aai-git/src/untrusted.rs) | `Untrusted<T>` wrapper for content fetched from a repository host |
| [service.rs](../../crates/aai-git/src/service.rs) | `GitService`: `connect_account`, `rotate_token`, `connect_repository`, `commit`, `push`, `open_pull_request`, `assess_merge`, `try_auto_merge`, `create_release` |

Forgejo servers use the same parts with their own provider; see
[FORGEJO.md](FORGEJO.md).

Note: `aai_git::ProviderKind` (git hosts) is a different type from
`aai_gateway::ProviderKind` (model providers).

## GitHub

- REST API, version header `2022-11-28`. Works with github.com and with
  GitHub Enterprise Server (`/api/v3`).
- **Authentication: personal access token only** (`AuthKind::PersonalAccessToken`).
  GitHub App installation and OAuth device flow are not implemented.
- Connecting in the app: "Connect GitHub" on its page under Marketplace > Apps, or on the empty
  Repositories screen ([github_account.rs](../../crates/aai-app/src/repos/github_account.rs),
  commands `github_connect`, `github_access`, `github_saved_access`,
  `github_repositories`, `github_disconnect`,
  `github_open_page`). It opens GitHub's page for a fine-grained token with
  these rights filled in, and tries each of them after connecting
  ([access.rs](../../crates/aai-git/src/service/access.rs)):

  | Right | Level | Used for |
  |-------|-------|----------|
  | Contents | read and write | clone, fetch, push branches, merge, releases |
  | Pull requests | read and write | open, label, retarget and follow pull requests |
  | Actions | read | CI watch: workflow runs, jobs and their logs |
  | Issues | read | automations started by a new issue or label |
  | Commit statuses | read | CI watch and automatic merging: services that report commit statuses |
  | Metadata | read | list repositories (GitHub always adds it) |

- One connection: GitHub's own tools for employees (its MCP server, on the same
  page) use the connected account
  ([github.rs](../../crates/aai-app/src/extensions/apps/github.rs)). The token is
  copied into the tools' own keyring entry, follows a replaced token, and is
  removed with the account. Tools connected earlier with a key of their own keep
  it until the owner chooses "Use the connected account". Connecting gives no
  employee access: tools are still checked, allowed and granted one by one.
- From "connect GitHub" to the first pull request: the command
  `pull_request_guide` ([guide.rs](../../crates/aai-app/src/repos/guide.rs))
  reads the state of eight steps from git, the account, the repository, its
  settings, the employees and the tasks. It stores nothing and changes nothing;
  the page `/repositories/guide` calls the commands that existed before.
- What the tools reach on the connected account: the token opens every
  repository it was given, for all companies. So every call is checked outside
  the model ([github_gate.rs](../../crates/aai-app/src/extensions/apps/github_gate.rs)):
  it must name one repository on github.com that is connected to the company of
  the calling employee. Refused altogether: tools without one repository (search,
  notifications, gists, projects, organisations), tools and arguments the list
  does not know, and ids that can belong to any repository. For those, the owner
  can give the tools a separate key limited to chosen repositories; the app does
  not check calls made with such a key.
- Not covered by that check: GitHub itself may answer with content of another
  repository inside an allowed one, such as the title of a linked issue or a
  commit of a fork asked for by its full hash.
- Disconnecting first lists what stops (`github_account_use`): repositories,
  automations, channels and tools. Folders on this computer are not deleted.

  Not requested: Administration
  (branch protection details are reported as unknown), Workflows (a push that
  changes `.github/workflows` is refused by GitHub). GitHub has no Checks
  right for fine-grained tokens, so in private repositories the check runs of
  other services cannot be read. GitHub Actions is read through its workflow
  runs and jobs instead, and commit statuses through the combined status. The
  CI watch then says "some checks not read", never "passing". Automatic merging
  needs every result to be readable: if any is not, it merges nothing, names
  what it could not read and leaves the merge to a person on GitHub. GitHub's
  own merge state (`clean`) does not stand in for unread results.
- The rights are tried once after connecting or replacing a token, and on
  "Check again". The result is kept with its date (`git_accounts.access_json`).
- Browser sign-in (device flow) is not built. The owner would have to register
  an OAuth app on GitHub, switch on "Enable Device Flow" in its settings and
  give its client id (public; no client secret is needed).
- Tokens are held in a `TokenStore`, never in the database; `git_accounts`
  holds a reference. Test `credentials_stay_out_of_urls_config_and_errors`
  checks that the local git wrapper does not leak them into remote URLs, git
  config or error text.

## Pull request modes

`PrMode`:

| Mode | Behaviour |
|------|-----------|
| `Manual` (default) | The PR is prepared and nothing leaves the computer; a person presses "Open pull request", and merges it on GitHub |
| `AutoPr` | A PR is opened automatically; a person merges |
| `AutoMerge` | The PR is merged when `merge_readiness` reports it ready and the repository policy allows. The app does not offer this mode |

The owner picks `Manual` or `AutoPr` per repository ("When an employee
finishes", `aai-app` `repos/finish.rs`). `AutoPr` is a standing permission for
exactly two steps: pushing a task's own branch and opening its pull request
into the work branch. Only a signed-in person who may approve high-risk work
can give it, it is listed under Permissions, it can be taken back there, and
it is read again before each step that reaches GitHub. Work by outside agents
is committed by the app itself (`GitService::collect_work`) and published by
`GitService::publish`, which never forces a push and never merges.

## Local safety properties with tests

| Property | Test |
|----------|------|
| Pushes are never forced by default | `local_git.rs`: `clone_fetch_and_push_never_force_by_default` |
| Merge conflicts are reported and rolled back | `merge_conflicts_are_reported_and_rolled_back` |
| A conflicting rebase is aborted | `rebase_conflict_is_aborted_and_clean_rebase_works` |
| Commits carry the employee's identity | `commits_carry_the_employee_identity` |
| Commands time out with a structured error | `commands_time_out_and_fail_with_structure` |
| Two agents work in isolated worktrees | `worktrees.rs`: `two_agents_work_in_isolated_worktrees` |
| The worktree registry survives a restart | `registry_survives_a_restart` |
| Overlapping changes are reported before integration | `overlapping_changes_are_reported_before_integration` |
| Removing a worktree protects unfinished work unless forced | `remove_protects_unfinished_work_unless_forced` |

## Issue pickup

`IssueWatcher` polls watched repositories for issues, by default only those
labelled `aai`, with conditional requests (ETag) and caps on how many it takes.
A claim is recorded once per issue in `git_issue_claims` so two watchers do
not pick up the same issue. Picked-up issues are handed to an `IssueSink` the
application supplies; none is implemented.

A webhook signature check (HMAC-SHA-256) exists. A desktop application has no
public address to receive webhooks, and no relay exists, so polling is the
only path that could work today.

## Untrusted content

Issue titles and bodies, PR comments and file contents fetched from a host are
returned as `Untrusted<T>`. The wrapper has no `Deref` or `Display`; a caller
must explicitly take the inner value or render it with `render_delimited`.
This forces a decision at each use. It does not make the content safe to
follow as instructions.

## Not built

- Any connection to agents: no tools registered in `aai-tools`, no
  `IssueSink`, no caller of `GitService`.
- Any UI.
- GitHub App and OAuth authentication.
- Providers other than GitHub (GitLab, Bitbucket, Gitea).
- Events: `aai-git` publishes nothing on the event bus. Its record of what
  was done is the `git_trace` table.
- Verification against the live GitHub API.
