# aai-toolkit

Tools that let an AI employee work through the platform's services: its own git
worktree, the web, its memory, its tasks and the company's messaging. Every tool
is an `aai_tools::Tool` and is called only through the `ToolRegistry`, which
checks permissions, assesses risk, applies the company's approval policy,
audits the call and fences untrusted output.

```rust
pub fn register_toolkit(
    registry: &mut ToolRegistry,
    services: ToolkitServices,
) -> Result<Vec<String>, ToolError>;

pub struct ToolkitServices {
    pub db: Db,                          // read-only: resolves run company / employee / task
    pub git: Option<GitTools>,           // GitService + WorktreeManager (+ commit e-mail domain)
    pub browser: Option<BrowserService>,
    pub memory: Option<MemoryService>,
    pub tasks: Option<TaskService>,
    pub comms: Option<CommsService>,
}
```

A family is registered only when its service is present (`task.comment` needs
`comms`). The function returns the ids registered, and fails if an id is
already taken.

## Tools

Risk is the descriptor's baseline. "Assess" shows when one call is raised.

| id | permission | risk | effect | behaviour |
|---|---|---|---|---|
| git.status | git.read | Low | Read | Branch, ahead/behind and changed files of your worktree; says how to start one if none exists. |
| git.diff | git.read | Low | Read | Bounded diff of working/staged/unstaged changes or the whole task branch; repo-relative paths only. |
| git.log | git.read | Low | Read | Commits on your task branch (or history); the default branch when you have no worktree. |
| git.branch | git.write | Medium | Write | `start` creates your worktree on a new task branch; `create`/`switch` inside it. Default, protected and other worktrees' branches refused. |
| git.commit | git.write | Medium | Write | Stages `all` or listed paths and commits as the employee (no-reply identity); policy refusals come back as structured findings, nothing committed. |
| git.push | git.push | High | External | Pushes the worktree's current branch to origin. Never forced; no force argument exists. |
| git.open_pull_request | git.pr | High | External | Opens a PR in AutoPr/AutoMerge mode; in Manual mode only prepares it and says it was NOT opened. There is no merge tool. |
| web.search | web.search | Low (Medium for a metered provider) | External | Searches the configured provider; clear error explaining configuration when none is set. Results untrusted. |
| web.fetch | web.fetch | Low | Read | Fetches a page through BrowserService (SSRF policy, robots.txt, rate limits, domain rules, cache) and returns its `to_model_context`. |
| research.start | web.fetch | Low | Write | Opens (or resumes) the research session bound to this employee and task, with page/time budget. |
| research.search | web.search | Low | External | Search counted against the session. |
| research.fetch | web.fetch | Low | Read | Fetch counted against the session; keeps the page for citing. |
| research.cite | web.fetch | Low | Write | Records a citation; the quote must occur verbatim in a page fetched in this session. |
| research.citations | web.fetch | Low | Read | Lists the session's numbered citations (markdown). |
| research.finish | web.fetch | Low | Write | Closes the session. |
| memory.remember | memory.write | Low (Medium for project/department/company scope) | Write | Stores knowledge in a scope resolved from the run (employee, task, project, department, company). Secrets rejected; `instruction` kind not writable. |
| memory.search | memory.read | Low | Read | Searches only the run's own scopes (task, project, employee, department, company, shared). Untrusted. |
| knowledge.search | memory.read | Low | Read | Searches the owner's Knowledge Base, only documents the run's employee may read at that moment. Untrusted. |
| knowledge.read | memory.read | Low | Read | Reads one such document, part by part; the same check again. A document out of reach is reported like a missing one. Untrusted. |
| task.get | task.read | Low | Read | Task (default: the run's) with criteria status, links, result and discussion digest. Untrusted. |
| task.list | task.read | Low | Read | Your tasks, your department's, or a task's subtasks. |
| task.search | task.read | Low | Read | Relevance search over this company's tasks. |
| task.update_progress | task.write | Low | Write | Self-reported progress note on your own task. |
| task.add_link | task.write | Low | Write | Adds a commit/PR/document/URL link to your own task. |
| task.record_result | task.write | Medium | Write | Records summary, deliverables, what changed, follow-ups. Evidence descriptions go into the completion report as claims; nothing is marked verified. |
| task.propose | task.propose | Medium | Write | Creates a Backlog task, unassigned, pending manager/owner triage; rationale posted to its discussion mentioning the manager. Max 10 per run. |
| task.comment | task.write | Low | Write | Comment / question / blocker in a task discussion of this company; mentions must be colleagues. |
| message.send | message.send | Low (owner: Medium, announcements: High) | External | Direct message to a colleague or the owner, or post in a team/department/project channel of this company. |
| message.read_inbox | message.read | Low | Read | Your inbox entries. Untrusted. |
| message.read_channel | message.read | Low | Read | A channel, task discussion or thread you may read. Untrusted. |
| message.mark_handled | message.read | Low | Write | Marks your own inbox entries handled. |
| message.escalate | message.send | Low | External | Escalates to your manager (owner if none) in the task discussion or directly. |

Permission strings are in `aai_toolkit::perm` (`perm::ALL` lists all 13).

### web.fetch versus http.fetch

`http.fetch` (in `aai-tools`) is a raw HTTP client: it returns the response body
as text and does nothing about robots.txt, per-host rate limits, domain rules,
content extraction or prompt-injection warnings. `web.fetch` goes through
`BrowserService`: private and loopback addresses are blocked (DNS pinned),
robots.txt is respected, hosts are rate limited, responses are cached, HTML is
converted to readable markdown with provenance, and the content comes back
fenced with injection warnings. Employees doing research should get
`web.fetch`; `http.fetch` remains for calling JSON APIs.

### Proposed tasks

`task.propose` creates the task in `Backlog` (`aai_toolkit::PROPOSAL_STATUS`),
unassigned, with `responsible_manager` set to the proposer's manager. The
scheduler only picks `Ready` tasks and claiming needs `Ready`/`Assigned`, so a
proposal cannot run until a manager or the owner moves it to Ready or assigns
it. It is a top-level task of the run's project by default; `as_subtask=true`
attaches it to the run's task, which then cannot complete while the proposal is
open, so it is opt-in. The proposer, title and rationale are recorded in the
description and the status history (actor `Employee`).

## Security model

- Identity comes from the `ToolContext` only: company, employee, task. `Org::run`
  checks the employee and the run task belong to the run's company and refuses
  the call otherwise. No schema has a company, employee-identity or filesystem
  path argument (all schemas are closed objects).
- Ids passed by the model (tasks, employees, channels, threads) are checked
  against the run's company; another company's object reads as `not_found`, the
  same as a missing one, so ids cannot be probed.
- Writes to tasks are limited to the employee's own task (assignee or run task)
  and are attributed `Actor::Employee(ctx.employee_id)`.
- git works only on repositories connected to the run task's project and only
  in the employee's own Active worktree for that task. Pathspecs are
  repository-relative; absolute, `..`, drive, `:`-magic, option-like and NUL
  paths are rejected.
- Text from outside (pages, search results, task text, discussions, messages,
  commit messages, memories) is marked untrusted, so the gatekeeper fences it.
  No tool output grants anything.
- Outward or destructive actions carry the risk the approval policy needs:
  push and PR are High (held under the default `AskForHighRisk`); company-wide
  announcements are High; owner messages, company memories, results and
  proposals are Medium.
- Comms rate limits and duplicate suppression come back as `policy_denied`
  saying the message was NOT sent.

## Proposed `permissions_for` (crates/aai-workforce/src/tools.rs)

Replace the match with (perm = `aai_tools::perm`, tk = `aai_toolkit::perm`):

```rust
let granted: &[&str] = match t.as_str() {
    "fs.read" => &[perm::FS_READ, perm::FS_LIST, perm::FS_SEARCH],
    "code.search" => &[perm::FS_LIST, perm::FS_SEARCH],
    "fs.write" | "docs.write" => &[perm::FS_WRITE, perm::FS_EDIT, perm::FS_MOVE, perm::FS_DELETE],
    "shell.run" => &[perm::SHELL_RUN, perm::SYS_INSPECT],
    "build.run" | "tests.run" => &[perm::BUILD_CARGO],
    "git" => &[tk::GIT_READ, tk::GIT_WRITE, tk::GIT_PUSH, tk::GIT_PR],
    "web.search" => &[tk::WEB_SEARCH, tk::WEB_FETCH],
    "web.fetch" => &[tk::WEB_FETCH, perm::HTTP_FETCH],
    "task.manage" => &[tk::TASK_PROPOSE],
    "message.send" => &[tk::MESSAGE_SEND],
    _ => &[],
};
```

and grant every employee a baseline, independent of org grants, because an
employee cannot do its own task without reading it, reporting on it, reading its
inbox or keeping notes:

```rust
for p in [tk::TASK_READ, tk::TASK_WRITE, tk::MESSAGE_READ, tk::MEMORY_READ, tk::MEMORY_WRITE] {
    set.grant(p);
}
```

`git` includes push and PR because both are High risk and therefore held for
approval under the default policy; a company that wants employees never to push
should not grant `git`, or aai-org could split `git.push` / `git.pr` into their
own grants. If a baseline is not wanted, `task.manage` could carry
`TASK_READ, TASK_WRITE, TASK_PROPOSE` and `message.send` could carry
`MESSAGE_SEND, MESSAGE_READ`; aai-org has no memory grant today, so memory would
then need a new grant (for example `memory`).

`unbacked_tools` must then ignore the baseline (it checks a single grant's
mapping, so it keeps working if the baseline is added outside the match).

Org grants still without any tool: `browser` (page automation; `web.fetch`
covers reading), `image.generate`, `deploy`, `db.query`, `data.analyze`,
`security.scan`.

## Integration notes

- `ToolContext` must carry `company_id` and, for task and git tools, `task_id`.
- `WorktreeManager`'s managed root should sit inside the company workspace
  (for example `<workspace>/worktrees`) so the fs.* tools can edit worktrees;
  `git.branch start` says when the worktree is outside the workspace. Because
  workspaces are per company, the host needs one `WorktreeManager` root per
  company workspace (or a shared root mounted into each).
- Repositories must be connected to a project with a `local_path`.
- Research sessions are bound by the session `created_by` label
  (`employee:<id> task:<id>`); pages kept for citing are held in memory, so
  after a restart a page must be fetched again before it can be cited.
