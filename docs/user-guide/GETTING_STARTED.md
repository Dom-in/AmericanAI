# Getting started

AmericanAI today is a Windows desktop application in which you connect your
own AI provider accounts and local model servers, chat with any of their
models in one place, and see what each request used and cost. The "AI
company" features the project is named for are not in the application yet.

**Status: describes the desktop application in `apps/desktop` as of
2026-12-17 (commit `738a415`), written from its source code. The author of this guide did not
run the application.** There is no published installer or release; the
application is built from source. If a screen differs from this guide, the
application is right and the guide is out of date.

## What you can do today

| Area | What it does |
|------|--------------|
| AI Accounts | Add, edit, test, enable or disable and remove provider accounts |
| Local AI | Detect model servers running on this computer and add them |
| AI Models | See every model your accounts offer, filter them, correct details, add a model by hand |
| AI Workspace | Chat with any connected model; change model within a conversation |
| Analytics | Requests, tokens and cost over time, by account and model |
| Activity | A log of connections, model requests and setting changes |
| Settings | Appearance, pinned areas, shortcuts, data folder, logs, emergency stop |

## Install and start

There is nothing to download yet. To run it you need the development tools
described in [../development/SETUP.md](../development/SETUP.md), then:

```
cd apps/desktop
pnpm install
pnpm tauri dev
```

`pnpm tauri build` produces an executable and an installer on your own
machine.

## First steps

1. **Connect an account.** Open AI Accounts and add one. You need an API key
   from the provider, not your login for their chat product; see
   [CONNECTING_AI_ACCOUNTS.md](CONNECTING_AI_ACCOUNTS.md). If you have no key
   and no local model, choose "Use the offline mock provider" to try the
   interface. The mock returns scripted text and is labelled as mock output;
   it is not an AI.
2. **Check the models.** Saving an account tests the connection and lists its
   models. They appear under AI Models.
3. **Start a conversation.** Open AI Workspace, start a new conversation
   (Ctrl+N), pick an account and model, and send a message. The reply
   streams in. You can stop it while it is arriving.
4. **Change model mid-conversation.** Pick a different model for your next
   message; the conversation so far is sent to the new model. You can also
   regenerate a reply.
5. **Look at what it cost.** Analytics shows usage. Read the note on unknown
   cost in the [FAQ](FAQ.md) before trusting a total.

## Things worth knowing

- **You choose the model for each message.** The application does not choose
  for you and does not switch to another account by itself when one fails.
  When a request fails you see the reason (for example a rate limit, an
  exhausted quota or a wrong key) and can pick another model and send again.
- **The STOP button** in the title bar (Ctrl+Shift+E) stops all running
  replies and refuses new ones until you resume. It stays on after a restart.
- **Ctrl+K** opens the command palette.
- **Conversations are stored on your computer**, in a database in the data
  folder shown under Settings. Messages are sent to the provider you choose
  for that message and to nobody else. Local models keep everything on the
  machine.
- **Renaming and deleting.** Conversations can be renamed and deleted from
  the workspace. Deleting is permanent.
- **Account health.** An account that hits a limit or rejects its key is
  marked degraded or unavailable for a while. You can clear this by hand
  ("Clear error and cooldown") once you have fixed the cause.

## Your data

| What | Where |
|------|-------|
| Conversations, accounts, usage, activity | `%APPDATA%\com.americanai.desktop\americanai.db` |
| API keys | Windows Credential Manager, not the database |
| Logs | `%APPDATA%\com.americanai.desktop\logs\` (14 daily files kept) |

Nothing is sent to the makers of AmericanAI; the application has no
telemetry code and no account system of its own.

## Not available yet

These areas appear in the navigation and open a page that says "Planned -
not in this build". They do nothing yet.

Companies, Departments, Employees, Projects, Tasks, Workflows, Communication,
Bridge Network, Repositories, Development, Testing, Knowledge Base, Skills,
Marketplace.

In particular, the application today cannot:

- create an AI company, departments or AI employees;
- give an AI a task and have it work on its own;
- let an AI read or change files, run commands, use git or browse the web;
- continue work automatically on another account when one reaches its limit;
- remember things between conversations;
- connect other computers;
- install skills or use MCP servers;
- run scheduled or triggered workflows.

Some of the engine for these exists in the source code and has automated
tests, but none of it is connected to the application. The developer
documentation says exactly what exists:
[../architecture/INDEX.md](../architecture/INDEX.md). Guides for these
features will be written when the features can be used.
