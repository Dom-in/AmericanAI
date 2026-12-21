# aai-ownerlink wiring

> **Status (v0.1.1): connected.** `aai_app::phone_link` builds the link with the
> app hooks (`CoreDecisions`, `CoreStop`, `CoreAudit`) and a notice feeder;
> `apps/desktop/src-tauri/src/commands/ownerlink.rs` serves the desk commands
> with the session actor; Settings shows `PhoneLinkPanel` (status, pairing code,
> `pairing_burnt_at`, events). Phone decisions use
> `SessionAuthority::owner_channel_actor` (aai-security): a token-less owner
> session with `AuthStrength::PairedChannel` that the permission check limits
> to deciding held actions below Critical, ended after each decision
> (migration 0055 allows the new `auth` value). The app also treats High risk
> and `Effect::External` calls as destructive, so the phone may only deny them.

`aai-ownerlink` is the owner channel: approvals, notices and the emergency stop
from a phone. It is an **optional integration, off by default**. Telegram is the
first channel. The AmericanAI phone app is planned (not built yet) and will plug
in as a second `OwnerChannel` under the same security rules.

Research basis: docs/research/OPENCLAW.md #6, APPU.md and HERMES.md (one owner
channel for approvals and reports). Telegram reference: the official Bot API,
<https://core.telegram.org/bots/api>.

## Integrations list entry

The Settings > Integrations page shows one row per channel. `integration_info(kind)`
returns the name and description, and `OwnerLink::status()` returns the rest.

| Name | Description | Status |
|---|---|---|
| Telegram phone approvals | Approve or deny held actions, get task and budget notices, and send /stop from your phone through your own Telegram bot. Off until you set it up. | `Not set up` / `Paired` / `Paused` / `Error` |
| AmericanAI phone app | The upcoming AmericanAI phone app. Not available yet. | `Not set up` (greyed out) |

`StatusView.status` maps to those labels (`status_label`):

- **Not set up**: never enabled, or enabled but not paired yet. `pairing_active` and `pairing_expires_at` say whether a code is live.
- **Paired**: one sender is paired. `sender_fingerprint` (12 hex characters of the salted digest) tells pairings apart. The raw chat id is never shown.
- **Paused**: the owner paused it. No polling and no sending; notices are not queued.
- **Error**: Telegram refused the token (401), or another consumer holds the update stream (409, for example a webhook or a second AmericanAI). `last_error` holds a plain message. Polling stops until the owner presses Resume.

## Setup steps shown in the app (Telegram)

1. In Telegram, open **@BotFather**, send `/newbot`, choose a name, and copy the token it gives you.
2. In AmericanAI open **Settings > Integrations > Telegram phone approvals > Set up**, paste the token and press **Connect**.
   AmericanAI checks the token once (`getMe`) and stores it only in the OS credential store.
3. Press **Pair phone**. AmericanAI shows an 8-character code that is valid for 10 minutes.
4. In Telegram, open a **private** chat with your new bot and send the code. The status changes to **Paired** and the bot confirms.
5. Optional: press **Send test message**.

The Paired, Paused and Error states also offer **Pause/Resume**, **Re-pair**, **Unpair** and **Turn off**.
**Turn off** asks "Turn off Telegram approvals and delete the stored bot token?" first.

## Tauri commands (desk only)

None of these can be reached from the phone. Each needs a signed-in desktop session (`gate.rs`, owner role).
Every call that sets up, pairs, unpairs, resumes or turns off the channel takes the
caller's `&Actor` (the session actor from `gate.rs`) and refuses anything but the
owner signed in at the desk (role Owner, password or unlocked session) with
`LinkError::NotAuthorised`: whoever pairs decides held actions as the owner, so an
Admin, Manager, Member or Viewer may not, and neither may a session made from the
phone. Pause takes no actor: stopping must always be possible.

| Command | Calls | Notes |
|---|---|---|
| `ownerlink_status` | `status()` | For the Integrations row. Read-only. |
| `ownerlink_setup { token }` | `enable(&actor, token)` | Network: one `getMe`. The token goes to `KeyringStore` under `ownerlink.telegram.bot_token`. Setting up again with a new token clears the pairing. Error strings never contain the token. |
| `ownerlink_pair` | `begin_pairing(&actor)` | Returns `{ code, expires_at }`. Show it in large type with a countdown. Re-pairing works the same way, and the old sender is replaced only when the new code is redeemed. |
| `ownerlink_cancel_pairing` | `cancel_pairing(&actor)` | |
| `ownerlink_unpair` | `unpair(&actor)` | Forgets the sender. Its buttons stop working at once. |
| `ownerlink_pause` / `ownerlink_resume` | `pause()` / `resume(&actor)` | Resume also clears an Error status and retries. |
| `ownerlink_test` | `send_test()` | Queues a test message. Returns `NotPaired` if no phone is paired. |
| `ownerlink_disable { confirmed }` | `disable(&actor, confirmed)` | Without `confirmed: true` it returns `NeedsConfirmation`. It deletes the keyring entry first; if that fails, nothing changes, so a turned-off channel never keeps a token. Then it purges the pairing, tokens and queue. |
| `ownerlink_events { limit }` | `events(limit)` | Recent link events (pairing, rejected senders, decisions, stops) for a details drawer. |

## Construction (AppState)

```rust
let factory = Arc::new(aai_ownerlink::TelegramFactory::new()?);          // https://api.telegram.org
let secrets: Arc<dyn SecretStore> = Arc::new(KeyringStore::new("AmericanAI"));
let hooks = aai_ownerlink::Hooks { decisions, stop, audit };              // see below
let link = Arc::new(OwnerLink::new(db.pool().clone(), secrets, factory,
                                   hooks, Arc::new(SystemClock), LinkConfig::default()));
let runner = aai_ownerlink::spawn(link.clone());                           // shutdown on exit
```

`spawn` is safe to call at every start. While the channel is off, paused, in
error, or neither paired nor pairing, the loop is idle and makes **no network
calls**. Before pairing completes, the only traffic is the owner-started `getMe`
and `getUpdates` while a pairing code is live. Desk commands and new notices
wake the loop.

## Feeding it

All of these only queue a message. They never touch the network and return
`false` when the channel is off, paused or not paired.

- **Pending approvals**: when `aai_tools::ApprovalStore` (or a recruitment proposal) holds an action, call
  `link.notify(&Notice::Approval(ApprovalNotice { approval_id, approval_kind: held.kind, title, employee, action_summary: <exact command>, risk, destructive }))`.
  Set `destructive` for deletes, force-push, publishing, spending and installs.
- **Decided at the desk, withdrawn or expired**: call `link.approval_closed(approval_id)`. This voids the phone buttons.
- **Task finished or failed**: send `Notice::TaskFinished { title, employee, succeeded, summary }` from the `TaskCompleted` / `TaskFailed` events that `aai-comms` already maps to notifications.
- **Budget incidents**: send `Notice::Budget { title, detail }` from the `aai-budget` incident events.

The text is plain (no `parse_mode`, link previews off). Every field goes through
`aai_security::redact`, control and bidi characters are removed, and fields and
the whole message are length-capped.

## Hooks the app implements

### `DecisionSink` (phone approvals)

`ChannelDecision { channel, approval_id, approval_kind, verdict, sender_hash, decided_at }`
reaches the sink only after these checks pass:

- the sender is the paired one;
- the button token is unused, unexpired (30 minutes) and on the message it was sent with;
- every other token for that approval has been voided.

"Allow once" tokens are never issued for Critical or destructive actions, so
those can only be denied from the phone.

The app must then:

1. Build a human `Actor` with **channel = telegram**. `HumanActor` can only come from a `Session` (aai-security). **aai-security work is needed** (owned by the security agent): add `SessionAuthority::owner_channel_actor(channel: &str, sender_hash: &str) -> Actor`. It returns the owner's `HumanActor` with an auth strength such as `PairedChannel { channel }`, and its audit `ActorRef` should record `channel=telegram` and the chat-id hash. Until that exists, the sink must return `DecisionOutcome::Refused("phone approvals need aai-security support")`. Never fall back to `Actor::System`.
2. Call `security.decide_approval(&actor, &held, Verdict::Approve|Deny, Some("from telegram, sender <hash>"))`. The matrix and policy still apply: as defence in depth, the app should refuse Approve when `held.risk == Critical`.
3. Apply it to the domain store with `decision.decided_by()`, exactly as the desk does. Return `Applied`, `AlreadyDecided` (the store reports it was already decided) or `Refused(reason)`. The reason is audited but never sent to the phone.

### `EmergencyStop`

`engage(&StopRequest { channel, sender_hash, at })`:
`core.set_emergency_stop(true)` and then
`security.record_emergency_stop(None, "engaged from paired telegram sender <hash>")`.
Releasing stays desk-only through `emergency_stop_set(false)`, which needs
`Action::EmergencyResume`. The trait has no release method on purpose.
After `/stop`, every outstanding phone button is voided.

### `AuditSink`

`record(&LinkEvent)`: write
`AuditEntry::custom(ActorRef::system(), event.kind, "owner_link", outcome)`
with `details = { channel, sender_hash, approval_id, detail }`.
Event kinds include `ownerlink.enabled`, `pairing_started`, `paired`,
`pairing_burnt`, `rejected_sender`, `ignored_text`, `decision`,
`decision_refused`, `stop`, `unpaired`, `paused`, `resumed`, `disabled`,
`error`, `send_failed` and `expired_before_send`. Use outcome `Denied` for
`rejected_sender` / `decision_refused` and `Allowed` for the rest.
The same events are kept in `owner_link_events`.

## Security rules (enforced in `OwnerLink`, shared by every channel)

- **One paired sender.** Messages, button presses and anything else from another chat or user are ignored with **no reply** and logged as `ownerlink.rejected_sender` with a salted sender hash. Message text is never logged.
- **Pairing.** An 8-character code (31-symbol alphabet) from the OS CSPRNG, valid for 10 minutes. Only its salted SHA-256 is stored, and it works once. It must come from a private chat. After five wrong codes, the code is burnt.
- **Decisions only via buttons.** Each button carries `t:<22-char random token>`. Only the SHA-256 of the token is stored. Free text never approves; it gets a short help reply. `/stop` is the only command.
- **Off-desk limits.** Critical or destructive actions show "approve at your desk" and offer only **Deny**.
- **Locked desk.** While the desktop app is locked, the app answers `DecisionOutcome::Locked`: neither Allow nor Deny is applied, the phone is told "The app is locked; unlock it at the desk.", and the refusal is logged as `ownerlink.decision_refused` (audited as denied). `/stop` still works.
- **Held at start.** Approvals already held when the app starts are not queued as new. The app's feeder (`aai_app::phone_link` `Feed`) keeps them and, once the desk is unlocked and the owner's notification quiet hours are over, hands each one once to `OwnerLink::resend_approval`. That skips any approval that still has a queued message or live (unused, unexpired) buttons on the phone, so nothing is sent twice; buttons that ran out while the app was closed are replaced once. Queued messages go out through the outbox under the usual per-minute limit, and each is logged as `ownerlink.resent`. Decided approvals leave the backlog. With the link off or no phone paired, the backlog is dropped. While paused or in error it waits.
- **Still waiting.** Buttons run out after their TTL, so an approval nobody answered would leave dead buttons on the phone. After the hours set for reminders in the notification settings (`NotifyPrefs::remind_after_hours`, shared with the desktop toast), and again at that interval, the feeder hands each held approval to `OwnerLink::remind_approval`, which queues "Still waiting for you (N h)" with fresh buttons and logs `ownerlink.reminded`. When the phone was last told is read from the database, so a restart does not repeat a reminder. The feeder skips reminders while the desk is locked, during quiet hours and while the emergency stop is on. A reminder never approves, denies or closes anything.
- **Rate limits.** At most 20 messages per minute (configurable). A 429 `retry_after` blocks every request until it passes (<https://core.telegram.org/bots/api#responseparameters>). Errors back off from 1 s to 60 s, and an early empty poll is followed by a 1 s pause, so the loop never spins. A 401 or 409 stops the loop with an Error status.
- **No secrets anywhere.** The token is kept only in the keyring. The DB holds only the keyring entry name. Telegram puts the token in the request URL, so errors are built with `reqwest::Error::without_url()`, the token is scrubbed from server descriptions, and redirects are refused.
- **Long polling only.** `getUpdates` uses `offset` (the last `update_id` + 1, stored), `timeout=25` and `allowed_updates=[message, callback_query]`. There is no webhook, because a desktop app has no public endpoint.

## Storage

Migration `0047_owner_link.sql` creates `owner_link_channels` (no row until enabled),
`owner_link_pairing`, `owner_link_tokens`, `owner_link_outbox` and `owner_link_events`.
All SQL is in constants. Read-then-write steps (redeeming a code or token, burning a
code, enabling, unpairing and purging) run in `BEGIN IMMEDIATE`.

## Adding the phone app later

Implement `ChannelFactory` and `OwnerChannel` (verify, poll, send, answer_button)
in `src/channels/phone_app/`, and add `ChannelKind::PhoneApp` handling to the
factory. Pairing, tokens, the off-desk limits, /stop, rate limits and audit come
from `OwnerLink` unchanged. `ChannelKind::PhoneApp` and the `phone_app` value of
the `channel` CHECK constraint already exist.

## The Discord bot

`aai_ownerlink::discord` lets the owner write to the AI employees from Discord
through a bot that the owner made. It uses the pairing codes, credential store,
limits for strangers, events, pause and emergency stop above, with its own
connection. `aai_app::discord_bot` runs the commands; the desk commands are in
`src-tauri/src/commands/discord_bot.rs`; migration 0110 holds its tables.
Official bot API only (<https://docs.discord.com/developers>, read 2026-12-20),
never a user account.

- **Connection.** The Gateway: one outgoing WebSocket, no open port. The host must be `discord.gg` or below it, over TLS. Intents: direct messages, and server messages only once a channel is chosen. No privileged intent, so Discord only hands over the text of direct messages and of messages that mention the bot. It is not connected before somebody is paired or a code is live.
- **Who is heard.** At most 10 numeric user ids, entered at the desk, each of which must send a one-time code by direct message. Names are never compared. Everybody else, every bot, every webhook and every system message gets no answer.
- **Where.** Direct messages, and at most 20 chosen channels when the message starts with a mention of the bot. Threads are separate channels and are not heard. Answers go to the direct message unless the owner switched on answers for that channel.
- **What.** A closed list (`ChatCommand`): help, status, tasks, ask, new task, pause, stop. No text is run as a program. Each command but the stop runs as the owner in a `PairedChat` session that the permission check limits to viewing and creating tasks, writing to an employee and pausing; it ends after the command. Nothing on Discord resumes, releases the stop or changes a setting, and nothing approves unless the owner turned that on (next point).
- **Approvals (off by default).** The owner may choose ONE confirmed account at the desk (`DiscordLink::set_approver`, owner only; `approvals_off` is open to everyone). It becomes the owner link's one paired sender for `discord`, so the app's approval feed (`aai_app::discord_bot::approvals`, the phone link's `Feed`) queues held tool calls for it through the same `notify`, `resend_approval`, `remind_approval` and `approval_closed`. Each message carries a fresh 8-character code, stored only as two digests (one per verdict) in `owner_link_tokens`, bound to that account's direct message and expiring like a button. "approve CODE" or "deny CODE" counts only from that account, in that direct message, once (`consume_token`); anything `phone_may_approve` refuses gets only the deny code, and the bot says the desk must approve it. A decision in a server channel or from another account is refused and logged. The decision reaches the app's `DecisionSink` as a `ChannelDecision` with channel `discord`, made as the owner through `SessionAuthority::owner_channel_actor("discord", ..)`, a `PairedChannel` session below Critical, and refused while the app is locked or stopped. The stop from Discord voids every code. Taking the account off the list, setting the bot up again or turning it off ends it.
- **Once.** Ids only grow, so the newest id acted on is kept per conversation. A repeat, an edit, or a message older than ten minutes does nothing; a late stop still stops.
- **Lock and stop.** With the app locked, or with the emergency stop on, every command is refused, except the stop.
- **What leaves.** Answers to questions that came from Discord, with secrets redacted, mentions off and previews off. What is written in the app stays there.
- **Tested against a stand-in only** (`tests/discord_fake`), written from Discord's documentation. It has not been tried with the real Discord.
- **Only the owner changes it.** Everybody on the list acts as the owner, so setting up, replacing the token, adding or removing people and channels, pairing, answers in a channel, resuming and turning off need the owner signed in at the desk (`require_owner`). Pausing and keeping answers out of a channel stay open to everyone.
