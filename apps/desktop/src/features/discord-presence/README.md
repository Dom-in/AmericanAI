# Discord presence settings

A section for Settings: whether AmericanAI shows a Rich Presence on the
owner's Discord profile, how much it says, and a live preview of the card
their friends see. The backend is `crates/aai-presence`.

Mounted in Settings (`SettingsPage.tsx`, with `presenceApi` from
`lib/api-presence.ts`). It never calls Tauri itself: everything goes through
the `DiscordPresenceApi` prop.

## Files

| File | What it holds |
|---|---|
| `types.ts` | `PresenceSettings`, `DetailLevel`, `PresenceStatus`, `Activity` (the serde shapes of `aai-presence`) and the `DiscordPresenceApi` adapter interface |
| `logic.ts` | Pure logic: status line wording and tone, Discord's elapsed format, the sharing summary, settings helpers |
| `DiscordPresenceSettings.tsx` | `DiscordPresenceSettings` (loads through the adapter, saves on change, polls the status every 5 s), `DiscordPresenceView` (the loaded section) and `PresenceCard` (the preview) |
| `discord-presence.css` | Styles, tokens only |
| `logic.test.ts`, `DiscordPresenceSettings.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (fixtures are never imported by the section) |

## Behaviour

- **Rich Presence** switch: on by default. Turning it off saves at once; the
  backend clears the presence on Discord and closes the connection. The other
  controls are disabled and the preview says "Nothing is shown on Discord."
- **Status line** under the switch: "Connected to Discord", "Discord not
  running. AmericanAI will connect when it starts.", "Connecting to Discord",
  "Discord refused the connection: ..." or "Off". It is a polite live region.
- **Detail**: Basic ("Running an AI company" / "3 employees working", no names)
  or Detailed (company name and focus, e.g. "Fixing CI on AmericasM"). A hint
  under the choice says exactly what is shared.
- **Also show**: elapsed time, and the "Try AmericanAI" button.
- **Preview**: built by the backend with the same function that builds what
  is sent (`presence_preview`), so it cannot drift from the real thing. The
  card uses the app's monogram and tokens, not Discord's artwork. Its button
  is a picture, not a link, so clicking it cannot move the app's webview.
- Every change is saved immediately. If a save fails, the change is reverted
  on screen and "The change was not saved: ..." is shown.

## Wiring

The commands, the `AppState` field, the background task and the exact line
for `SettingsPage.tsx` are in
[crates/aai-presence/WIRING.md](../../../../../crates/aai-presence/WIRING.md),
sections 5 and 6. In short:

1. Commands `presence_settings_get`, `presence_settings_set`,
   `presence_status`, `presence_preview`.
2. `lib/api-presence.ts` exporting `presenceApi: DiscordPresenceApi`, created
   once at module level (the section reloads when `api` changes identity).
3. In `SettingsPage.tsx`, after `<AppLockPanel />`:
   `<DiscordPresenceSettings api={presenceApi} />`.
