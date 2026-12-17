# Communication

`aai-comms` is the messaging layer between employees and the owner: channels,
typed messages, per-task discussion, inboxes, search, and a separate service
that turns system events into owner notifications.

**Status: Built and tested; not wired.** Tests are in
[crates/aai-comms/tests/it/](../../crates/aai-comms/tests/it/): `channels.rs`
(11), `messages.rs` (7), `inbox.rs` (8), `discussion.rs` (4), `guard.rs` (5),
`notifications.rs` (6), `mapping.rs` (11), `search.rs` (6), `payloads.rs` (3),
`read_state.rs` (3), `summaries.rs` (3), `presence.rs` (1). Nothing constructs
`CommsService` or `NotificationService` outside those tests: agents do not
post messages, and the desktop's Communication screen is a placeholder.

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
| Malformed event payloads never panic the mapper | `mapping.rs`: `malformed_payloads_never_panic_and_still_read_sensibly` |

## Known gaps

- Not connected to the runtime, the dispatcher or the desktop.
- No `Directory` implementation over `aai-org` exists.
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
