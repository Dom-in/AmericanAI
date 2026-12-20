# aai-digest

The owner's digest: what needs attention, "waiting on you" badges, and a
summary of the day for the Home "Today" panel. No model is involved, nothing
is written, and every number comes from a recorded row.

Status: wired. The desktop commands `digest_needs_attention`, `digest_badges`
and `digest_today` call it (`apps/desktop/src-tauri/src/commands/digest.rs`),
and `aai_app::desktop_notify` reads `needs_attention` every 30 s to raise
toasts, the focus-mode digest and the reminders about decisions that have
waited long (`AttentionItem::since`). The wiring notes below are the original
plan.

## What it answers

| Call | Returns |
|------|---------|
| `DigestReader::needs_attention(owner, now, &AttentionOptions)` | `Vec<AttentionItem>`, most urgent first |
| `DigestReader::badges(owner, &BadgeOptions)` | `Badges`: waiting-on-you in total, per company, per employee; unread notifications; unhandled inbox |
| `DigestReader::waiting_on_you(owner, &BadgeOptions)` | The total only |
| `DigestReader::today(owner, date, utc_offset_minutes, &TodayOptions)` | `TodayDigest` |

`owner` is the comms participant key, `aai_digest::OWNER` (`"owner"`). It
selects the owner's comms inbox; every other source is already the owner's.

### Needs attention

| Kind | Source | Listed while |
|------|--------|--------------|
| `tool_approval` | `tool_approvals` | status `pending` |
| `question` | `employee_questions` | status `open`, and its run and task have not ended |
| `plan_decision` | `planner_sessions` | status `awaiting_approval` or `needs_answers` |
| `assistant_proposal` | `assistant_proposals` | status `open` |
| `inbox_message` | `comms_inbox` for `owner` | `handled_at` is NULL |
| `review` | `tasks` | status `reviewing` |
| `task_blocked`, `task_failed` | `tasks` | status `blocked` / `failed` |
| `run_blocked`, `run_waiting_for_resources` | `agent_runs` | that status, no later run of the same task, task not completed or cancelled |
| `run_failed` | `agent_runs` | as above, and updated within `failure_window` (24 h) |
| `run_stalled` | `agent_runs` | a working status and no checkpoint for `stall_after` (30 min) |
| `notification` | `notifications` | neither read nor dismissed |

Not covered: re-planning proposals (`planner_replans` has no index that
serves a status filter, and this crate adds no migration), recruitment
proposals (not stored in a table), and runs `waiting_for_approval` (their
held call or question is already listed as a `tool_approval` or `question`).

Each item has `kind`, `urgency`, `severity` (0-3), `company` and `employee`
(id, and name when the record still exists), `title`, an optional recorded
`detail`, `since`, and `link` (`screen`, `id`, and the desktop `route` when
one exists).

**Urgency rule** (also on `Urgency`):

1. `decide`: held tool calls, employees' questions, plans awaiting approval
   or answers, inbox approval requests, review requests and escalations.
2. `review`: finished work waiting for review.
3. `broken`: failed, blocked, starved or stalled runs; failed or blocked
   tasks; critical notifications.
4. `message`: other inbox messages; assistant proposals.
5. `info`: other unread notifications.

Within a tier: higher severity first, then whoever has waited longest, then
by id. Severity per kind is tabled in `src/attention.rs`.

### Badges

"Waiting on you" counts decisions only: pending tool calls, open questions,
reviews, plan decisions, unhandled owner inbox messages, open assistant proposals.
Failures are attention items, not badge counts. Each source is counted over
a subquery limited to `BadgeOptions::cap` (1000) rows; a source that reaches
it sets `Count::capped`, and the UI shows "1000+".

Per employee: approvals and questions by `employee_id`, reviews by assignee, inbox
messages by their author.

### Today

The day is `[local midnight, next local midnight)` at a fixed
`utc_offset_minutes` (the owner's offset on that date; +-18 h).

| Section | From |
|---------|------|
| `completed` | `tasks.completed_at` in the day and status still `completed` |
| `started` | `task_status_history` into `in_progress`, each task once |
| `blocked` | `task_status_history` into `blocked`, each task once |
| `reviews_decided` | history from `reviewing`/`testing` to `completed` (accepted) or `in_progress` (sent back) whose actor is the owner |
| `failures` | history into `failed`, and runs that finished `failed` |
| `spend`, `spend_by_company` | `model_usage` rows in the day |
| `needs_you` | the waiting-on-you total |

Each section has a `count` (exact unless `capped`) and up to `list_limit`
items, newest first.

**Spend is never estimated.** `cost_usd` is the sum of recorded
`model_usage.cost_usd`, and `None` when no call that day had one. `pricing`
says `no_usage`, `priced`, `partly_priced` or `unpriced`; `label` is ready to
show: `$1.23`, `$1.23 + 4 unpriced calls`, `unpriced (4 calls)`,
`no usage recorded`, with "(first N calls only)" when the cap was reached.
There are no percentages anywhere in this crate.

## Queries

All SQL is in `src/sql.rs` as constants: read-only `SELECT`s, each with a
bound `LIMIT`, served by indexes from `crates/aai-storage/migrations`.
`tests/query_plans.rs` seeds a busy database and fails on a plain `SCAN` of
any large table or on a hot statement losing its named index.

The crate reads tables directly rather than through `aai-tasks`,
`aai-tools`, `aai-runtime` or `aai-comms`: those services return whole
domain objects without the company and employee names the digest shows, and
none offers bounded counts. If a table changes shape, `sql.rs` and its tests
change with it.

## Wiring notes

Not done here (this crate edits no other crate). Suggested wiring:

1. **aai-app**: add `aai-digest.workspace = true` and hold a
   `DigestReader::new(&db)` on `AppCore` (cheap: it clones the pool).
2. **Commands** in `apps/desktop/src-tauri/src/commands/`, each a thin call:
   - `digest_needs_attention()` with `now = aai_core::now()` and
     `AttentionOptions::default()`;
   - `digest_badges()`;
   - `digest_today(date: String, utc_offset_minutes: i32)`. Take both from
     the webview (`new Date()`, `-getTimezoneOffset()`) so the day is the
     owner's local day.
   Map errors with `CoreError::from(DigestError)`. Add each name to
   `commands.list` and the capability file as for other commands.
3. **Refresh**: re-query on the events that change these tables
   (`task_status_changed`, run started/finished, approval requested/decided,
   notification created/read, comms inbox) rather than polling; the queries
   are bounded, so a refresh is cheap.
4. **Home "Today" panel** (UI_DIRECTION section 8):
   - "Needs you": `needs_attention()` filtered to `decide` and `review`
     tiers, with the empty state "Nothing is waiting for you." when empty;
     `broken` items below as "Problems".
   - "In progress": not in this crate; use the existing running-runs view.
   - "Done today": `today.completed.count` and its items.
   - Spend: show `today.spend.label` as is. Do not compute a budget
     percentage from it; a partly priced total is a lower bound.
5. **Badges**: `badges.waiting_on_you` replaces the status bar's
   `pending_approvals + reviewing_tasks`; `by_company` and `by_employee`
   drive rail and context-list badges; show `count+` when `capped`.
6. **Links**: `link.route` is a desktop route when present. `channel` and
   `notifications` have no route yet: open the notification bell, and for
   inbox items show the message until a channel view exists.

## Review risk rank

`aai_digest::review_risk::rank(&ReviewFacts) -> RiskRank` ranks one item of
the review inbox (FG-06, `aai-app/src/review_inbox`). It is a pure function:
no model, no database, and the same facts always give the same score, level
and reasons. The caller fills `ReviewFacts` from records (the approval's risk
class and tool, the run's undo snapshots, the run report's checks and claims).

| Factor | Points |
|--------|--------|
| The held action's risk class | low 0, medium 10, high 25, critical 40 |
| The held action deletes | 20 |
| The held action reaches outside the workspace (push, publish, install, network) | 10 |
| Files deleted | 15, plus 2 per further file (at most 10 more) |
| A path that looks like a secret (`.env`, keys, credentials, `.ssh/`) | 30 |
| A CI or release pipeline path (`.github/workflows/`, `.gitlab-ci.yml`, ...) | 20 |
| A dependency manifest or lockfile | 10 |
| A database migration | 10 |
| Files touched | 5 to 19: 8; 20 or more: 15 |
| Lines changed (added + removed) | 200 to 999: 8; 1000 or more: 15 |
| A recorded check failed | 20 |
| Files changed and no test was recorded | 10 |
| A claim the record contradicts | 15 |
| A side-effecting call whose outcome is not known | 10 |

The level is the score's band (below 15 low, below 35 medium, below 60 high,
else critical) and never below the held action's own risk class. Every factor
that added points is returned as a reason; files whose size could not be
measured are listed with 0 points, so the owner knows the size is a floor.
`classify_path` and `unified_lines_changed` are public for the inbox's file
list.
