<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/banner-dark.svg">
  <img alt="RivoBot" src="docs/assets/readme/banner-light.svg" width="100%">
</picture>

[![CI](https://github.com/Domin-Studio/RivoBot/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/Domin-Studio/RivoBot/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Domin-Studio/RivoBot)](https://github.com/Domin-Studio/RivoBot/releases/latest)

# RivoBot

**RivoBot is a Windows app where you run a small company of AI employees.**
You write to them like in a messenger, or talk to them. They do the work, show
you what they did, and ask you before anything risky. They think with an AI that
you connect: your own Claude or ChatGPT plan, a key from an AI service, or an AI
that runs on your computer.

![The chat screen: your employees on the left, the conversation with Nora on the right, with a question from her, her plan and a Stop button](https://raw.githubusercontent.com/Domin-Studio/RivoBot/screenshots/chat-avatars/after.png)

*All pictures on this page show sample data, not real people or real work.*

> **AmericanAI is now RivoBot.** It is the same app with a new name and icon.
> Updating from 0.1.4 installs RivoBot in place of AmericanAI and removes the
> old program files, shortcuts and the entry in **Settings > Apps**. Your data
> folder, saved keys and settings stay as they were. The repository moved to
> [github.com/Domin-Studio/RivoBot](https://github.com/Domin-Studio/RivoBot); old links
> are forwarded.

This page describes **v0.1.5**. RivoBot is in early development, so expect
rough edges. What changed: [CHANGELOG.md](CHANGELOG.md).

**On this page:** [Start in 3 steps](#start-in-3-steps) ·
[Your first goal](#your-first-goal) ·
[New in 0.1.4 and 0.1.5](#new-in-014-and-015) ·
[What you can do](#what-you-can-do) ·
[What it cannot do yet](#what-it-cannot-do-yet) ·
[Privacy and safety](#privacy-and-safety) ·
[What it costs](#what-it-costs) ·
[Licence](#licence) ·
[Build from source](#build-from-source)

## Start in 3 steps

You need Windows 10 or 11 (64-bit). You need no code, no GitHub account and no
RivoBot account.

**1. Install.** Open the
[latest release](https://github.com/Domin-Studio/RivoBot/releases/latest) and
download `RivoBot_<version>_x64-setup.exe`, for example
`RivoBot_0.1.5_x64-setup.exe`. Run it. It installs for your Windows user only
and needs no administrator rights. The installer is **not code-signed**, so
Windows may show "Windows protected your PC". If you trust the download, choose
**More info**, then **Run anyway**. `SHA256SUMS.txt` on the release page lets
you check the file first.

**2. Connect an AI.** The app asks you to pick one way. You can add more later.

![The first step of the guided start: "Connect an AI", with cards for your Claude account, your ChatGPT plan and an API key](https://raw.githubusercontent.com/Domin-Studio/RivoBot/screenshots/newcomer-walk/after-welcomesmall-light.png)

| Way | What happens | What it costs |
|---|---|---|
| **Use your Claude account** | You sign in on Anthropic's website, through Anthropic's own Claude Code app. If that app is missing, the card offers to install it. | Your own Claude plan, within its limits. RivoBot adds no charge. |
| **Use your ChatGPT plan** | You sign in on OpenAI's website. OpenAI lists the Go, Plus, Pro and Business plans; a free account usually does not work here. If OpenAI refuses yours, the app says so and shows other ways. | Your own ChatGPT plan, within its limits. RivoBot adds no charge. |
| **An AI on this PC** | The app finds programs such as Ollama or LM Studio that are already running. | No charge per message, unless the server passes requests on to a paid AI service. It uses your computer. |
| **A key from an AI service** | You paste an API key from a service such as OpenAI, Anthropic or Google. | Most services charge for each use. |
| **Just look around** | Practice mode. The replies are made up, not written by an AI. Later, **Connect a real AI** in the chat switches over in one click. | Nothing. |

A Claude or ChatGPT **plan** is not the same as **API access**. A plan is your
personal subscription, and you sign in to it on the vendor's own app or website.
RivoBot never sees your password. An API key is a separate thing that you get
from the service's developer pages, and it is usually billed for each use.

No key yet? The app can show you services where you can make a key and try it
within their limits. The service sets those limits and can change them.
Some services, Google among them, say they use what you send on such a key to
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
After an update, a short **What's new** window shows once.

**Stuck?** Press **Ctrl+K** and type a question, such as "how do I hire someone".
You get a one-sentence answer and the right screen. The
[owner's guide](docs/user/GETTING_STARTED.md) explains the rest.

## Your first goal

Once you have a company, you can give its boss (the CEO) one goal and let the
company plan, hire and work by itself. This is called **autopilot**.

1. Open **More > Planning** and pick the company. After **New company**, the app
   opens this page for you.
2. Under **Give your boss a goal**, write the goal as you would to a person, for
   example "Work on our repository: look at similar projects, make the design
   better and write down what changed."
3. Set **Most new people the boss may hire**: 3 unless you change it, at most 10.
   0 means only the people you already have.
4. Choose **Start on autopilot**.

The boss drafts a plan and makes reasonable guesses instead of asking. For each
skill nobody has, the app hires the best-fitting job on the cheapest model you
rated as good enough for it; someone you already have gets the work if they
can do it. Tasks that can start begin straight away, and tasks that waited for
them start when they are done, also after a restart. You get a notice in the
bell when the goal is finished.

Autopilot leaves some things for you: the boss's questions that block the plan,
jobs no rated model is good enough for, jobs that need a stated purpose (such as
Reverse Engineer), and tasks that need your approval. Budgets, pauses, the
emergency stop and approvals apply as to any work. Work on a paid model costs
money as usual, so set budgets before you start. **Stop autopilot** switches it
off; work already running goes on until you stop it on its task. More:
[Planning](docs/user-guide/planning.md).

If you prefer to check first, **Ask for a plan** on the same page lets you read
the boss's draft, ask for changes and approve it. A plan waiting for your OK
also has **Hand to autopilot**.

## New in 0.1.4 and 0.1.5

- **Autopilot** (0.1.4): one goal to the boss, as described
  [above](#your-first-goal).
- **The boss in Claude Code** (0.1.5): the boss can plan and answer through
  Claude Code signed in with your own account, instead of a model from AI
  accounts.
- **Any model for any position, your choice** (0.1.5): pick any connected model
  for the boss or an employee. Where the app would advise against it, you see a
  plain warning instead of a greyed-out choice.
- **When a coding app reaches its limit** (0.1.5): wait for the reset, or hand
  the task to a backup you chose until then.
- **Forgejo** (0.1.5): repositories on Codeberg or your own Forgejo server.
- **More AI services** (0.1.5): 20 more online services with your own key, and
  6 more programs for models on your computer.
- **Ollama** (0.1.5): long prompts are no longer cut, and work on a single local
  model says why it waits.
- **Bridge Network fix** (0.1.4): a PC you removed no longer keeps work.

Neither version changes the database. Details of each are below and in the
[changelog](CHANGELOG.md).

## What you can do

The app opens in the chat. The bar on the left has five buttons: Chat, Tasks,
Marketplace, Activity and Settings. Everything else is under **More**. The
screens for code (Repositories, Development, Testing) are listed only once you
connect a repository or a git account. The app speaks English, Polish,
Swedish, German, Spanish, French, Ukrainian and Portuguese (Brazil).

### Talk to your employees

- Write to anyone and watch the answer appear. **Stop** ends it. An empty chat
  shows three first messages that suit the employee's job.
- Attach pictures and text files. Write while they are busy: your message waits,
  and you can change it or take it back until they read it.
- See their plan, their steps and their questions inside the conversation. When
  they ask you to choose, you get a card with the choices.
- Quote a message, pin a person, archive a chat, or save it as a Markdown or web
  page (HTML) file.
- Answers can contain tables, code, checklists and diagrams. A web page or
  drawing (HTML, SVG) that the AI wrote is shown as a preview in which nothing
  runs and nothing is loaded from the internet.
- **Communication** is for more than two: channels, announcements to everyone in
  a company, and a searchable record of what employees write to each other.
  Employees read it the next time they work. It starts no work by itself.

### Use your voice

![The chat with Felix while a voice message is being recorded, with a Done button](https://raw.githubusercontent.com/Domin-Studio/RivoBot/screenshots/voice-messages/rec-emp-dark.png)

- **Talk instead of typing.** Hold the microphone in the message box, or
  Ctrl+Space, speak, and let go.
- **Record a voice message.** Listen to it and correct its text before you send
  it. The recording stays in the chat, on your computer, until you delete it.
- **Hear the answers.** Read one aloud, or let the app read new ones as they
  arrive.
- **Hold a conversation.** Press the headphones at the top of a chat. Answers are
  read aloud, and with **Hands-free** the microphone stays on, so you only speak.
  While an answer is read, press **Interrupt** to speak. If you wear headphones and
  say so, speaking interrupts the voice by itself.

Speech is turned into text, and text into speech, on your computer. Only the text
goes to the AI you write to. Speaking needs a download of about 670 MB first. For
reading aloud you can use the voices that Windows already has, or download the
natural Supertonic voices (about 400 MB). They are a separate download under their
own licence, OpenRAIL-M, which forbids misuse such as pretending to be a real person.
Nothing is downloaded before you agree. More:
[Voice](docs/user/voice.md).

### Run a company

- Start with one person, or with a whole team from a template, such as a small
  online shop, a content creator or a study helper.
- Hire by describing the job in a sentence, or from a ready-made profile. A
  retired employee can come back.
- **Give the boss a goal** and let autopilot plan, hire and start the work (see
  [Your first goal](#your-first-goal)), or ask for a plan and approve it
  yourself.
- Write a **handbook**: rules every employee in the company gets.
- **Knowledge Base**: documents your employees look things up in, such as prices
  and rules. You choose who may read each one. Under an answer you see which
  documents the employee was given.
- Set **goals**, and give an employee a **result** to reach, with a deadline and a
  spending limit.
- **What your team has learned** shows each lesson from work that went wrong or
  that you sent back, and whether it helped. You can keep, change, forget or pass
  on a lesson. A correction you write in the chat becomes a lesson only when you
  press **Remember this as a lesson?** and check the words.
- **Who does what best** compares employees on the same kind of work, with the time,
  tokens and cost a usual task took. A cost that was not recorded stays "not known".
- Share an employee as a template, save a company's setup to a file, or delete a
  company for good.

### Choose the AI for each position

- **Any connected model for any position.** In **New company**, the fallback
  editor and **Hire**, every connected model can be chosen for the boss or an
  employee. When the app only advises against one (not rated yet, below the
  level of the position or job, no tool support, a small context, no image
  input), it says in plain words what may not work and asks you to confirm
  once. The choice and the warning are recorded.
- **What stays refused**, enforced by the app: connections that are not ready,
  models no account offers, coding apps that cannot work unattended (such as
  Freebuff), other people's sign-ins, budgets, the emergency stop and
  approvals. Choices the app makes by itself (the boss's hiring, autopilot,
  substitute models) still take only models that fit.
- **The boss in Claude Code.** In **New company** (**Coding apps with your
  sign-in**) or later on the boss's page (**The boss's AI**), the boss can plan
  and answer through Claude Code signed in with your own account. Plans are
  drafted with no tools in an empty folder and checked like any plan; an invalid
  answer is asked again, three tries in all. It uses your Claude plan's limits.
  When Claude Code reaches its limit or is signed out, planning stops and says
  why; it never switches to another model or another login. Only the owner can
  choose this, and Activity records it.
- **Backup models.** An employee can have backup models that take over if the
  first one fails.

### When a coding app reaches its limit

An employee who works through a coding app on your plan, such as Claude Code or
Codex, can reach that app's usage limit in the middle of a task. On the
employee's page, under their coding app, **When the limit is reached** sets what
happens:

- **Wait for the reset** (the default). The task goes on by itself at the reset
  time the app reported.
- **Hand the task to a backup until the reset.** You choose the backups and
  their order. A backup is **another company's coding app** (for example Codex
  when the employee works through Claude Code), or **an AI model the app runs
  itself**, on an API key or on this computer. It carries on in the same folder
  with the work so far and is told why. The task's page says who works now, for
  example "Codex carries on until Claude Code's limit resets at 14:00". After
  the reset the next run goes back to the employee's own app.

**A backup is never another account or login of the same app, or of the same
company.** Moving work to your second Claude account when the first one is used
up would get around the limit the vendor sets for each account. RivoBot refuses
it when you save the list and checks again before every handover. An app whose
company it cannot tell for sure is never a backup.

Each backup says what it costs: a coding app uses its own plan and limits, an
API key costs money for every message, and only a model on this computer is
free. The app shows only the reset time the coding app reported, or "not
known". A backup at its own limit is skipped. Budgets, pauses, the emergency
stop and approvals apply to backups. Only the owner or an admin can change this
setting. More:
[Tasks and reviews](docs/user-guide/tasks-and-reviews.md#when-a-coding-app-reaches-its-usage-limit).

### Give work and check it

- Create a task, choose who does it, and say what must be true when it is done.
  Ask for a plan first if you like, and comment on it.
- See everyone at work side by side: the current step, the files and the cost so
  far. Send a note to someone who is working, without stopping them.
- When something cannot start, the app says why and what to do, usually with a
  button that takes you there. A failed task has **Try again**.
- **Files** shows everything employees made or changed. Read it, then accept the
  work or send it back. Undo file changes, or take a run back to an earlier step.
- **Automations** repeat work for you. Write the schedule in plain words and add
  "ask me first" steps. An automation can also look first, without using AI, and
  work only when a web page, a feed, a file, a folder or a repository changed.
  Each one can have its own AI model.
- Turn finished work into a skill. When a company has done the same work three
  times, the app drafts one for you to approve.

### Add people, skills and apps

![The Marketplace with ready-made agents such as Researcher, QA Tester and Technical Writer, each with an Add to company button](https://raw.githubusercontent.com/Domin-Studio/RivoBot/screenshots/market-calm/calm-agents-dark.png)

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
  Forgejo is connected from here too.

No employee can use an app until you allow it. The list comes from each
service's own pages. Most apps were not tried with real accounts, so use
**Test** after you connect one.

### Stay in control

- **Approvals** show in plain words what an employee wants to do. You can correct
  the text of a message or comment before it goes out.
- **What AI may do** shows for each employee what they do alone, what they ask you
  about and what they may never do. The answers come from the same check that
  decides the real actions. **Change** gives or takes back an ability; before you
  give one, the window lists everything else that comes into effect with it.
  Taking back counts at once, also for work under way.
- You choose for each employee when they ask you. It can be stricter than the
  company's rule, never looser. Something you allowed can count once, for this
  work, for 24 hours or for longer, and you can take it back.
- **Secrets are held back.** When a tool call would send out a key or password
  that the app recognises, it waits for you, whatever you allowed before.
- **Spending limits** per company and employee. You get a warning at 70% and
  85% of a money limit. A task can also stop and ask when it passes an amount
  you set. Read
  [what limits do not cover](#what-it-cannot-do-yet).
- **Notifications** with a sound when someone needs you or work failed. You can
  switch the sound off, and quiet hours are always silent.
- **Telegram** on your phone can approve or deny, and pull the emergency stop.
- A **Discord bot** that you own lets you write to your employees, add tasks,
  pause work or stop everything from Discord. If you turn it on for one account,
  it can also approve lower-risk actions with a one-time code; anything risky can
  only be denied there. The bot was tested only against a stand-in for Discord,
  not the real Discord.
- **Backups**, a **health check** with storage clean-up, and a **recovery
  window** that opens when the app fails to start three times in a row.

### Use a second PC

**Bridge Network** links two of your PCs on the same home network. Your companies
can then use the AI models running on the other PC, and you can let it do single
tasks. It is off until you turn it on, and you confirm the link on both PCs. A
task runs there only if that PC's owner agrees, in one folder they chose, without
programs and without internet. Switching it off stops the other PC's work for you
at once. Removing a PC, or one of its rights, waits for offers already under
way and then takes everything back. People who may not see a company do not see
its tasks' titles there. It was tested with two copies of the app on one PC, not
yet with two real PCs. More: [Bridge Network](docs/user/bridge-network.md).

### For developers

All of this is optional.

- **Connect GitHub** with an access token under **Marketplace > Apps > GitHub**.
  [One page](docs/user/repositories.md#step-by-step-to-your-first-pull-request)
  leads you step by step to the first pull request.
- **Connect Forgejo** under **Marketplace > Apps > Forgejo**: an account on
  Codeberg or your own Forgejo server, with a token. The address must use https
  (http only for a server on this computer). The app checks each permission and
  says which one is missing. Employees clone, push branches and open pull
  requests there as with GitHub. Test results, merge readiness with reviews and
  branch protection, merging, labels, comments, releases and Actions runs work
  too. See [what Forgejo cannot do yet](#what-it-cannot-do-yet) and
  [Forgejo](docs/integrations/FORGEJO.md).
- A repository belongs to one company, and to one of its projects if you like.
  Employees work only in a repository you opened to them, on their own branch,
  starting from the branch you chose. They use the repository's https address and
  your token; ssh addresses are refused.
- You choose the folder for the copy with a folder picker. **Remove from the app**
  forgets a repository; its folder, branches and everything on the server stay.
- For each repository you choose: prepare the pull request and let me open it, or
  open it by itself. Until you choose, it is only prepared.
- **Development** shows the work folder of every task, what changed in it and what
  is running there. **Testing** lists every recorded test run with its real
  result. A passed run can be the proof for a task.
- **Repository actions**: save named commands such as "run tests". Before you
  approve one, you see exactly what will run. If a file it uses changes, it asks
  you again.
- On GitHub, failed checks and comments from reviewers you trust can become
  tasks, and automations can start from an issue, label or review comment.
- **Employees can work through Claude Code**, with or without a repository. After
  you allow it, Claude Code may read and change files in the task's own folder. It
  cannot run commands or use the web. It needs Claude Code 2.1.314 or newer. This
  was tested against a stand-in program only, not the real Claude Code. Other
  coding apps, such as Codex, can work on tasks too.
- A coding app is told the employee's job and what they are responsible for, with
  their lessons. Questions it needs, such as its first use or whether you trust a
  repository it loads settings from, appear on the task's page.
- When you approve the work of a coding app, you see the files it changed, read
  from git. Its risk is never shown as low, and a file that cannot be read makes it
  "unknown". If anything the app asked for was refused, the project's checks are
  skipped and the task says so.
- **73 kinds of AI connection** (one of them, IBM watsonx.ai, cannot be
  connected yet), including any OpenAI-compatible address. New in 0.1.5 online:
  Meta Model API, Nebius Token Factory, Scaleway, OVHcloud AI Endpoints, IONOS
  AI Model Hub, Upstage, Reka, Featherless, Chutes, FriendliAI, Nscale,
  Venice.ai, Requesty, StepFun, Pollinations, Parasail, Inference.net, NanoGPT,
  GMI Cloud and Volcengine Ark / BytePlus ModelArk. New on your computer:
  llamafile, KoboldCpp, text-generation-webui, Docker Model Runner, Lemonade
  Server and Foundry Local. Models are read from the service's own list, or
  typed in where it has none. Sources:
  [services added in 0.1.5](docs/integrations/providers/more-services-0.1.5.md)
  and [all providers](docs/integrations/PROVIDERS.md).
- **Ollama** now loads each model with 16,384 tokens of context (or less if the
  model is smaller) instead of 4,096, so long prompts are no longer cut. To give
  a model more room, set **Context window** in **AI Models > the model > Edit
  details**; more room needs more memory. Models Ollama reports as unable to use
  tools are marked **Chat only**, and work on a single local model that fails
  says why it waits.
- Outside tools through MCP, and outside agents through the Agent Client
  Protocol (ACP).
- The app can update Git, Node.js, rustup, PowerShell 7, the .NET 8 SDK, Claude
  Code and the Codex CLI when you click.

## What it cannot do yet

- **It runs on Windows only.** There is no Mac or Linux version.
- **Plan sign-in is new.** Signing in with Claude or ChatGPT was not tried with
  a real account yet. In the chat, an answer through Claude Code uses no tools.
- **A boss in Claude Code does less.** It cannot set up the models and backups
  of the people it hires (you set them), and it uses no tools in chat. Only
  Claude Code can be the boss today. Codex cannot yet: its documentation shows
  no way to turn its tools off for planning.
- **Forgejo does less than GitHub.** Automations started by events, fix tasks
  when tests fail, tasks from review comments, updates in a channel and separate
  tools for employees work with GitHub repositories only for now. For a Forgejo
  repository they are greyed out, with the reason. Forgejo was tested against a
  stand-in server only, not against Codeberg or another real server.
  **Gitea is not supported.**
- **The services added in 0.1.5 were not tried live.** No key was used and no
  chat request was made to them in testing.
- **Voice is new.** We measured it with recordings and did not try it with a real
  microphone. Ctrl+Space works only while the app is in front. Hands-free hears
  everyone in the room, and a television too.
- **Only you can put your own plan to work.** Your Claude sign-ins and your
  ChatGPT plan work only when you, the owner, set them up and allow them. A
  linked device can never use your ChatGPT plan. You can save several accounts to
  keep, say, work and private apart. RivoBot never moves work to another account
  of the same vendor because one has reached its limit, and the limit backup
  never does either.
- **A plan is not an API key.** A Claude or ChatGPT plan does not give you one.
  The vendor decides what your plan allows.
- **Spending limits and AI apps on this PC.** Task runs and chat answers through
  Claude Code and other AI apps on this PC count towards spending limits,
  but their cost is always "unknown". So under a money limit they wait for you,
  unless you allowed work with no known price. Under a token limit they do not
  start at all, because these apps cannot promise to stay within a number of
  tokens. Your ChatGPT plan is not used under a token limit either, for the same
  reason. In the chat, under a money limit, an answer through Claude Code is
  held to one turn and 8,192 output tokens. Prices are estimates.
- **Work that an automation started is stricter.** Nobody is there to answer, so
  an employee may only read, list and search ordinary files alone. What can wipe
  work waits for you, and anything else is refused unless you allowed exactly that
  before. Such work never opens a pull request by itself.
- **Browser sign-in apps wait.** The 39 Marketplace apps that only sign in
  through the browser cannot be connected yet.
- **The Knowledge Base reads text only.** Paste the text of a PDF or Word file.
  Its search looks for words, not for meaning.
- **The phone link does not chat.** Telegram handles approvals and the
  emergency stop. To write to employees away from your desk, use the Discord bot.
- **Undo has gaps.** Files changed by a command, and anything outside the work
  folder, cannot be put back.
- **Scheduled work runs only while the app is open** or next to the clock.
- **Translations are made by a machine.** A few texts are still English only.

## Privacy and safety

- **Your data stays on your computer**, in one data folder that Settings shows
  you. There is no RivoBot account and no RivoBot server.
- **What leaves your computer:** what you and your employees send to the AI and
  apps you connected, web pages employees open or automations watch, downloads
  you start, and update checks if you turn them on. If the Discord app is running,
  your Discord profile shows that you use RivoBot and how many employees are
  working, without names; you can switch that off under **Settings > Discord**.
  Telegram and the Discord bot are used only if you set them up. With an AI on
  your own computer, the conversation stays there.
- **Your voice stays on your computer.** Sound is never sent anywhere.
- **Keys are kept in Windows' own password store.** The app cannot show them
  again, and the app never gives them to the AI (see
  [what the command guard does not stop](#what-the-command-guard-does-not-stop)).
  Passwords and keys in log lines and employee memories are hidden when they
  match known patterns. A Forgejo token is sent only to the server it was
  connected for, and a token that looks like a GitHub token is refused there.
- **A secret on its way out is held** until you decide. The check covers tool
  calls such as web requests, connected apps, commits and pull requests. It does
  not see what a started program sends, what Claude Code does with its own tools,
  the text sent to your AI service, or a cleverly hidden secret.
- **Your logins stay yours.** Employees' git runs without your logins: no
  credential helper, no extra web headers, and ssh without your keys or
  ssh-agent. Only you can set up or pair the Telegram phone link and the
  Discord bot.
- **Risky actions wait for you.** The rule is ordinary program code, not a request
  to the AI. Deleting folders, force-pushing code or uninstalling software
  always asks, whatever you allowed before. You can add your own "always ask"
  patterns. The guard cannot be turned off.
- **The emergency stop** (the red **Stop** button, or Ctrl+Shift+E) halts all AI
  work, on this PC and on linked devices, and drops requests that are already
  running. The AI service may still charge for those. Nothing can be approved
  while the stop is on, and nothing is handed to a backup. It stays on until you
  release it, also after a restart.
- **A security log** records who allowed what, and shows if someone changed it.
- **Restores are checked.** A backup is put back only if it is the restore you
  asked for.
- **An AI can be wrong, and a web page or file can try to trick it.** When the app
  recognises a text that gives your employees orders, it warns them and tells
  you. It misses reworded ones. Read before you approve.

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
- RivoBot's own data folder, and other employees' folders;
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

RivoBot itself costs nothing under its open-source licence. The AI you
connect is separate:

- **Your Claude or ChatGPT plan:** you pay the vendor for the plan, and its
  limits apply. RivoBot adds no charge. This also holds for a boss in Claude
  Code and for a coding app used as a backup: each uses its own plan's limits.
- **An API key:** you pay the service under your own agreement with it. Most
  charge for each use. Of the services added in 0.1.5, only Scaleway and
  Pollinations state a free tier, and both have limits; the others are paid.
  The service sets its prices and limits and can change them.
- **An AI on your computer, and voice:** no charge per use. They use your
  computer.
- **Autopilot** hires on the cheapest model you rated as good enough, but work
  on a paid model still costs money. Set budgets first.

The app shows a price only when it knows one, and says "unknown" when it does
not.

## Licence

RivoBot is open source under the [GNU AGPL v3](LICENSE) (`AGPL-3.0-only`).
Everyone may use, change and share it, companies included. If you give out a
changed version, or let others use one over a network, you must share its source
code under the same licence.

A company that does not want those terms can buy a commercial licence. See
[LICENSING.md](LICENSING.md). Versions up to v0.1.1 were published with all rights
reserved. **Settings > About** shows the licence, a link to the source code and
the licences of the other software inside the app.

RivoBot is not affiliated with the AI services and apps named here. Their names
and logos belong to them.

## Build from source

You need Windows, [Rust](https://rustup.rs) (the version in
[rust-toolchain.toml](rust-toolchain.toml) is installed for you), Visual Studio
Build Tools, Node.js, pnpm, WebView2 and git. You need no API key.

```powershell
git clone https://github.com/Domin-Studio/RivoBot.git
cd RivoBot\apps\desktop
pnpm install
pnpm tauri dev      # run the app
pnpm tauri build    # make the installer
```

Set `AMERICANAI_DATA_DIR=<folder>` to keep experiments away from your real data
(the environment variables keep the old name). That folder still shares the
Windows password store and the browser profile with an installed copy. To try
the app next to an installed one, make a **test profile** build. It exists only
as a debug build: a release build with it does not compile.

```powershell
pnpm tauri build --debug --no-bundle --features test-profile
$env:AMERICANAI_TEST_PROFILE = "D:\aai-test"   # an existing folder, apart from the app's own folders
```

Then start the built program from that window. It keeps its data and browser
profile in the test folder, keeps secrets in memory only, never checks for
updates, and does not look for Claude Code or the other AI apps on the computer.
It refuses to start without the folder.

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

- [Owner's guide](docs/user/GETTING_STARTED.md): short pages without technical
  words
- [User guide](docs/user-guide/index.md): every screen in more detail
- [Working on a repository](docs/user/repositories.md): GitHub and Forgejo, up
  to the first pull request
- [Roadmap](ROADMAP.md): what is there now and what is wished for later
- [Marketplace apps and where each entry comes from](docs/integrations/APPS.md)
- [Report a problem or ask for something](https://github.com/Domin-Studio/RivoBot/issues),
  or use **Settings > About > Report a problem** in the app
