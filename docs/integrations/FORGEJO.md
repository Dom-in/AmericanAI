# Forgejo

RivoBot works with repositories on any Forgejo server: Codeberg or one you run
yourself. It uses the same parts as GitHub (`aai-git`'s `GitProvider`). Only the
provider that talks to the server is different:
[forgejo.rs](../../crates/aai-git/src/provider/forgejo.rs).

**Status: in the app, from v0.1.5.** Tested against a loopback stand-in that
answers with the response shapes from Forgejo's own swagger file. **No test
contacts codeberg.org or any real server**, so behaviour against a real server is
not tested.

## Sources

Every endpoint was checked on 2026-12-22 against:

- [API usage](https://forgejo.org/docs/latest/user/api-usage/): the
  `Authorization: token …` header, `page`/`limit` paging, the `Link` header and
  the maximum page size (50 by default).
- [Access token scopes](https://forgejo.org/docs/latest/user/token-scope/).
- The swagger file a Forgejo 17 server publishes at `/swagger.v1.json` (read on
  Codeberg). Each call in `forgejo.rs` names the swagger operation it uses.

## Connect

**Marketplace > Apps > Forgejo > Connect Forgejo**. Like GitHub, only the owner or an admin may connect or
disconnect, and the audit log records it (`forgejo_connect`,
`forgejo_token_replace`, `forgejo_disconnect`) without the token.

1. **Server address.** `codeberg.org` or `https://git.example.com`. `https://` is
   required; `http://` only for `localhost`, `127.0.0.1` or `[::1]`. The address
   may not contain a user name, `?` or `#`. A trailing `/api/v1` is accepted.
2. **Token.** Made on the server under **Settings > Applications** (the dialog
   opens that page). Scopes:

   | Scope | Why |
   | --- | --- |
   | `write:repository` | clone, push, pull requests, statuses, Actions runs |
   | `write:issue` | labels and comments on pull requests (Forgejo keeps them with issues) |
   | `read:user` | which account the token belongs to |

3. The app reads `GET /user`, then probes each right with a request that changes
   nothing (an empty `POST` that Forgejo answers with 422 when the right is
   there). The access report lists the rights that are missing and what to do.

Before sending anything, the app refuses a token that looks like a GitHub token
(`ghp_`, `github_pat_` and the like), so a GitHub token is never sent to another
server. The token is kept in the same protected password store as GitHub tokens
(`git-account:<id>`), is never written to a log, and is sent only to the server
it was connected for. Git over HTTPS uses the login as user name and the token as
password.

## What works

| Area | Forgejo endpoint |
| --- | --- |
| Account, repositories the token reaches | `GET /user`, `GET /user/repos` (owned, collaborator and team repositories) |
| Connect a repository | `GET /repos/{owner}/{repo}` |
| Open a pull request | `POST /repos/{owner}/{repo}/pulls`, then labels by name through `POST …/issues/{n}/labels`. Drafts get the `WIP: ` title prefix, Forgejo's own draft marker |
| Reviewers, assignees | `POST …/pulls/{n}/requested_reviewers`, `PATCH …/issues/{n}` |
| Test results | `GET …/commits/{ref}/status` (combined commit status, which Forgejo Actions also writes) |
| Merge readiness | pull request, reviews (`GET …/pulls/{n}/reviews`), statuses and the branch's protection (`GET …/branches/{b}`, `GET …/branch_protections/{name}` when the token may read it) |
| Merge | `POST …/pulls/{n}/merge` with `merge`, `squash` or `rebase` and the head commit; the merge commit is read back from the pull request |
| Issues | `GET …/issues?type=issues`; a filter on several labels is applied in the app, because Forgejo matches any of them |
| Comments, labels | `POST …/issues/{n}/comments`, `POST`/`DELETE …/issues/{n}/labels` |
| Releases | `POST …/releases` |
| Actions runs | `GET …/actions/runs` |
| Tasks from review comments (from v0.1.6) | `GET /users/{username}`, `GET …/pulls/{n}/reviews` (all pages) and `GET …/pulls/{n}/reviews/{id}/comments`, polled. See below |
| Fix tasks when tests fail (from v0.1.6) | `GET …/pulls/{n}`, `GET …/actions/runs?head_sha=…` and `GET …/commits/{sha}/status` (all pages), polled; no webhook. See below |

## Fix tasks when tests fail

Switched on per repository under **Repositories > the repository > Settings >
CI on agent pull requests**, as for GitHub. The CI watch (`aai-ciwatch`) polls
each open pull request an employee made, with the same cadence, attempt cap,
pauses, emergency stop and owner notice as for GitHub. Only routes from
Forgejo's swagger file are used ([forgejo.rs](../../crates/aai-ciwatch/src/forgejo.rs)):

- `GET /repos/{owner}/{repo}/pulls/{index}`: still open, and the head commit.
- `GET /repos/{owner}/{repo}/actions/runs?head_sha=…`: the Actions runs of
  that commit. While one is still running nothing is decided; a run that waits
  for approval (`blocked`) shows as "a maintainer must approve".
- `GET /repos/{owner}/{repo}/commits/{sha}/status`, every page: the newest
  status of each context. Forgejo Actions writes one per job.

What counts as the agent's failure: a failing (`failure` or `error`) status
from another service, or a failing status from Forgejo Actions when a run of
that commit failed. Forgejo reports a cancelled job as `failure` too, so when
the runs were only cancelled, no task is made. A token that may not read the
statuses or runs leaves the result "partly read", never "passed".

Forgejo's API has no route for job logs, so the fix task names the failed
checks and their descriptions instead of log lines, and tells the employee to
run the failing tests locally. Everything from the server sits inside an
untrusted fence (`forgejo-ci`) and secret-shaped text is removed first.

## Tasks from review comments

Switched on per repository under **Repositories > the repository > Settings >
Turn review comments into tasks**, as for GitHub: list the Forgejo user names
whose comments count. Each name is looked up once (`GET /users/{username}`) and
authors are matched by the account id, not the name. Forgejo user names may
contain dots.

Per open agent pull request the watch reads every page of
`GET /repos/{owner}/{repo}/pulls/{index}/reviews` and, for each submitted,
not dismissed review with comments, `GET …/reviews/{id}/comments` (at most 50
such reviews per pull request). The text of a `COMMENT` or `REQUEST_CHANGES`
review and the comments on lines become one task, with the same settle time,
cap, approval reset, pauses and emergency stop as for GitHub. Drafts
(`PENDING`), dismissed reviews, review requests and anyone not listed are
ignored. Forgejo lets a reply join an earlier review, so the lists are read
whole each time, without ETags. The comments sit inside an untrusted fence
(`forgejo-review-comments`), and secret-shaped text is removed first.

## What does not work, and how the app says so

These read GitHub's own APIs, so they are switched off for Forgejo repositories.
The control is greyed out and the reason is shown next to it:

- **Automations started by events** (new issues, labels, review comments): the
  repository cannot be chosen in the trigger dialog.
- **Updates in a channel**: Forgejo repositories cannot be ticked.
- **Separate tools for employees**: Forgejo has no hosted tool server like
  GitHub's. Employees work through branches and pull requests.
- **Release notes written by the server**: Forgejo has no such endpoint; asking
  for them returns "not supported" instead of a release without notes.

The Forgejo page in the Marketplace lists the same items under **Not available
for Forgejo yet**.

## Gitea

Not supported. Gitea's API looks the same, but differs in the parts used here
(merge options, the Actions runs answer, removing a label), so it is refused
rather than half working.

## Logo

Forgejo publishes no brand or trademark page (forgejo.org/brand and
forgejo.org/trademark answer 404 on 2026-12-22), so the app shows its own icon;
see [LOGOS.md](LOGOS.md).
