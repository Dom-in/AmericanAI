# Discord Rich Presence

While AmericanAI runs, it can show what it is doing on your Discord profile,
the way games do: "Playing AmericanAI", with the AmericanAI logo, a line or two
about the work, how long it has been open and a **Try AmericanAI** button
that opens <https://github.com/Dom-in/AmericanAI>.

Status: **Built, not wired.** The crate `crates/aai-presence` and the settings
section `apps/desktop/src/features/discord-presence` are complete with tests;
the desktop app does not start the service yet. Wiring steps:
[crates/aai-presence/WIRING.md](../../crates/aai-presence/WIRING.md).

## How it works

AmericanAI talks to the Discord app on the same computer through Discord's
local RPC channel (a named pipe, `\\.\pipe\discord-ipc-0` to `-9`; a Unix
socket elsewhere). Nothing goes over the network from AmericanAI, and no
Discord login or token is involved: the Discord app shows the presence for
whoever is signed in to it. The application id is `1577250438200434739`.

- Discord not running is normal. AmericanAI retries quietly in the background
  (2 s, 4 s, 8 s ... then every 30 s) and connects when Discord starts.
- Updates are sent at most once every 15 seconds; quick changes in between
  are combined and only the latest is sent. Discord allows 5 updates per
  20 seconds.
- Turning it off, or closing AmericanAI, clears the presence and closes the
  connection.

## What is shared

Discord shows the presence to your friends and to people in servers you
share. You choose how much it says in **Settings > Discord**.

| Situation | Basic (default) | Detailed |
|---|---|---|
| Employees working | "Running an AI company" / "3 employees working" | "Running Acme Robotics" / "Fixing CI on AmericasM" |
| Working, no focus known | as Basic | "Running Acme Robotics" / "3 employees working" |
| Nobody working | "Running an AI company" / "Idle" | "Running Acme Robotics" / "Idle" |
| Emergency stop engaged | "Running an AI company" / "Work paused" | "Running Acme Robotics" / "Work paused" |
| No company yet | "Using AmericanAI" | "Using AmericanAI" |
| **App locked** | "Using AmericanAI", nothing else | "Using AmericanAI", nothing else |

Always, unless you turn them off: the AmericanAI logo, the elapsed time since
AmericanAI started, and the Try AmericanAI button. The small badge on the logo
shows "working" or "idle" (hover text: "3 employees working", "Idle",
"Paused").

The focus in Detailed is one of a fixed set of phrases, chosen from the
category of the task being worked: "Building a feature", "Fixing a bug",
"Improving the code", "Researching", "Paying down tech debt", "Working on
infrastructure", "Writing documentation", "Writing tests", "Preparing a
release", "Reviewing a pull request", "Fixing CI", "Planning the work",
"Working on a task", optionally followed by "on" and the repository name.

**Never shared, at any level:** task titles or descriptions, prompts, model
output, employee conversations, file or folder paths, account names, keys or
any other secret. The presence builder is given no field that could hold
them; the only free text it receives is the company name and the repository
name, which are shown only at Detailed and are cleaned first (a repository
must be a plain name like `AmericasM`; anything that looks like a path, an
address or contains spaces is dropped). Tests in
`crates/aai-presence/tests/builder.rs` check every combination of settings
and state against these rules.

When the app lock engages, the presence switches to "Using AmericanAI" at
once, without waiting for the 15 second limit.

## Turning it off

**Settings > Discord**, switch off **Rich Presence**. The presence disappears
from Discord immediately and AmericanAI stops connecting to Discord. You can
also keep it on but switch off the elapsed time or the button separately.

Discord also has its own switch: Discord **User Settings > Activity Privacy >
Share my activity**.

## Developer Portal setup (owner, once)

The images are referenced by key; Discord only shows them once they are
uploaded to the application.

1. Open <https://discord.com/developers/applications>, choose the AmericanAI
   application (id `1577250438200434739`).
2. Check the application's name is **AmericanAI**: it is what Discord shows
   after "Playing".
3. Go to **Rich Presence > Art Assets** and upload, with exactly these keys:

   | File | Key |
   |---|---|
   | `docs/assets/discord/americanai_logo.png` (1024 x 1024) | `americanai_logo` |
   | `docs/assets/discord/working.png` (512 x 512) | `working` |
   | `docs/assets/discord/idle.png` (512 x 512) | `idle` |

4. Save. New assets can take a few minutes to appear on profiles.

Optionally upload `americanai_logo.png` as the **App Icon** under General
Information too.

The PNGs are rendered from the monogram in
`apps/desktop/src/components/Logo.tsx` by `docs/assets/discord/render.py`
(Python with Pillow): `python docs/assets/discord/render.py docs/assets/discord`.

## Troubleshooting

| Status in Settings | Meaning |
|---|---|
| Connected to Discord | Shown on your profile (if Discord's Activity Privacy allows it). |
| Discord not running | The Discord desktop app is closed, or is the browser version (which has no local RPC). AmericanAI connects within 30 s of it starting. |
| Discord refused the connection | Discord answered but rejected the application, usually a wrong application id. |
| Off | Turned off in Settings. |

If the presence shows but without pictures, the art assets are missing or
their keys differ from the table above.
