# Helper apps

Claude Code, Codex CLI and Git: install one after the owner clicks, and say when an update is published.

- `<HelperAppCard appId="claude-code" onReady={() => recheck()} />`: the install card, for any screen. It loads its own data and needs no company or employee. `onReady` is called once, when the app is there and its version could be read (found at first look, or just installed).
- `<HelperAppUpdates />`: the rows in Settings > Updates.
- `<HelperUpdateBanner hidden={...} />`: one line in the update banner's place. It only leads to the rows.

The fixed list, the consent check and the states are in `crates/aai-projectkit/src/helper`; authorisation, audit and the emergency stop in `crates/aai-app/src/helper_apps.rs`.
The front end never sends an address or a command: it sends the app's id and the `consent` value of the offer that was on screen.
