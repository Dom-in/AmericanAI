# Helper apps

Claude Code, Codex CLI, Git and the project tools (Node.js, rustup, PowerShell 7, the .NET 8 SDK): say when an update is published and install it after the owner clicks. The first three can also be installed from here; the project setup installs a missing project tool.

- `<HelperAppCard appId="claude-code" onReady={() => recheck()} />`: the install card, for any screen. It loads its own data and needs no company or employee. `onReady` is called once, when the app is there and its version could be read (found at first look, or just installed).
- `<HelperAppUpdates />`: the rows in Settings > Updates, with "Update all", which runs one after another (`updateAll` in `logic.ts`).
- `<HelperUpdateBanner hidden={...} />`: one line in the update banner's place. It only leads to the rows.

A program installed for everyone on the computer has the route `here_asking_windows`: winget runs as the user, the installer asks Windows for administrator permission, and the owner answers Windows. "No" ends the job as `cancelled` with the reason `declined_in_installer`. AmericanAI never runs elevated and cannot see or answer that question. After Stop, an installer that Windows already started may finish by itself, and the screen says so.

An update is refused while an employee, a chat reply or a repository action is running. While it runs, tasks wait to start.

The fixed list, the consent check and the states are in `crates/aai-projectkit/src/helper`; authorisation, audit and the emergency stop in `crates/aai-app/src/helper_apps.rs`.
The front end never sends an address or a command: it sends the app's id and the `consent` value of the offer that was on screen.
