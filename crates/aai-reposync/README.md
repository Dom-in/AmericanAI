# aai-reposync

Keeps agent work on a connected repository up to date with the repository's
**work branch**, and holds the owner's per-repository choices about how agents
use it.

**Status: built and tested against real local git repositories; not wired.**
Nothing in `aai-app` or the desktop calls it yet. See [WIRING.md](WIRING.md).

## Per-repository settings (owner only, audit-ready)

| Setting | Default | Meaning |
|---------|---------|---------|
| Selected for agents | off | Agents may work on the repository |
| Keep up to date | off | Watch the work branch and update agent work when it moves |
| Work branch | the default branch | What the clone follows, agents branch from, PRs target (e.g. `dev`, `dev/next`). Must exist on the remote. Not a glob |
| Mode | direct | `direct`: agents push to the repository. `fork`: agents push to the owner's fork (`origin`); the work branch is tracked on an upstream remote |
| Check interval | 5 min (min 1 min, max 1 day) | How often the work branch is checked |
| Strategy | rebase | `rebase` (pushed branches need `--force-with-lease`, which the repository policy must allow) or `merge` (never forces) |
| Agents may create new branches | on | One fresh branch per task from the work branch, pushed, PR into the work branch. Off: only branches the owner assigns to a task |
| Branch pattern | `ai/{employee}/{task-slug}` | Variables `{employee}`, `{task-slug}`, `{task-id}`; a prefix such as `dom/` is part of the pattern |

Every change takes the session's `aai_security::Actor`, refuses anything but
a person, and returns a `SettingsChange` (before, after, who, when, agent PRs
left on the previous work branch).

## What a sync does

When the work branch's remote head differs from the last fully synced one:

1. The clone's checked-out work branch is fast-forwarded (only when clean and
   behind). In fork mode the fork's work branch is then fast-forwarded to
   upstream with a plain push, if the policy allows pushing that branch.
2. Each agent branch (active worktree or open PR) is classified: up to date,
   fast-forward, clean rebase, predicted conflicts, busy (run in progress,
   paused employee, uncommitted changes), not agent-owned, other base, pending
   retarget, lease mismatch, push blocked by policy, needs approval.
3. Clean cases are rebased (or merged) in the worktree and, if the branch was
   pushed, pushed through `GitService` (policy enforced). A rebased branch is
   force-pushed only with `--force-with-lease=refs/heads/<b>:<sha>` and
   `--force-if-includes`, where `<sha>` is the remote head the plan recorded
   and that AmericanAI or the agent pushed; anything newer fails the push.
4. Conflicts are aborted (worktree left clean) and the owning employee gets
   one task, `Rebase PR #N onto <work>: conflicts in X, Y`, created as the
   system with origin `repo_sync:<repository id>`. One open task per branch.
5. Busy branches are deferred and retried at the next check.

Never: rewriting the work, default or a protected branch; touching branches
with no owning employee; merging, opening or retargeting a PR without the
owner's confirmation; deleting branches; force without lease.

## Change detection

Polling only: `git fetch` in the local clone through aai-git, on the
interval, with exponential back-off on failures (capped at one hour) and a stop
after three authentication failures in a row (the owner is notified; saving
the settings resumes). **Webhooks are out of scope**: a desktop application has
no public endpoint to receive them. GitHub conditional requests (ETag) would
spare the fetch; aai-git has no branch-head call for it yet (see WIRING.md).

## CI

Pushes go through git with server-side protections and CI intact; nothing
here skips checks. A branch is only pushed when its head actually changed, so
an unchanged base does not start CI runs. Work branches such as `dev/next`
(matched by CI globs like `dev/**`) work like any other branch.

## Tests

`tests/sync.rs` and `tests/settings.rs` use a bare "remote", the managed
clone with agent worktrees, and an outsider clone, all in temp dirs. They are
skipped with a message when `git` is not installed.
