<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/banner-dark.svg">
  <img alt="AmericanAI" src="docs/assets/readme/banner-light.svg" width="100%">
</picture>

[![CI](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Dom-in/AmericanAI)](https://github.com/Dom-in/AmericanAI/releases/latest)

# AmericanAI

AmericanAI is a Windows desktop app where you run companies staffed by AI
employees. A CEO plans the work, employees do the tasks, and you approve what
matters and review what is done. It uses the AI accounts and local models you
connect, and nothing risky happens without your say.

> **This page describes v0.1.1**, released 2026-12-20. Download it from
> [the latest release](https://github.com/Dom-in/AmericanAI/releases/latest).
> See [CHANGELOG.md](CHANGELOG.md) for what changed. AmericanAI is in early
> development.

**Contents:** [Download](#download-and-install) ·
[First run](#first-run) ·
[Features](#main-features) ·
[Safety](#safety-in-plain-words) ·
[API access vs. sign-in](#api-access-vs-sign-in) ·
[Limitations](#known-limitations) ·
[Build from source](#building-from-source) ·
[Contributing](#contributing)

## Download and install

1. Open [Releases](https://github.com/Dom-in/AmericanAI/releases) and download
   `AmericanAI_<version>_x64-setup.exe`. The `SHA256SUMS.txt` file next to it
   lets you check the download.
2. Run the installer. It installs for your Windows user only, so it needs no
   administrator rights.
3. The installer is **not code-signed** yet. Windows SmartScreen may show
   "Windows protected your PC". If you trust the download, choose
   **More info**, then **Run anyway**.

**Requirements**

- Windows 10 or 11, 64-bit (x64). It is developed and tested on Windows 11.
- Microsoft Edge WebView2. Windows 11 and current Windows 10 already have it.
  If yours does not, the installer adds it from a copy it carries, so that step
  needs no internet connection.
- At least one way to reach a model: an API key from a provider, a model
  server on your computer (such as Ollama or LM Studio), or a vendor app you
  are signed in to. See [API access vs. sign-in](#api-access-vs-sign-in).

**Updates.** The app can check GitHub Releases for a new version. It checks
the update's signature, and it installs only after you click. Turn the check
on or off in **Settings > Updates**.

## First run

The first time it opens, AmericanAI walks you through five short steps:

1. **Language.** English, Polish, Swedish, German, Spanish, French, Ukrainian
   or Portuguese (Brazil). The translations are machine-made and not yet
   reviewed by native speakers.
2. **Connect your AI.** Add an API key, sign in through a vendor's own app
   (where the vendor allows it), or use a local model. You can also go on
   without one and add it later.
3. **Your first company.** Start the company wizard, or skip it.
4. **Optional extras.** Discord presence, Telegram (set up later in Settings)
   and automatic update checks.
5. **Done.** A summary of what you chose.

To look around without spending anything, add the built-in **Mock** account.
It runs inside the app and never uses the network.

Step by step: [Getting started](docs/user-guide/getting-started.md).

## Main features

The rail on the left groups the screens into hubs: Home, Company, Work, Chat,
AI Resources, Build, Knowledge, Marketplace, Insight and Settings. Press
**Ctrl+K** to jump to any screen by name.

### Company and AI employees

- **Companies** from a template (Solo Founder, Software Studio, Game Studio,
  Research Lab, AmericasM dev team) or blank. Org chart, departments, hiring,
  suspending and retiring.
- **New company wizard.** Pick the boss's model and fallbacks. Each choice is
  checked before anything is created.
- **The right model per position (staffing).** A boss can propose the model
  and fallbacks for a new hire. Per company, you choose whether the boss must
  ask you, may act within the rules, or may not do it at all.
- **Hire from a job profile**, such as Researcher or Reverse Engineer.
- **Main assistant** with an inbox: staff proposals to accept or decline, and
  questions that need your answer.
- **Save as skill.** Turn a finished run into a skill proposal. You still
  approve the skill.
- **Import a company** from an export file. The review lists each value you
  must fill in, and you accept looser permissions one at a time.

### Work and tasks

- **Tasks and a task board** with acceptance criteria. A task cannot be
  completed without evidence for each criterion.
- **CEO planning.** Give an objective, and approve the plan before any task is
  created.
- **Plan, then run.** For a company, an employee or one task, you can ask for
  a plan first: for every task, or only for large and critical ones. Until you
  approve the plan, the employee can only read. You can approve the plan, ask
  for changes or edit it.
- **Review inbox.** Everything waiting on you, in one ranked list: held
  actions and handed-in work, with file diffs and the run report. The ranking
  uses fixed rules, not an AI, and each item says why it got its place. If an
  item changes after you looked at it, approving the old version is refused.
- **Run reports** are attached to the task when a run ends.
- **Cost preview** before a task starts: the model it would use and a cost
  range, with what the estimate is based on. While the task runs, a
  **spend meter** shows the money spent so far next to the tightest budget cap.
- **Undo.** Before an employee changes a file, the app saves a copy. On the
  **Undo changes** screen you can put back one file or a whole run.
- **Rewind** a run to an earlier step. Its files and its chat go back to that
  step, and it can continue from there with a new instruction. The cut-off
  part is kept, and anything that could not be undone is listed.
- **Scoped pause** of an employee, a department or a company. New work is held,
  and running work stops after its current step. Resume starts it again.
- **Wake rules and quiet runs.** Optional timers start an employee's next task
  (off by default). The company page marks running work that has gone quiet.
- **Overlap detection for parallel tasks.** Before a task starts, the app
  predicts which files it will touch. If running work already holds one of
  those files, the new task waits and starts when that work ends. You can
  set a company to warn instead. Board cards show an "Overlap" or
  "Waits: overlap" badge. Deleting or moving a file another task holds is
  always refused.
- **Automations** on a schedule, and **owner event hooks**. When a task is
  done, a pull request opens, CI fails, a budget warning fires or a run needs
  attention, a hook can send you a notification, start an automation or post
  a webhook.

### Models and providers

- **45 provider kinds**: cloud APIs (Anthropic, OpenAI, Google Gemini, Mistral,
  DeepSeek, Amazon Bedrock, Azure AI Foundry and more), gateways (OpenRouter,
  LiteLLM and others), local servers (Ollama, LM Studio, llama.cpp, LocalAI,
  vLLM, Jan, GPT4All) and any OpenAI-compatible endpoint. You can add several
  accounts per provider.
- **Connection test.** It says first whether the test costs money. A billed
  test runs only after you confirm.
- **Model catalogue** and **provider dashboard**: models, prices and limits as
  the provider reports them. Unknown prices are shown as unknown, never as
  zero.
- **Local AI detection** runs only when you press **Detect**.
- **Local model probe.** It checks a local model for tool calls, JSON output,
  speed and usable context. The results decide which positions the model can
  fill. It never runs against cloud models, because every probe request would
  cost money.
- **Router fallback.** If a model fails, an employee's run moves to the next
  one in their fallback order and keeps the whole conversation. It switches
  back when the first choice recovers. It never drops to a weaker model by
  itself. It waits for you instead.
- **Budgets.** Spending and token caps per company and employee are checked
  before every model call. At 80% you get a warning. Over the cap, the call is
  not made and the run waits.
- **Token saving.** Long tool output is shortened. `cargo` and `git` output is
  filtered, and errors and warnings are always kept. Prompts are kept stable,
  so providers that support prompt caching can reuse them.

### Marketplace

The Marketplace has its own icon in the left rail, with two tabs.

**Skills**

- **AmericanAI Essentials**: 17 original skills for reports, plans, release
  notes, reviews, runbooks and more. Add them one by one, or all at once.
- **Official** built-in skills. Only built-ins can carry the Official badge. A
  third-party package that uses the AmericanAI name is marked unverified.
- **Sources.** Add a public GitHub repository or a skill index. A suggested
  third-party source is listed, but it is never added unless you add it.
- **Scan and review.** Nothing runs when a skill is downloaded. Every package
  is scanned, and you review its permissions and network hosts before you
  approve it. An update that asks for more needs your approval again.
- "Featured" is a fixed list. There are no ratings, download counts or
  popularity numbers.

**Apps**

| App | Connects through | You need |
|---|---|---|
| GitHub | GitHub's hosted MCP server | a personal access token |
| Linear | Linear's hosted MCP server | an API key |
| Notion | Notion's MCP server, run on your computer | an integration token |
| Trello | a community MCP server, run on your computer | an API key and a token |
| Jira and Confluence (Atlassian) | Atlassian's hosted MCP server | a service-account API key |
| Stripe | Stripe's hosted MCP server | an API key |
| Grafana | Grafana Labs' MCP server, run on your computer | a URL and a service-account token |
| Playwright | Microsoft's MCP server, run on your computer | nothing |
| Slack | listed only | OAuth sign-in, which is not supported yet |
| Telegram | the built-in phone link | see [Phone and notifications](#phone-and-notifications) |

- Keys go straight into Windows Credential Manager.
- Connecting an app gives no employee access. You choose the company or the
  one employee, approve the exact command of a local server, and review each
  tool.
- **Test** connects and lists the app's tools as read, write, destructive or
  unknown, and says who said so. New write tools wait for your review.
- **Disconnect** removes the app and deletes its stored keys.

The Marketplace **Agents** tab is still planned.

### Safety and control

- **Approvals** on the review card: **Allow once**, **Allow for this run** or
  **Always allow**. "Always allow" covers that exact call, folder and
  employee, and it expires (30 days by default, 90 at most).
- **Permissions** screen: the standing grants your employees hold, how to
  revoke them, and the actions no grant can ever allow.
- **Destructive-command guard.** Recursive deletes, `git reset --hard`,
  force-pushes, dropping a database, formatting a disk and uninstalling
  software always ask you, whatever the approval policy or grants say.
  Commands the guard cannot read are asked about too. The files at risk are
  saved first.
- **Loop breaker.** An employee who repeats the same action gets a note on the
  third time and is stopped on the fifth. A task passed between employees more
  than three times is stopped for you. You can change that number per company.
- **Network allowlists per skill package.** A third-party skill reaches only
  the hosts you granted it. Other hosts are held for you or refused.
- **Install gatekeeper.** A missing tool is installed only after you approve
  that one install, and the install still passes every safety check.
- **Project rule files.** A repository's `AGENTS.md`, `CLAUDE.md` and similar
  files reach the employee as untrusted notes. They never grant permissions.
- **Undo and rewind need permission.** Only people with the right role in that
  company can restore files or rewind a run. The paired phone cannot.
- **Health check.** It finds risky settings, old backups and stuck work. It
  applies a fix only when the fix makes a setting stricter.
- **Backups**, **app lock**, **audit log** and the **emergency stop** (see
  [Safety in plain words](#safety-in-plain-words)).

### Phone and notifications

- **Telegram phone link**, off until you pair your phone. You get pending
  approvals, finished or failed tasks and budget blocks on your phone, and you
  can approve or deny from there. Destructive actions can only be denied from
  the phone. `/stop` is the emergency stop.
- **While the app is locked**, the phone cannot approve or deny anything.
  `/stop` still works.
- **Desktop notifications** follow your preferences and quiet hours. The
  taskbar badge shows how many items are waiting on you.
- **Discord presence** (optional) shows on your Discord profile that you are
  using AmericanAI. It sends counts, the company name and a task category,
  never task text or file paths. You can turn it off at any time.

### Developer workflows

- **Repositories** screen. Connect a repository (it is cloned into an empty
  folder) and choose how employees work in it: which branch to work from, the
  pull request base, and a new branch per change. Pushes that need your
  approval, and the deletion of old branches, wait in an approval queue. The
  clean-up is held while the emergency stop is on.
- **CI watch.** The app follows CI on the pull requests of repositories you
  selected for agents. When a commit's CI newly fails, it can file a fix task,
  up to a number of attempts you set (1 to 10), and tell you when that limit
  is reached. The Repositories screen shows CI badges.
- **AmericasM defaults.** When you connect `Vonsek/AmericasM`, its settings
  are set up for you: work branch and pull request base `dev`, a new branch
  per change, and branches named `ai/{employee}/{task-slug}`. A company made
  from the AmericasM dev team template gets the AmericasM Expert skill for its
  Researcher and Lua & Resource Scripter.
- **Project setup** checks for the tools a project needs, and offers to
  install a missing one with your approval.
- **External CLI agents.** An employee can be staffed on a vendor's own coding
  CLI that you are signed in to, such as Claude Code. The **Agent apps** screen
  shows what is installed and signed in. A CLI that reads settings from the
  repository runs only on repositories you marked trusted. Its changes wait,
  uncommitted, in the task's worktree for your review.
- **Subscription usage windows** for those CLIs are shown only as the CLI
  reported them in a run. Otherwise the app says "Not available".
- **Employee toolkit**: files, shell, git worktrees, web research with
  citations, a research notebook, code navigation and read-only file analysis.

## Safety in plain words

- **You approve.** The rules sit in ordinary code, outside the AI. An action
  above an employee's authority waits for you. Only a signed-in person can
  approve. Employees, automations and the system cannot.
- **Grants are narrow.** A standing grant covers one exact action, for one
  employee and one folder, and it expires. You can revoke it on the
  **Permissions** screen.
- **Some things are always refused.** A fixed hard-refused list is refused
  under every policy and can never be granted. Destructive actions always ask.
- **Emergency stop.** **Stop** in the title bar (Ctrl+Shift+E), or `/stop` from
  the paired phone, halts chat, runs, tools and external agents at once. It
  stays on after a restart until you release it.
- **Audit trail.** Approvals, reviews, grants, restores, rewinds, and stop and
  release are written to a hash-chained audit log. You can check that it is
  intact on the **Audit Log** screen.
- **Outside content is not trusted.** Files, web pages, repository text and
  tool results reach the AI inside a fence that the content cannot close. That
  does not stop an AI from reading a planted instruction, which is why the
  approval rules above are the real protection.
- **Credentials are stored encrypted.** API keys and app tokens are kept in
  Windows Credential Manager. They never go to the database, the logs or the
  AI, and the app's screens cannot read them back.
- **Your data stays on your computer**, in one local database in your data
  folder. Requests go only to the providers and apps you connect.

Nothing here has had an outside security review. The full rules and their
known gaps are in [SECURITY.md](SECURITY.md) and
[docs/architecture/SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md).
For the owner's view, read [Approvals and safety](docs/user-guide/approvals-and-safety.md).

## API access vs. sign-in

- **A consumer chat subscription is not API access.** A plan such as Claude Pro
  or ChatGPT Plus does not give you an API key. To use a provider's API, you
  need a key from that provider, and the provider bills you under your own
  agreement with them. A few plans include an API allowance, for example
  Mistral's Pro and Team plans. The app follows what each provider says.
- **Sign-in uses the vendor's own app, and only where the vendor's terms allow
  it.** AmericanAI starts the vendor's own CLI, and you sign in there.
  AmericanAI never shows its own login form, never sees your password, never
  reads the vendor's token files or cookies, and never pretends to be the
  vendor's app.
- **Paid services are never called free.** A model priced at $0 shows "$0.00".
  An unknown price shows "price unknown". A local model shows "local, no
  per-token charge". No Marketplace app is called free unless it is local
  open-source software.
- **Usage numbers are shown only when the provider reports them.** For a
  subscription CLI, usage is shown only as the CLI reported it in a run.
  Otherwise the app says "Not available". It never guesses, and it never
  switches to another login of the same vendor to get around a limit.

Per-vendor details: [Accounts and models](docs/user-guide/accounts-and-models.md),
[docs/integrations/PROVIDERS.md](docs/integrations/PROVIDERS.md) and
[docs/integrations/MUST_SUPPORT.md](docs/integrations/MUST_SUPPORT.md).

## Known limitations

- **Windows only.** There is no macOS or Linux build.
- **The installer is not code-signed**, so SmartScreen warns on first run.
- **No OAuth sign-in for apps yet.** Apps that offer only OAuth, such as Slack,
  are listed but cannot be connected. Provider OAuth is not built either.
- **No Agents tab in the Marketplace yet.** Employee templates published by
  others are planned.
- **Windows does not limit the network access of outside programs.** Skill
  allowlists are checked in AmericanAI's own tools. Shell commands, MCP
  servers and external CLIs run as normal programs. While an allowlist
  applies, network tools that cannot say where they connect need your
  approval.
- **Undo does not cover everything.** Files changed only by shell, cargo or
  git commands are not saved first, so they cannot be put back. A rewind lists
  them as not undone. Effects outside the workspace are never undone.
- **Estimates are estimates.** The cost preview gives a range. Cached prompt
  tokens are priced at the full input price. Runs through a subscription CLI
  are not metered per task yet.
- **Planned screens do nothing yet:** Communication, Bridge Network,
  Development, Testing and Knowledge Base.
- **Repositories:** "Install prerequisites" on the Repositories screen only
  shows a hint. Some git operations are not built yet: listing a remote's
  refs (`ls_remote`), opening a pull request for a branch that already
  exists, and resetting a branch.
- **Overlap detection has gaps.** Files changed by shell, build or git
  commands are not checked against other tasks' leases, and neither are calls
  you approve later. Overlap notices are kept in memory only: after a
  restart, a held task is decided again the next time it starts.
- **Partly connected:**
  - The router does not use the staffing eligibility rules at run time yet.
  - Approvals that were already pending when the app starts are not re-sent to
    the phone.
  - The destructive-command guard does not open script files or read git
    aliases from `.gitconfig`.
  - Local model probes run only when you ask.
  - The "pull request opened" hook fires only for pull requests that
    AmericanAI opens. The "CI failed" hook fires only for repositories that
    CI watch follows.
- **No settings screen yet** for the loop-breaker thresholds or the
  destructive-command guard. They use their defaults.
- **Translations** are machine-made.

## Building from source

This section is for developers. You need:

- Windows (developed on Windows 11).
- Rust **1.100.1**, MSVC target, pinned in
  [rust-toolchain.toml](rust-toolchain.toml) with rustfmt and clippy. rustup
  installs it on first use.
- Visual Studio Build Tools (for the linker).
- Node.js and **pnpm**. CI uses Node LTS and pnpm 12.16.1.
- WebView2 and git.

Run the desktop app with hot reload:

```powershell
cd apps\desktop
pnpm install
pnpm tauri dev
```

Run the main checks in one go (format, clippy, Rust tests and the desktop
checks):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Quick   # without clippy
```

CI runs these commands, as in [.github/workflows/ci.yml](.github/workflows/ci.yml).
`check.ps1` does not run the dependency check or the Tauri command layer, so
run those by hand:

```powershell
# Rust workspace
python tools/check-deps.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Tauri command layer (outside the Cargo workspace)
cd apps\desktop\src-tauri
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked

# Desktop front end
cd ..
pnpm install --frozen-lockfile
pnpm exec tsc --noEmit
pnpm exec vitest run
pnpm run lint:tokens
```

- You need no API keys to build or to run the tests.
- `AMERICANAI_DATA_DIR=<folder>` keeps experiments away from your real data.
  The default is `%APPDATA%\com.americanai.desktop`.
- A debug build uses several GB of disk space.
- `pnpm tauri build` makes the release executable and the NSIS installer.

More: [docs/development/SETUP.md](docs/development/SETUP.md),
[docs/development/TESTING.md](docs/development/TESTING.md),
[docs/development/RELEASE.md](docs/development/RELEASE.md),
[ARCHITECTURE.md](ARCHITECTURE.md) and
[apps/desktop/README.md](apps/desktop/README.md).

## Contributing

- Work on your own branch, ideally in its own git worktree.
- Keep each pull request small: one feature or one fix.
- Open pull requests into **`dev`**, not `main`. For a release, `dev` is merged
  into `main`.
- CI must pass. Run the checks in [Building from source](#building-from-source)
  before you push.

Details: [CONTRIBUTING.md](CONTRIBUTING.md) and
[docs/development/CONVENTIONS.md](docs/development/CONVENTIONS.md).
Report security problems as described in [SECURITY.md](SECURITY.md).

## Documentation

| For | Read |
|---|---|
| Using the app | [User guide](docs/user-guide/index.md), [plain-language guide](docs/user/GETTING_STARTED.md) |
| How it is built | [ARCHITECTURE.md](ARCHITECTURE.md), [documentation index](docs/architecture/INDEX.md) |
| Security | [SECURITY.md](SECURITY.md), [docs/architecture/SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md) |
| Plans and history | [ROADMAP.md](ROADMAP.md), [TASKLIST.md](TASKLIST.md), [CHANGELOG.md](CHANGELOG.md), [feature gap research](docs/research/FEATURE_GAPS.md) |

## License

AmericanAI is open source under the [GNU AGPL v3](LICENSE) (`AGPL-3.0-only`).
It is free for everyone. If you give out a changed version, or let others use
one over a network, you must share its source code under the same licence.
Companies that do not want those terms can buy a commercial licence: see
[LICENSING.md](LICENSING.md). Versions up to v0.1.1 were published with all
rights reserved.

AmericanAI is not affiliated with any AI provider or app named here.

## Links

- [Releases](https://github.com/Dom-in/AmericanAI/releases)
- [Issues](https://github.com/Dom-in/AmericanAI/issues)
- [CI runs](https://github.com/Dom-in/AmericanAI/actions/workflows/ci.yml)
- [Changelog](CHANGELOG.md)
