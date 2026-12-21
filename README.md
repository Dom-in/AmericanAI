<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/banner-dark.svg">
  <img alt="AmericanAI" src="docs/assets/readme/banner-light.svg" width="100%">
</picture>

[![CI](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Dom-in/AmericanAI)](https://github.com/Dom-in/AmericanAI/releases/latest)

# AmericanAI

**AmericanAI is a Windows app where you run a small company of AI employees.**
You write to them like in a messenger. They do the work, show you what they did,
and ask you before anything risky. They think with an AI that you connect: your
own Claude or ChatGPT plan, a key from an AI service, or an AI that runs on your
computer.

![The chat screen: your employees on the left, the conversation with Nora on the right, with a question from her, her plan and a Stop button](https://raw.githubusercontent.com/Dom-in/AmericanAI/screenshots/chat-avatars/after.png)

*All pictures on this page show sample data, not real people or real work.*

<!-- TODO(R1 release): set the release date here and in CHANGELOG.md. -->
This page describes **v0.1.2**. AmericanAI is in early development, so expect
rough edges. What changed: [CHANGELOG.md](CHANGELOG.md).

**On this page:** [Start in 3 steps](#start-in-3-steps) ·
[What you can do](#what-you-can-do) ·
[What it cannot do yet](#what-it-cannot-do-yet) ·
[Privacy and safety](#privacy-and-safety) ·
[What it costs](#what-it-costs) ·
[Licence](#licence) ·
[Build from source](#build-from-source)

## Start in 3 steps

You need Windows 10 or 11 (64-bit).

**1. Install.** Open the
[latest release](https://github.com/Dom-in/AmericanAI/releases/latest) and
download the file that ends in `_x64-setup.exe`. Run it. It installs for your
Windows user only and needs no administrator rights. The installer is **not
code-signed**, so Windows may show "Windows protected your PC". If you trust the
download, choose **More info**, then **Run anyway**. `SHA256SUMS.txt` on the
release page lets you check the file first.

**2. Connect an AI.** The app asks you to pick one way. You can add more later.

![The first step of the guided start: "Connect an AI", with cards for your Claude account, your ChatGPT plan and an API key](https://raw.githubusercontent.com/Dom-in/AmericanAI/screenshots/newcomer-walk/after-welcomesmall-light.png)

| Way | What happens | What it costs |
|---|---|---|
| **Use your Claude account** | You sign in on Anthropic's website, through Anthropic's own Claude Code app. If that app is missing, the card offers to install it. | Your own Claude plan, within its limits. AmericanAI adds no charge. |
| **Use your ChatGPT plan** | You sign in on OpenAI's website. OpenAI decides which plans work here. If yours does not, the app shows what OpenAI says. | Your own ChatGPT plan, within its limits. AmericanAI adds no charge. |
| **An AI on this PC** | The app finds programs such as Ollama or LM Studio that are already running. | No charge per message. It uses your computer. |
| **A key from an AI service** | You paste an API key from a service such as OpenAI, Anthropic or Google. | Most services charge for each use. |
| **Just look around** | Practice mode. The replies are made up, not written by an AI. Later, **Connect a real AI** in the chat switches over in one click. | Nothing. |

A Claude or ChatGPT **plan** is not the same as **API access**. A plan is your
personal subscription, and you sign in to it on the vendor's own app or website.
AmericanAI never sees your password. An API key is a separate thing that you get
from the service's developer pages, and it is usually billed for each use.

No key yet? The app can show you services where you can make a key and try it
within their free limits. The service sets those limits and can change them.
Some services, Google among them, say they use what you send on a free key to
improve their products, so do not send private things with one.

**3. Say what you need.** One sentence is enough, for example "Answer emails from
my customers". The app suggests your first employee: a name, a job, the AI they
use and what they need your permission for. Press **Start**. The chat opens with
your request already in the message box. Nothing is sent to an AI until you
press **Send**.

To hire the next person, press **+** above the list of people. You can describe
the job in one sentence, or pick a ready-made profile from the Marketplace.

**Updates.** If you turn on update checks, the app tells you when there is a new
version. It checks the update's signature and installs it only after you click.
After an update, the app shows a short **What's new** window once, with a few
highlights and a link to the full release notes. A new install does not show it.

## What you can do

The app opens in the chat. The bar on the left has five buttons: Chat, Tasks,
Marketplace, Activity and Settings. Everything else is under **More**. **Quick
search** (Ctrl+K, or the search button on the bar) finds people, chats, tasks,
apps and skills by name. **Ctrl+/** shows every keyboard shortcut. Text size,
contrast and density are in Settings. Keyboard use and Windows high contrast
work better than before. After a break, a **While you were away** card sums up
what happened since you last looked. The app speaks English, Polish, Swedish, German,
Spanish, French, Ukrainian and Portuguese (Brazil).

### Talk to your employees

- Write to anyone and watch the answer appear. **Stop** ends it. Every message
  shows when it was sent.
- Attach pictures and text files: pick them, paste them or drop them in.
- Write while they are busy. Your message waits. Until they read it, you can
  change it or take it back.
- See their plan, their steps and their questions inside the conversation. When
  they ask you to choose, you get a card with the choices.
- Quote a message, pin a person, mark a conversation as unread, or archive it.
  An archived chat comes back by itself when there is something new. The Chat
  button shows how many chats have unread messages.
- Save a conversation or a task as a Markdown or web page (HTML) file.
- Choose how hard the AI thinks, for an employee or for one conversation, when
  the AI offers levels.
- Answers can contain tables, code, checklists and diagrams. You see what an
  answer used: time, tokens, and a price when one is known.

### Run a company

- Start with one person, or with a whole team from a template, including six
  small teams such as a small online shop, a content creator or a study helper.
- Hire by describing the job in a sentence, or from a ready-made profile.
- Write a **handbook**: rules every employee in the company gets.
- Set **goals** and link projects and tasks to them. Employees are told what
  their work is for.
- Give an employee a **result** to reach, with a deadline and a spending limit.
- Let employees **suggest** the next task (off until you turn it on). A
  suggestion never starts by itself.
- Read, correct or delete what an employee remembers.
- Share an employee as a template, without keys or company data.

### Give work and check it

- Create a task, choose who does it, and say what must be true when it is done.
- Ask for a plan first. Select a passage of the plan, comment on it, and send all
  comments together.
- Send a note to someone who is working, without stopping them.
- See everyone at work side by side: the current step, the files and the cost so
  far.
- **Files** shows everything employees made or changed, with a preview.
- Read what changed, then accept the work or send it back.
- Undo file changes, or take a run back to an earlier step.
- Turn finished work into a skill, test the skill, and run it on a schedule.
- **Automations** repeat work for you. Write the schedule in plain words, add
  "ask me first" steps, and choose what happens when a time was missed or a step
  fails. A calendar shows what comes next. Each automation's card says when it
  last worked, when it last failed and why, and warns when it keeps failing.

### Add people, skills and apps

![The Marketplace with ready-made agents such as Researcher, QA Tester and Technical Writer, each with an Add to company button](https://raw.githubusercontent.com/Dom-in/AmericanAI/screenshots/market-calm/calm-agents-dark.png)

The Marketplace has one search and three tabs.

- **Agents**: 18 ready-made job profiles. **Add and hire** adds one to a company
  and opens the hire window.
- **Skills**: written know-how for your employees, including 65 official skills
  to download. A skill from someone else is scanned, and you review what it may
  use before you approve it.
- **Apps**: 113 services. 74 can be connected today, such as GitHub, Linear,
  Notion and Stripe, plus the built-in Telegram and Discord links. The other 39
  only sign in through the browser. The app can do that kind of sign-in now, but
  these 39 were not tried yet, so the Marketplace does not connect them.

No employee can use an app until you allow it. The list comes from each
service's own pages. Most apps were not tried with real accounts, so use
**Test** after you connect one.

### Stay in control

- **Approvals** show in plain words what an employee wants to do, and how long it
  has waited. You can correct the text of a message or comment before it goes
  out.
- **Spending limits** per company and employee. You get a warning at 70% and
  85% of a money limit. A task can also stop and ask when it passes an amount
  you set. Read
  [what limits do not cover](#what-it-cannot-do-yet).
- **Notifications**: choose in plain words what you want to hear about, and set
  quiet hours. Approvals can still reach you in quiet hours if you want.
- A **work bar** at the top shows how many employees are working and when the
  next scheduled run is, next to the **Stop** button.
- **Telegram** on your phone can approve or deny, and pull the emergency stop.
- A **Discord bot** that you own lets you write to your employees, add tasks,
  pause work or stop everything from Discord. You can also let it **approve or
  deny** waiting actions in your direct messages with the bot. That is off until
  you turn it on for one account, works only for lower-risk actions (anything
  risky can only be denied there), and needs a one-time code that you type. The
  bot was tested only against a stand-in for Discord, not the real Discord.
- **GitHub news in a Discord channel**: pick repositories and kinds of news.
- If you close the window while work is running, the app asks what to do: keep
  working next to the clock, or stop and quit.
- **Backups**, a **health check** with storage clean-up, and a **recovery
  window** that opens when the app fails to start three times in a row.

### For developers

- Connect a GitHub account with an access token. The app opens GitHub's page
  with the rights filled in, and names any right that is missing.
- Employees can read code, work on their own branch and open pull requests.
  They use the repository's https address and your token. ssh addresses are
  refused.
- Failed checks and comments from reviewers you trust can become tasks.
- Automations can start from a GitHub issue, label or review comment.
- A task with a pull request is done only when the pull request is merged. If
  the app cannot read the check results, it leaves the merge to you.
- 45 kinds of AI connection, including any OpenAI-compatible address, with backup
  models if the first one fails.
- Outside tools through MCP, and outside agents through the Agent Client
  Protocol (ACP). Each permission an outside agent asks for needs your yes.
- **Repository actions**: save a setup script and named commands for a
  repository, such as "run tests" or "start the dev server". Before you approve
  one, you see exactly what will run, in which folder and with which files.
  After that it runs with one click, and a passing run can be the proof for a
  task. If a file it uses changes, it asks you again.
- New work in a repository starts from the commit the app read from GitHub
  (its **start point**), not from a branch a work folder may have moved. One
  clone folder belongs to one repository.

## What it cannot do yet

- **It runs on Windows only.** There is no Mac or Linux version.
- **Plan sign-in is new.** Signing in with Claude or ChatGPT was not tried with
  a real account yet. In the chat, an answer through Claude Code uses no tools.
- **Only you can put your own plan to work.** Your Claude Code sign-in and your
  ChatGPT plan work only when you, the owner, set them up and allow them.
  Nobody else, not even an admin, can connect them, switch them on or give them
  to an employee. A linked device can never use your ChatGPT plan.
- **A plan is not an API key.** A Claude or ChatGPT plan does not give you one.
  The vendor decides what your plan allows.
- **Spending limits and AI apps on this PC.** Task runs and chat answers through
  Claude Code, Codex and other AI apps on this PC count towards spending limits,
  but their cost is always "unknown". So under a money limit they wait for you,
  unless you allowed work with no known price. Under a token limit they do not
  start at all, because these apps cannot promise to stay within a number of
  tokens. Your ChatGPT plan is not used under a token limit either, for the same
  reason. In the chat, under a money limit, an answer through Claude Code is
  held to one turn and 8,192 output tokens. Prices are estimates.
- **Browser sign-in apps wait.** The 39 Marketplace apps that only sign in
  through the browser cannot be connected yet.
- **The phone link does not chat.** Telegram handles approvals and the
  emergency stop. To write to employees away from your desk, use the Discord bot.
- **Undo has gaps.** Files changed by a command, and anything outside the work
  folder, cannot be put back.
- **Scheduled work runs only while the app is open** or next to the clock.
- **Translations are made by a machine.**
- Communication, Bridge Network, Development, Testing and Knowledge Base are
  listed under **Coming later** and do nothing yet.

## Privacy and safety

- **Your data stays on your computer**, in one data folder that Settings shows
  you. There is no AmericanAI account and no AmericanAI server.
- **What leaves your computer:** what you and your employees send to the AI and
  apps you connected, web pages employees open, and update checks on GitHub if
  you turn them on. Telegram and Discord are used only if you set them up. With
  an AI on your own computer, the conversation stays there.
- **Keys are kept in Windows' own password store.** The app cannot show them
  again, and the app never gives them to the AI (see
  [what the command guard does not stop](#what-the-command-guard-does-not-stop)).
  Passwords and keys in log lines and employee memories are hidden when they
  match known patterns.
- **Your logins stay yours.** Employees' git runs without your logins: no
  credential helper, no extra web headers, and ssh without your keys or
  ssh-agent. Only you can set up or pair the Telegram phone link and the
  Discord bot.
- **Risky actions wait for you.** The rule is ordinary program code, not a request
  to the AI. Deleting folders, force-pushing code or uninstalling software
  always asks, whatever you allowed before. You can add your own "always ask"
  patterns. The guard cannot be turned off.
- **The emergency stop** (the red **Stop** button, or Ctrl+Shift+E) halts all AI
  work, on this PC and on linked devices. Approvals that were waiting stay
  waiting: nothing can be approved while the stop is on. It stays on until you
  release it, also after a restart.
- **A security log** records who allowed what, and shows if someone changed it.
- **Restores are checked.** A backup is put back only if it is the restore you
  asked for. If an unfinished restore that you did not ask for stops the app
  from starting, the recovery window can undo it. Nothing is deleted.
- **An AI can be wrong, and a web page or file can try to trick it.** Read before
  you approve.

### What the command guard does not stop

Employees' commands cannot start ssh or PuTTY programs or set git's ssh
command. They get a home folder of their own, and their git does not see your
global git config, credential helper or extra web headers.

But employees' commands still run as your Windows user and can read what you
can read. The guard checks names and settings. It is not a wall. It does
**not** stop:

- a script that builds a program name while it runs (running any script needs
  the unrestricted shell permission and your approval);
- reading files in your user folder by their full path, including `~\.ssh`;
- programs that find your user folder through Windows, such as Windows' own
  OpenSSH;
- logins kept under `%APPDATA%` and `%LOCALAPPDATA%`, such as the GitHub CLI and
  the Google Cloud CLI;
- the Rust toolchain folder (`CARGO_HOME`), with any crates.io token in it;
- the ssh-agent pipe and Pageant;
- Windows Credential Manager reached directly, including Git Credential
  Manager's entries, and browser cookies;
- the network: commands have full network access. The app cannot limit which
  websites a command, a tool server or Claude Code reaches;
- AmericanAI's own data folder, and other employees' folders;
- what allowed build and test commands (such as `npm test`, `cargo build`,
  `make`, `pytest` or `dotnet build`) run: they run project files that the
  employee can edit.

Only running employees' commands under a separate Windows account would close
these gaps. Until then, approve an unrestricted command only when you understand
its command line.

**"This PC only".** A connected app counts as going online, so a result with
"ask me first before it goes online" asks before each of its tools. If an app
really stays on your computer, you can mark it **This PC only** in its panel.
That changes only this question. It does not fence the app in.

Nobody outside the project has reviewed its security. Details for developers:
[security model](docs/architecture/SECURITY_MODEL.md). To report a problem, see
[SECURITY.md](SECURITY.md).

## What it costs

AmericanAI itself costs nothing under its open-source licence. The AI you
connect is separate:

- **Your Claude or ChatGPT plan:** you pay the vendor for the plan, and its
  limits apply. AmericanAI adds no charge.
- **An API key:** you pay the service under your own agreement with it. Most
  charge for each use.
- **An AI on your computer:** no charge per message. It uses your computer.

The app shows a price only when it knows one, and says "unknown" when it does
not.

## Licence

AmericanAI is open source under the [GNU AGPL v3](LICENSE) (`AGPL-3.0-only`).
Everyone may use, change and share it, companies included. If you give out a
changed version, or let others use one over a network, you must share its source
code under the same licence.

A company that does not want those terms can buy a commercial licence. See
[LICENSING.md](LICENSING.md). Versions up to v0.1.1 were published with all rights
reserved. **Settings > About** shows the licence, a link to the source code and
the licences of the other software inside the app.

AmericanAI is not affiliated with the AI services and apps named here. Their names
and logos belong to them.

## Build from source

You need Windows, [Rust](https://rustup.rs) (the version in
[rust-toolchain.toml](rust-toolchain.toml) is installed for you), Visual Studio
Build Tools, Node.js, pnpm, WebView2 and git. You need no API key.

```powershell
git clone https://github.com/Dom-in/AmericanAI.git
cd AmericanAI\apps\desktop
pnpm install
pnpm tauri dev      # run the app
pnpm tauri build    # make the installer
```

Set `AMERICANAI_DATA_DIR=<folder>` to keep experiments away from your real data.
That folder still shares the Windows password store and the browser profile with
an installed copy. To try the app next to an installed one, make a **test
profile** build. It exists only as a debug build: a release build with it does
not compile.

```powershell
pnpm tauri build --debug --no-bundle --features test-profile
$env:AMERICANAI_TEST_PROFILE = "D:\aai-test"   # an existing folder, apart from the app's own folders
```

Then start the built program from that window. It keeps its data and browser
profile in the test folder, keeps secrets in memory only, never checks for
updates, and does not find Claude Code or Codex. It refuses to start without the
folder.

Before you push, run this from the top folder:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1
```

The app is a Rust workspace with a [Tauri](https://tauri.app) shell and a React
front end. Start with [ARCHITECTURE.md](ARCHITECTURE.md),
[SETUP.md](docs/development/SETUP.md) and [TESTING.md](docs/development/TESTING.md).

**Contributing.** Keep pull requests small and open them into `dev`. See
[CONTRIBUTING.md](CONTRIBUTING.md).

## More

- [User guide](docs/user-guide/index.md). Parts of it still use the screen names
  of v0.1.1; the [changelog](CHANGELOG.md) lists the new ones.
- [Marketplace apps and where each entry comes from](docs/integrations/APPS.md)
- [Report a problem or ask for something](https://github.com/Dom-in/AmericanAI/issues)
- [Roadmap](ROADMAP.md)
