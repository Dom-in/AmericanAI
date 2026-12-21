# Communication

`aai-comms` is the messaging layer between employees and the owner: channels,
typed messages, per-task discussion, inboxes, search, and a separate service
that turns system events into owner notifications.

**Status: Built, tested and in the app.** `AppCore` builds `CommsService` with
the organisation as its `Directory`
([adapters.rs](../../crates/aai-app/src/adapters.rs)) and runs
`NotificationService::forward_bus_events`. Crate tests are in
[crates/aai-comms/tests/it/](../../crates/aai-comms/tests/it/); the app's own are
`team_chat*.rs` and `communication.rs` in
[crates/aai-app/tests/](../../crates/aai-app/tests/).

## Two screens, one store

| Screen | For |
|--------|-----|
| **Chat** (`/chat`) | The person and one employee. A message there can wake the employee ([team_chat/](../../crates/aai-app/src/team_chat/)) |
| **Communication** (`/communication`) | Channels with chosen members, announcements to a company, and the record of what employees wrote to each other and about tasks, with search and filters by company, person and kind |

Communication is not a second chat. The person's own conversations with
employees are listed there to be found, and go on in Chat. Conversations between
employees and task discussions can only be read there.

### Who sees what

- Every call needs the `employee.message` permission: the owner and admins have it,
  managers for their companies; approvers and viewers do not. Asking for another
  company is refused and audited.
- The company scope is part of every query
  ([service/record.rs](../../crates/aai-comms/src/service/record.rs)), so a
  conversation outside it reads like one that does not exist.
- What an employee and *another person* wrote to each other is left out for
  everybody else, the owner included.
- Creating, changing and archiving a channel and every message sent are audited, without the words.

### Channels and announcements start no work

A message in a channel or an announcement goes to its readers' inboxes. The next time
such an employee works, one line in their instructions says how many wait
([team_chat/news.rs](../../crates/aai-app/src/team_chat/news.rs)), and they read them
with `message_read_inbox`. Nothing wakes, so two employees cannot keep each other busy
through a channel. For the same reason these messages are not on the event bus, where
an automation could answer its own post; the window gets the empty Tauri event
`aai://communication-changed` instead. The rate guard, pauses and the emergency stop
apply to what employees write, as everywhere.

## Model

| Type | Notes |
|------|-------|
| `Participant` | The owner or an employee ([src/participant.rs](../../crates/aai-comms/src/participant.rs)) |
| `ChannelKind` | `Direct`, `Team`, `Department`, `Project`, `Announcements`, `Task` |
| `MessageKind` | 16 kinds from `Chat` to `SystemNotice`; structured kinds carry a typed payload |
| `Directory` | Trait the application implements: `manager_of`, `can_announce`, `department_members`, `display_name` |
| `GuardConfig` | Default 30 messages per 60 s per author per channel; duplicate window 30 s; the owner is never limited |
| `CommsConfig` | `max_body_chars` 32000, `max_attachments` 32 |

Tables are prefixed `comms_` plus `notifications` (migration `0009`).

## Public API

`CommsService::new(db, bus, Arc<dyn Directory>)`
([src/service/](../../crates/aai-comms/src/service/)):

| Area | What it offers |
|------|----------------|
| Channels | Get-or-create direct and task channels, create team channels, department channel populated from the directory, rename, topic, archive |
| Messages | Post, edit (author only), soft delete, threads, paging in both directions |
| Task discussion | `comment_on_task`, a digest of the discussion bounded by a budget, so a replacement model can read what was said |
| Inbox | Mentions by reference id, direct messages, structured requests; mark handled |
| Escalation | `escalate` posts in the task discussion to the manager, or to the owner when there is no manager, and publishes `agent_requested_help` |
| Read state, presence | Unread counts per channel, last seen |
| Search | FTS5, with a `LIKE` fallback when the index is unavailable |
| Record | `record`, `record_messages`, `record_search`: what a person may look back on across companies; `channel_news`: how many channel messages wait for an employee |
| Summaries | Deterministic extraction of decisions, blockers and completions; an application `Summariser` can replace it |

`NotificationService::new(db, bus)`
([src/notification/](../../crates/aai-comms/src/notification/)): preferences
including quiet hours, `notify`, `notify_event`, `forward_bus_events` (a loop
mapping bus events to notifications), listing, `mark_read`, `dismiss`.

Message activity is broadcast as `CommsEvent` (message posted, edited,
presence changed and so on) on a channel owned by this crate, not on the core
bus.

## Invariants and tests

| Invariant | Test |
|-----------|------|
| One direct channel per unordered pair, also under concurrency | `channels.rs`: `direct_channel_is_unique_per_unordered_pair`, `concurrent_get_or_create_yields_one_channel` |
| Non-members cannot post to or read team channels | `channels.rs`: `non_members_cannot_post_or_read_team_channels` |
| A direct conversation stays between its two members | `channels.rs`: `a_direct_conversation_stays_between_its_two_members` |
| Announcements need permission from the directory | `channels.rs`: `announcements_need_permission_from_the_directory` |
| Mentions come from reference ids, never from message text | `inbox.rs`: `mentions_come_from_reference_ids_not_from_text` |
| Structured messages cannot be forged in another author's name | `payloads.rs`: `structured_messages_cannot_be_forged_in_someone_elses_name` |
| An agent chatter loop is cut off by the rate guard | `guard.rs`: `an_agent_chatter_loop_is_cut_off` |
| Search treats hostile query text as text | `search.rs`: `hostile_query_text_is_safe_with_fts5`, `hostile_query_text_is_safe_with_like` |
| A flapping account does not produce a notification storm | `notifications.rs`: `a_flapping_account_does_not_spam` |
| The record stays inside the person's companies and leaves other people's talks out | aai-app `communication.rs`: `the_record_stays_inside_the_companies_and_leaves_other_peoples_talks_out` |
| A channel message starts no work | aai-app `communication.rs`: `a_channel_message_starts_no_work_and_the_next_run_is_told_of_it` |
| Malformed event payloads never panic the mapper | `mapping.rs`: `malformed_payloads_never_panic_and_still_read_sensibly` |

## Known gaps

- Employees who work through an outside AI app (Claude Code and the like), or who may
  use no tools, are not told of channel messages. The app says so beside the message box.
- An employee who mentions a colleague in a team channel adds that colleague to it.
- Unread channel messages are counted on the page, not on the rail.
- **The notification mapper was written against payload shapes that the
  publishers do not send** in several cases (model names as strings, approval
  flags, display names). See [EVENTS.md](EVENTS.md), inconsistencies 1 to 4.
  The mapping tests construct payloads by hand, so they pass regardless.
- The mapper has no case for the core `milestone_reached` kind; it derives a
  milestone notification from `project_updated`.
- `task_commented` exists in `EventKind` but `comment_on_task` does not
  publish it.
- `forward_bus_events` reads the lossy bus; a lagged subscriber misses
  notifications.
- Notifications are records in the database. Nothing shows a Windows toast;
  "quiet hours" decides a flag on the record.
- Message bodies are stored unencrypted. Membership is enforced by this
  service from the caller-stated `Participant`.
