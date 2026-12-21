# Wiring aai-notify into the desktop app

> **Status (v0.1.1): connected.** `aai_app::desktop_notify` holds the policy,
> focus and pump (comms deliveries, the emergency stop, the digest every 30 s,
> badge); `apps/desktop/src-tauri/src/desk_notify.rs` is the sink
> (tauri-plugin-notification, overlay badge drawn on Windows) and tracks
> window focus; `commands/notify.rs` serves the preferences and `notify_focus`
> (`apps/desktop/src/lib/notifyFocus.ts` calls it on route change). Click-through
> uses the focus fallback below (`aai://navigate`). The sections below are the
> original plan and still describe the flow.
>
> **v0.1.2: focus mode, digest and reminders.** `NotifyPrefs::focus` (`off`,
> `decisions_only`, `digest`) routes each kind through `route()`: decisions
> (`NotifyKind::needs_decision`), budget stops and critical kinds always go
> the immediate path; in `digest` the rest is batched into one
> `ToastPurpose::Digest` toast every `digest_every_mins` (15, 30 or 60),
> released by `flush` and held through quiet hours; in `decisions_only` it is
> dropped (`DropReason::FocusMode`). `NotifyPolicy::remind(waiting, now, focus)`
> gets the digest's attention items with their `since` and returns at most one
> `ToastPurpose::Reminder` toast per tick for decisions that waited
> `remind_after_hours` (default 4, `null` off). Reminders only word a toast;
> nothing times out into an approval or an answer. A second sink (the phone)
> can tell digests and reminders apart by `Toast::purpose`.

`aai-notify` decides whether a "waiting on you" item raises an OS toast, words
it, and suggests a taskbar badge. It shows nothing itself. The desktop app
(`apps/desktop/src-tauri`, owned by the app owner) does the showing.

## 1. Dependency the app owner must approve

`tauri-plugin-notification` is **not** present today. `src-tauri/Cargo.toml`
has only `tauri` and `tauri-plugin-updater`, `tauri.conf.json` configures only
`updater`, and `capabilities/default.json` grants no notification permission.

To add it (needs the app owner's approval):

```toml
# apps/desktop/src-tauri/Cargo.toml
tauri-plugin-notification = "2"
aai-notify = { path = "../../../crates/aai-notify" }
```

```rust
// lib.rs, in the builder
.plugin(tauri_plugin_notification::init())
```

The taskbar overlay badge needs no plugin: `WebviewWindow::set_overlay_icon`
is in core `tauri` (Windows only). You draw the icon from
`BadgeSuggestion::overlay` ("1" to "9", "9+", "!").

## 2. Capability entries

Toasts are raised from Rust, so the webview needs **no** notification
permission. Leave `capabilities/default.json` without `notification:*`; that
keeps a compromised page from raising toasts of its own.

Add only:

- the new commands the app exposes (for example `allow-notify-prefs-get`,
  `allow-notify-prefs-set`, `allow-notify-focus`), each also listed in
  `commands.list`;
- `core:window:allow-set-overlay-icon` (check the exact name in `gen/schemas`) **only** if the overlay is set from
  the frontend. Setting it from Rust needs nothing.

If the frontend ever has to ask for permission itself, the narrowest set is
`notification:allow-is-permission-granted` and
`notification:allow-request-permission`. Do not grant `notification:default`
(it includes `allow-notify`).

## 3. Event flow

```
aai-comms NotificationService::subscribe()  --Delivery-->  map kind  ┐
aai-core EventBus: EmergencyStop, budget incidents,                   │
                   checkup missing tools, account health             ├─> Candidate
aai-digest needs_attention() on a timer (new items only)             ┘
                                   │
                    NotifyPolicy::offer(candidate, Moment::now(), &focus)
                                   │
           Show(toast) ─> NotificationSink::show   Held ─> later flush   Dropped ─> nothing
                                   │
     timer every 30-60 s: NotifyPolicy::flush(Moment::now(), &focus) ─> deliver_all(sink, &toasts)
     digest badges() total ─> badge_suggestion(waiting, capped, critical) ─> sink.set_badge
```

Mapping into `NotifyKind`:

| Source | Mapping |
|---|---|
| `aai_comms::Delivery` | `NotifyKind::from_comms_kind(n.kind.as_str())`. `Delivery::toast` is comms' own simpler decision; let `aai-notify` replace it. |
| `aai_digest::AttentionItem` | `NotifyKind::from_attention_kind(kind)`, subject id is `link.id`, title is `title`. Offer only items that were not in the previous poll. |
| `EventKind::EmergencyStop` | `NotifyKind::EmergencyStop` with a fixed subject id such as `"estop"`. |
| Every account unavailable for auth | `NotifyKind::AllAccountsAuthFailed`, subject `"accounts"`. |
| `aai-budget` incident recorded | `NotifyKind::BudgetIncident`, subject the incident id. |
| `aai-checkup` missing tool (Rust, .NET 8 SDK, Node, PowerShell) | `NotifyKind::MissingTool`, subject the tool id (`"rust"`), title the finding's short name. |

When an item is resolved before it was toasted (approval decided, run
retried), call `NotifyPolicy::retract(kind, id)`.

### Focus

Keep a `FocusState` in app state. Update it on `WindowEvent::Focused(bool)`
and from a small `notify_focus(screen, id)` command the frontend calls on
route change. With the window focused and that screen open, no toast.

### Clock

Always pass `Moment::now()` (built from `chrono::Local`). Quiet hours are
read on the local wall clock, so they follow daylight saving. Rate limits
and coalescing use UTC, so a repeated hour in autumn does not reset them.

### Click-through

`Toast::link.route()` gives the desktop route (`/reviews`, `/agents/<id>`,
...). Ids are restricted to plain identifiers, so an untrusted id can never
shape a route. Check before relying on click events: desktop support for
toast activation in tauri-plugin-notification is limited and depends on the
plugin version. A dependable fallback is to remember the route of the last
toast and navigate to it when the main window next gains focus within a
minute or so. `Screen::Budget` and
`Screen::Notifications` have no route yet. Open the notification centre for
those.

## 4. Preferences

These are stored with the existing `settings` table under `notify.preferences`
(`load_prefs` / `save_prefs`). There is **no migration**: `0050_notify_prefs.sql`
stays unused. Stored values that fail to parse or validate come back as
errors, never as silent defaults. The settings screen should show the error
and offer a reset. Critical items bypass quiet hours only when
`critical_bypasses_quiet_hours` is on, and approvals (held tool calls,
automations held at a step, plans awaiting approval) only when
`approvals_bypass_quiet_hours` is on (both off by default).

## 5. Errors

`deliver_all` returns every failed toast with its error. Log each one with
`tracing::warn!`. Never drop the result.

## Sound

`format` sets `Toast::sound` when a toast needs the owner or tells of a failure.
Before showing, the host asks `SoundGate::admit`, which also applies the owner's
`sound` switch, quiet hours (always silent) and one sound for toasts within five
seconds. On Windows the sink names the sound `Default`; a toast without a sound name
is silent.
