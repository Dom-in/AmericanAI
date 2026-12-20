<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/banner-dark.svg">
  <img alt="AmericanAI" src="docs/assets/readme/banner-light.svg" width="100%">
</picture>

[![CI](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Dom-in/AmericanAI)](https://github.com/Dom-in/AmericanAI/releases/latest)

# AmericanAI

AmericanAI is a Windows app where you run a small company of AI employees: you
write to them like in a messenger, they do the work, and they ask you before
anything risky. They think with an AI that you connect, such as your own Claude
account, a key from an AI service, or a program on your computer.

![The chat screen: your employees on the left, the conversation with Nora on the right, with a question from her, her plan and a Stop button](https://raw.githubusercontent.com/Dom-in/AmericanAI/screenshots/chat-avatars/after.png)

*All pictures on this page show sample data, not real people or real work.*

<!-- TODO(R1 release): set the release date here and in CHANGELOG.md. -->
This page describes **v0.1.2**. AmericanAI is in early development, so expect
rough edges. What changed: [CHANGELOG.md](CHANGELOG.md).

**On this page:** [Install](#install) ·
[First five minutes](#your-first-five-minutes) ·
[What it can do](#what-it-can-do) ·
[What it cannot do yet](#what-it-cannot-do-yet) ·
[Privacy and safety](#privacy-and-safety) ·
[What it costs](#what-it-costs) ·
[Licence](#licence) ·
[Build from source](#build-from-source)

## Install

You need Windows 10 or 11 (64-bit).

1. Open the [latest release](https://github.com/Dom-in/AmericanAI/releases/latest)
   and download the file that ends in `_x64-setup.exe`.
2. Run it. It installs for your Windows user only and needs no administrator
   rights.
3. Windows may show "Windows protected your PC", because the installer is
   **not code-signed**. If you trust the download, choose **More info**, then
   **Run anyway**. `SHA256SUMS.txt` on the release page lets you check the file
   first.

**Updates.** If you turn on update checks, the app tells you when there is a new
version. It checks the update's signature and installs it only after you click.

## Your first five minutes

The first time you open the app, it takes you through three short steps. You can
skip them and come back.

**1. Connect an AI.** Pick one way. You can add more later.

<!-- TODO(R2 connect-features): when v0.1.2/connect-features is in, add this row
     to the table, and check the Claude row against the new card:
| **Continue with ChatGPT** | You sign in on OpenAI's website. The app uses your own plan, if OpenAI says it is eligible. | Your plan and its limits. |
     OpenAI's page names eligible Plus and Pro users. Promise nothing for other accounts. -->

| Way | What happens | What it costs |
|---|---|---|
| **Use your Claude account** | You sign in on Anthropic's website, through Anthropic's own Claude Code app. If that app is missing, you get a link to its download page. | Your own plan and its limits. AmericanAI adds no charge. |
| **An AI on your computer** | The app finds programs such as Ollama or LM Studio that are already running. | No charge per message. It uses your computer. |
| **An API key** | You paste a key from an AI service such as OpenAI, Anthropic or Google. | Most services charge for each use. |
| **Just look around** | Practice mode. The replies are made up, not written by an AI. | Nothing. |

No key yet? **Get a free key** shows services that let you make a key and
try it within their own free limits. Those limits can change. Some services, Google
among them, say they use what you send on a free key to improve their products,
so do not send private things with one.

**2. Say what you need.** One sentence is enough, for example "Answer emails from
my customers".

**3. Meet your first employee.** You see a name, a job, the AI they use and what
they need your permission for. Press **Start**.

**4. Write a message.** The chat opens with your request already in the message
box. Nothing is sent to an AI until you press **Send**.

To hire the next person, press **+** above the list of people and give them a
name and a job.

## What it can do

The app opens in the chat. The bar on the left has five buttons: Chat, Tasks,
Marketplace, Activity and Settings. Everything else is under **More**. Press
**Ctrl+K** to find any screen.

### Talk to your employees

- Write to anyone and watch the answer appear. **Stop** ends it.
- Write while they are busy. Your message waits, and you can still change or
  remove it.
- See their plan, their steps, their questions and what needs your yes or no,
  all inside the conversation.
- Answers can contain tables, code, checklists and diagrams.
- See what an answer used: time, tokens and an estimated price.

<!-- TODO(R3 connect-features): the "done / waiting for / stopped because" line with Keep going (#156)
     is built but on no screen in train 4. Add it here if connect-features mounts it. -->
<!-- TODO(R4 chat tools): quote, pin and mark unread (#139) are built but on no screen in train 4. -->
<!-- TODO(R5 #191): attach pictures and text files to a message. -->
<!-- TODO(R6 #141): question cards with choices, one of them recommended. -->

### Run a company

- Start with one person, or with a whole team from a template.
- Write a **handbook**: rules every employee in the company gets.
- Set **goals** and link projects and tasks to them. Employees are told what
  their work is for.
- Read, correct or delete what an employee remembers.
- Every employee has their own bird, so you recognise them everywhere.

<!-- TODO(R7 #120, #123): hire by describing the job in a sentence. -->
<!-- TODO(R8 #136): "Own this result": give an employee a result, a deadline and a spending limit. -->
<!-- TODO(R9 #128): suggested work, off by default. -->
<!-- TODO(R10 #187): share an employee as a template. -->

### Give work and check it

- Create a task, choose who does it, and say what must be true when it is done.
- Ask for a plan first. Select a passage of the plan, comment on it, and send all
  comments together.
- Send a note to someone who is working, without stopping them.
- See everyone at work side by side: the current step, the files and the cost so
  far.
- Read what changed, then accept the work or send it back.
- Undo file changes, or take a run back to an earlier step.
- Turn a finished piece of work into a skill, and run it on a schedule.
- **Automations** repeat work for you. You choose what happens when a time was
  missed or a step fails, and a calendar shows what comes next.

<!-- TODO(R11 automations-all: #172, #173, #190): schedules in plain words, "Ask me first" steps, the new automations page. -->
<!-- TODO(R12 #115): Files, everything employees made, with search and preview. -->

### Add people, skills and apps

![The Marketplace with ready-made agents such as Researcher, QA Tester and Technical Writer, each with an Add to company button](https://raw.githubusercontent.com/Dom-in/AmericanAI/screenshots/market-calm/calm-agents-dark.png)

The Marketplace has one search and three tabs.

- **Agents**: 18 ready-made job profiles you can add to a company.
- **Skills**: written know-how for your employees. A skill from someone else is
  scanned, and you review what it may use before you approve it. You can go back
  to an earlier approved version.
- **Apps**: 111 services, 72 of which you can connect today, such as GitHub,
  Linear, Notion and Stripe. The other 39 need a browser sign-in that the app
  does not have yet, and say so.

No employee can use an app until you allow it. The list comes from each service's
own pages. The 101 new entries were not tried with real accounts, so use **Test**
after you connect one. No ratings or download counts are shown, because there are
none.

<!-- TODO(R13 mcp-sign-in): browser sign-in for apps. If it is in, correct the 72 and 39 above. -->
<!-- TODO(R14 market-skills-download, market-skills-content): downloadable skills; AmericasM Expert moves out of the built-in skills. -->

### Stay in control

- **Approvals** show exactly what an employee wants to do, and how long it has
  waited. You can correct the text of a message or comment before it goes out.
- **Spending limits** per company and employee. A task can also stop and ask
  when it passes an amount you set.
- **Notifications** come at once for decisions. The rest can arrive as one
  summary.
- Your phone can approve or deny through **Telegram**, if you set it up.
- If you close the window while work is running, the app asks what to do: keep
  working next to the clock, or stop and quit.
- **Backups**, a **health check** with storage clean-up, and a **recovery window**
  that opens when the app fails to start three times in a row.

<!-- TODO(R15 discord-bot): Discord bot, locked to your user ID. -->
<!-- TODO(R16 #211 + update-posts-ui): post GitHub news to a Discord channel. -->

### For developers

- Employees can read code, work on their own branch and open pull requests.
  First read the note on GitHub accounts [below](#what-it-cannot-do-yet).
- Failed checks and comments from reviewers you trust can become tasks.
- Automations can start from a GitHub issue, label or review comment.
- A task with a pull request is done only when the pull request is merged.
- 45 kinds of AI connection, including any OpenAI-compatible address, with backup
  models if the first one fails.
- Outside tools through MCP.

<!-- TODO(R17 acp-agents): agents that speak the Agent Client Protocol (ACP). -->

## What it cannot do yet

- **It runs on Windows only.** There is no Mac or Linux version.
- **Account sign-in is new.** Signing in with Claude was tested with a stand-in
  program, not with a real account yet. Claude answers in the chat without tools.
  <!-- TODO(R2 connect-features): say the same for ChatGPT when its button is on a screen. -->
- **Only the employee from the first steps can use your Claude account.** There
  is no switch yet to give it to others.
- **A chat plan is not an API key.** A Claude or ChatGPT plan does not give you
  one. The AI service decides what your plan allows.
- **You cannot add a GitHub account for repositories yet.** The screen for it is
  missing. Without one, you cannot connect a repository, and the GitHub features
  above do not work.
  <!-- TODO(R18 github-account): remove this point if the GitHub account screen is in. -->
- **An agent from the Marketplace cannot be hired from its profile yet.** You can
  add it to a company, but **Hire** still asks for a name and a job by hand.
  <!-- TODO(R7 #123): remove this point if hiring from a profile is in. -->
- **Chat takes text only.** You cannot attach files.
  <!-- TODO(R5 #191): remove if attachments are in. -->
- **The phone link does not chat.** It handles approvals and the emergency stop.
- **Undo has gaps.** Files changed by a command, and anything outside the work
  folder, cannot be put back.
- **Outside programs are not fenced in.** The app cannot limit which websites a
  command, a tool server or Claude Code reaches.
- **Scheduled work runs only while the app is open** or next to the clock.
- **Estimates are estimates.** Use through your Claude account is not counted
  towards spending limits.
- **Translations are made by a machine.** The app speaks English, Polish, Swedish,
  German, Spanish, French, Ukrainian and Portuguese (Brazil). Some messages are
  still in English.
- Communication, Bridge Network, Development, Testing and Knowledge Base are
  listed under **Coming later** and do nothing yet.

## Privacy and safety

- **Your data stays on your computer**, in one folder that Settings shows you.
  There is no AmericanAI account and no AmericanAI server.
- **What leaves your computer:** what you and your employees send to the AI and
  apps you connected, web pages employees open, and update checks on GitHub if
  you turn them on. Telegram and Discord are used only if you set them up.
  With an AI on your own computer, the conversation stays there.
- **Keys are kept in Windows' own password store.** The app cannot show them
  again, and the AI never gets them. When you sign in with Claude, the app never
  sees your password.
- **Risky actions wait for you.** The rule is ordinary program code, not a request
  to the AI. Deleting folders, force-pushing code or uninstalling software
  always asks, whatever you allowed before.
- **The emergency stop** (the red **Stop** button, or Ctrl+Shift+E) halts all AI
  work. It stays on until you release it, also after a restart.
- **A security log** records who allowed what, and shows if someone changed it.
- **An AI can be wrong, and a web page or file can try to trick it.** Read before
  you approve.

Nobody outside the project has reviewed its security. Details for developers:
[security model](docs/architecture/SECURITY_MODEL.md). To report a problem, see
[SECURITY.md](SECURITY.md).

## What it costs

You can use AmericanAI at no charge under its open-source licence. The AI you
connect is separate: you pay that service under your own agreement with it, or use
your plan within its limits. The app shows a price only when it knows one, and says
"unknown" when it does not.

## Licence

AmericanAI is open source under the [GNU AGPL v3](LICENSE) (`AGPL-3.0-only`).
Everyone may use, change and share it, companies included. If you give out a
changed version, or let others use one over a network, you must share its source
code under the same licence.

A company that does not want those terms can buy a commercial licence. See
[LICENSING.md](LICENSING.md). Versions up to v0.1.1 were published with all rights
reserved.

AmericanAI is not affiliated with the AI services and apps named here. Their names
and logos belong to them.

<!-- TODO(R19 about-licences): mention the licence, source link and third-party notices in the app, if that is in. -->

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
- [Report a problem or ask for something](https://github.com/Dom-in/AmericanAI/issues)
- [Roadmap](ROADMAP.md)
