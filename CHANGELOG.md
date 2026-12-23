# Changelog

The latest release is **v0.1.5**. Numbers like (#40) are pull requests.

Words used below:
- **In the app**: you can use it from the desktop app.
- **Backend ready, not yet in the app**: the code and its tests exist, but no
  screen uses it, or its app commands still answer "not connected yet".
- **Engine only** (older entries): committed with tests, no screen.

## v0.1.5

**AmericanAI is now RivoBot.** Same app, new name and icon. Updating from 0.1.4
installs RivoBot in place of AmericanAI and removes the old program files,
shortcuts and Settings > Apps entry; the data folder, saved keys and settings
are the same ones as before. The repository moved to github.com/Domin-Studio/RivoBot
(old links are forwarded).

Every employee's picture changes once: employees are now little robots and companies workshops.

### More AI services

- **In the app**: 20 more online AI services, each with your own key, and 6
  more programs for models on your own computer. Models are always read from
  the service's own list (or typed in where it has none). Online: Meta Model
  API, Nebius Token Factory, Scaleway, OVHcloud AI Endpoints, IONOS AI Model
  Hub, Upstage, Reka, Featherless, Chutes, FriendliAI, Nscale, Venice.ai,
  Requesty, StepFun, Pollinations, Parasail, Inference.net, NanoGPT, GMI
  Cloud, Volcengine Ark / BytePlus ModelArk. On your computer: llamafile,
  KoboldCpp, text-generation-webui, Docker Model Runner, Lemonade Server,
  Foundry Local. Only Scaleway and Pollinations state a free tier, with
  limits; the others are paid. No live calls to these services were made in
  testing. Sources: `docs/integrations/providers/more-services-0.1.5.md`.

### The boss in Claude Code

- **In the app.** The boss (CEO) can plan and answer in Claude Code signed in
  with your own account, instead of a model from AI accounts. Choose it in **New
  company** (**Coding apps with your sign-in**) or later on the boss's page
  (**The boss's AI**). Owner only; recorded in Activity.
- Plans are drafted in Claude Code with no tools in an empty folder and checked
  like any plan; an invalid answer is asked again, three tries in all. Autopilot
  plans the same way.
- It uses your Claude plan's limits. A limit or a lost sign-in stops planning
  with the reason ("Claude Code reached its limit until 14:00", "Claude Code is
  not signed in"); it never switches to another model or another login.
- Apps that cannot plan or answer by themselves are listed switched off with the
  reason, and refused as boss by the app itself, for example Freebuff ("only
  opens in a terminal you drive").
- Not available with a boss in a coding app: setting up hires' models (the
  boss's staffing tools) and tools in chat.

### Any model for any position, your choice

- Every connected model can be chosen for the boss or any employee in **New
  company**, the fallback editor and **Hire**. When the app only advises against
  it (not rated yet, below the tier of the position or job, no tool support, a
  small context, no image input), it is shown with a plain warning of what may
  not work instead of being greyed out. One confirmation; the choice and the
  warning are recorded.
- Still refused, enforced by the app: connections that are not ready, models no
  account offers, coding apps that cannot work unattended (Freebuff), others'
  sign-ins, budgets, the emergency stop and approvals. Automatic choices (the
  boss's staffing, autopilot, the router's substitutes) still take only models
  that fit.
- Codex cannot be the boss yet: `codex exec --json` gives machine-readable
  output, but its documentation shows no way to turn its tools off for planning.

### Good to know when updating

- **No database changes.** The new setting is kept in the existing settings.

### When a coding app reaches its limit

- **In the app.** On an employee's page, under their coding app: **When the limit
  is reached**: **Wait for the reset** (the default, as before) or **Hand the task
  to a backup until the reset**, with an ordered list of backups you choose. A
  backup is another company's coding app, or an AI model the app runs itself on
  an API key or on this computer. Owner or admin only, recorded in the audit log.
- The backup carries on in the same folder with the work so far and is told why.
  The task's page says who works now and until when; the task's history and the
  audit log record the handover. After the reset the next run goes back to the
  employee's own app. A backup's run is never cut off.
- **Never another account or login of the same app**: refused when saved and
  checked again before every handover, so the vendor's limit for one account is
  never worked around. A backup at its own limit is skipped.
- Each backup says what it costs: its own plan, money for every message (API
  key), or free (only a model on this computer). Only the reset time the app
  reported is shown, or "not known".
- Budgets, pauses, the emergency stop and approvals apply to backups. A coding
  app that cannot change files without asking is not used, and the list says
  why.

### Local models (Ollama)

- **Work on one local Ollama model says why it waits.** When the only model fails, the reason names it and says what went wrong (it cannot use tools; it kept writing tool calls that could not be read; it did not answer) instead of "all options exhausted: ... already failed for this work". A tool call Ollama cannot read no longer puts the Ollama account on a cooldown or opens its breakers, and the same model is asked again up to 3 times. A model without tools now waits with that reason instead of failing as an "invalid request". The AI Models page marks models Ollama reports as unable to use tools as **Chat only**.
- **Long work prompts on Ollama are no longer cut.** Ollama loaded models with 4096 tokens of context and silently cut longer prompts. RivoBot now talks to Ollama's own chat API and loads each model with 16384 tokens (or less if the model is smaller); the router plans with that same size. To give a model more room, set **Context window** in AI Models → the model → Edit details (more room needs more memory).

### Forgejo

- **Repositories on Forgejo.** **Marketplace > Apps > Forgejo** connects an
  account on Codeberg or your own Forgejo server with a token (https only;
  http only for a server on this computer). The app checks each permission and
  says which one is missing. Only the owner or an admin may connect or
  disconnect, and the audit log records it without the token.
- Employees clone, push branches and open pull requests there, as with GitHub.
  Test results (commit statuses), merge readiness with reviews and branch
  protection, merging, labels, comments, releases and Actions runs work too.
- **Not for Forgejo yet:** automations started by events, fix tasks when tests
  fail, tasks from review comments, updates in a channel and separate tools for
  employees. They are greyed out for Forgejo repositories, with the reason.
- Gitea servers are not supported. See
  [docs/integrations/FORGEJO.md](docs/integrations/FORGEJO.md).

## v0.1.4

Hotfix 1 for v0.1.3: give the CEO one goal, and the company plans, hires and
works by itself.

### Good to know when updating

- **No database changes.** Autopilot keeps its list in the existing settings.
- **After New company** the app now opens **Planning** for the new company
  (before: the company list). The guided first start still ends in a chat with
  the boss.

### Autopilot

- **One goal to the boss.** **Planning > Give your boss a goal**: the CEO drafts a
  plan, told to make reasonable assumptions instead of asking. For each skill
  nobody has, the best matching job is hired on the cheapest rated model good
  enough for it, at most **Most new people the boss may hire** (3 unless changed,
  10 at most). Someone already employed who covers it gets the work instead. The
  plan is approved, tasks go to the people hired for them, and what can start
  starts.
- **It keeps going.** When work on a task of the project ends, and on the work
  timer (so also after a restart), tasks that have become ready get an owner and
  start. Autopilot starts each task once: a task you stopped, or that failed, is
  not started again behind your back.
- **Hand to autopilot** on a plan waiting for your OK does the same for that plan.
- **On autopilot** lists the goals with progress, and **Stop autopilot** switches
  one off; **Turn on again** switches it back on (tasks you stopped stay stopped). You get a notice in the bell when a goal is finished.
- **What it leaves for you:** the CEO's blocking questions, jobs with no rated
  model good enough, jobs that need a stated purpose (such as Reverse Engineer),
  and tasks that need your approval. Budgets, pauses, the emergency stop and tool
  approvals apply as to any work. Work on a paid model costs money as usual; the
  goal box says so.
- **German texts** of autopilot use the formal "Sie", like the rest of the app.

### Fixes

- **Bridge Network: a removed PC no longer keeps work.** A task offered at the
  moment a PC was revoked, or lost its right to run tasks, could still be given
  to it (and, after removing the right only, run there). Removing a PC or a
  right now waits for offers already under way, then takes everything back. The
  same holds for model calls when a PC's models are switched off.
- A backup test no longer fails on a busy test machine.

### Releasing

- The release build may take up to 3 hours (was 2). The v0.1.3 build used the
  full 2 hours and was stopped while saving its cache, after the release was
  already made.

## v0.1.3

You can now talk to your employees, give them documents to look things up in, and
see what they learned. The five pages that said "planned" are built: Knowledge
Base, Communication, Bridge Network, Development and Testing.

### Good to know when updating

- **Make a backup first** (**Settings > Backups**).
- **Some employees ask more often.** Whoever was hired for a job that always asks
  (DevOps Engineer, Release Manager, Security Auditor, Reverse Engineer) gets that
  rule back at the first start. You get one notice. If the job can no longer be
  found, the employee asks every time and is listed on the Approvals page until
  you decide (#394).
- **Nobody works in a repository you have not opened to employees.** Before, an
  employee on Claude Code could. A task whose only repository is closed stops and
  asks on its page.
- **Employees on Claude Code ask before they change files.** Their task waits
  with the button **Allow ... to change files**. Employees who could already
  change files go on without a question. Claude Code must be version 2.1.314 or
  newer. Whoever uses the GitHub Copilot CLI is asked once more to approve it
  (#409).
- **A repository belongs to a company.** With one company this is set for you.
  With several, the repository shows **Which company works on this?** and nobody
  works in it until you answer (#383).
- **Pull requests are only prepared** until you choose "by itself" for a
  repository. New work starts from the work branch you chose; before, it started
  from the default branch (#364).
- **GitHub tools reach less.** With the connected account they work only in
  repositories connected to the employee's own company, and search and some other
  tools are refused. A separate key is not limited by the app (#367).
- **Practice mode leaves the work to a real AI.** An employee whose list of models
  names both now works with the real one, which can cost money (#352, #417).
- **Notifications make a sound** when someone needs you or work failed. One switch
  in **Settings > Alerts and phone** turns it off (#371).
- **Repositories, Development and Testing are in the menu only** when a git account or a
  repository is connected. Quick search, links and pins always reach them
  (#358, #359, #362).
- **Company setup files can hold documents.** An older version of the app refuses
  such a file (#412).
- **Database changes.** This version adds migrations up to 0139.

### Voice

- **Talk instead of typing.** Hold the microphone in the message box, or
  Ctrl+Space, and speak. Your words are sent as an ordinary message, or put in the
  box first if you switch on **Check the text before sending** (#397).
- **Answers read aloud**, one at a time or as they arrive. Use the voices of
  Windows, or download natural ones (#418).
- **Voice messages** with a player and the text. You listen and correct before you
  send. The AI gets the text, not the sound (#419).
- Speech and text are turned into each other on this computer. The downloads
  (about 670 MB for speaking, about 400 MB for natural voices) start only when you
  agree. The natural voices (Supertonic) are a separate download under the
  OpenRAIL-M licence. **Settings > Voice** shows their makers and licences and
  deletes them.
- **Conversation**: press the headphones at the top of a chat. Answers are read
  aloud; with **Hands-free** the microphone stays on and your words are sent after
  a short pause. Press **Interrupt** to speak while an answer is read. With **I'm
  wearing headphones**, speaking interrupts it. The microphone closes when the
  window is minimised or closed, when the app or Windows is locked, at the
  emergency stop, and after three silent minutes (#433).
- Ctrl+Space works only while the app is in front.
- *Measured with recordings, not tried with a real microphone.*

### Chat and communication

- **Communication**: channels, announcements, and a searchable record of what your
  employees write to each other. Messages there start no work (#388, #422).
- **Previews** of web pages and drawings (HTML, SVG) in answers and in Files.
  Nothing in them runs, and nothing is loaded from the internet (#366).
- An empty chat shows three first messages that suit the employee's job (#372).
- Quick search answers "How do I...?" with one sentence and the right screen
  (#374).
- Error messages no longer cover the Send button (#416).

### Companies and employees

- **Knowledge Base**: documents for a company, a department or chosen employees.
  Employees search them and are asked to name the source. PDF and Word files are
  not read; paste their text (#378).
- Under an answer, and in the record of a run, you see which documents the
  employee was really given. People who may not manage the company do not see
  document text in work records (#400).
- **What your team has learned.** Employees learn from failed and stuck work too.
  The app works out a likely cause by fixed rules, without asking an AI, compares
  similar work before and after, and stops using a lesson that did not help.
  You can keep, change, forget or undo (#391).
- A correction you write in the chat becomes a lesson when you press **Remember
  this as a lesson?** and check the words. No AI is asked (#434).
- **Who does what best** also shows the time, tokens and cost of a usual task.
  What was not recorded for every task is "not known", and these figures do not
  decide who is named (#436). A new task gets a suggested kind of work, which you
  can change (#435).
- Pass a lesson on to colleagues (#404). Work done three times is drafted as a
  skill for you to approve (#405). **Who does what best** names someone only when
  there are enough tasks and a clear difference (#406).
- Choose for each employee when they ask you. It can be stricter than the company's
  rule, never looser (#394).
- **Delete a company.** You see what goes and what stays, and type its name. There
  is no undo (#373).
- **Bring a retired employee back.** They return paused (#370).
- Job profiles can be added, changed and deleted (#402). Company limits, such as how
  many employees work at once, can be changed (#398).
- The wizard for a company with a boss can be finished: you rate the AI model there
  (#357).
- Company setup files carry the Knowledge Base documents and who may read them
  (#412).

### Work and approvals

- **What AI may do** shows for each employee what they do alone, what they ask
  about and what they never do, from the same check that decides real actions.
  **Change** gives or takes back an ability and lists first what else comes into
  effect. A company-wide rule for when employees ask is set there too. Actions can
  be allowed for 24 hours. The list can be saved as a file (#377).
- Hiring no longer ends in a greyed button: without a suitable AI the window says so
  and leads to connecting one, and an agent can be hired again from the Marketplace.
- **Refusals say what is wrong and what to do**, usually with a button that leads
  there. The task page says what holds a task before you press Start (#398).
  Switched-off buttons say why (#407).
- **Try again** on a failed task (#428). A paused employee's task says who is
  paused and why, with **Resume** (#416).
- **Allow files to be analysed.** On the task of a reverse engineer or security
  auditor you choose the files, say why, and can take it back (#386, #428).
- An empty answer of the AI is asked again, at most twice, and then the task fails
  with the reason. Before, it counted as done (#415).
- Undo changes: the list updates by itself, stays on the work you chose, and names
  the task and the employee (#365). "Restore all files" restores only what you saw
  (#375).
- An open task of a retired or suspended employee cannot be started. It offers
  **Assign someone else** and **Bring them back** (#395). Their waiting actions can
  only be denied (#430).

### Automations

- **Only when something changed.** An automation can first look at a web page, a
  feed, a file, a folder or a repository, without using AI. If nothing changed, no
  work starts and the history says so (#401).
- **An AI model for each automation.** If it cannot be used, another of the
  employee's models takes over only if it is known to cost no more (#401).
- **Work an automation started may read ordinary files.** Nobody is there to
  answer, so employees there read, list and search files alone; what can wipe work
  waits for you, and everything else is refused unless you allowed exactly that.
  Such work never opens a pull request by itself.

### AI accounts and AI apps

- **Employees on Claude Code can change files**, only in the task's own folder. They
  cannot run commands or use the web. When Claude Code was not allowed a change,
  the result says so (#409). *Tested against a stand-in program only, not the
  real Claude Code.*
- **The first use of an AI app** by a company now asks you under Approvals and on the
  task's page too, and says what the app may do. The work waits quietly until you
  answer; before, the task kept going back and forth. After a no you can choose
  **Ask me again** (#431).
- **Coding apps are told the employee's role**: job title and responsibilities, with
  their lessons (#423).
- **Approving a coding app's work shows its files from git.** Its risk is never
  low; a file that cannot be read makes it "unknown". The app's own text can no
  longer stand in for the list of files.
- A task asks on its page whether you trust a repository the app loads settings
  from. After a refused request, the project's checks are skipped.
- A server on this computer costs nothing per message unless it passes requests on
  to a paid AI service. One at another address may charge.
- **Outside agents work without a repository**, in a plain folder that the app
  makes. Nothing there is sent anywhere (#387).
- **Several Claude accounts**, for example one for work and one private. Work never
  moves to another account because one has reached its limit (#356). *Not tried with
  a real account.*
- The names you give these accounts are shown only where accounts are managed (#413).
- Free ChatGPT accounts: the card says before the sign-in that they usually do not
  work here, and shows other ways after a refusal (#350).
- Being signed in to Claude counts as having an AI connected (#350, #363).
- Work held by a rejected key goes on after a successful test or a new key (#379).
- The page your browser shows after signing in has a proper look (#349).

### Two PCs (Bridge Network)

- Link two of your PCs on a home network. Both show the same number, and you
  confirm it on both. Nothing listens until you turn it on (#380, #381).
- Use the AI models running on the other PC. Your keys and online AI services are
  not shared (#381).
- Let the other PC do single tasks: in one folder its owner chose, without programs
  and without internet, after a yes there (#414).
- Switching Bridge off stops the other PC's work for this one at once. People who may
  not see a company do not see the titles of its tasks.
- *Tested with two copies of the app on one PC, not with two real PCs.*

### GitHub and code

- **GitHub is one app in the Marketplace**, with one connection. Before you
  disconnect, the app lists what stops and what stays (#367).
- GitHub and repositories are optional everywhere (#362).
- **Step by step to your first pull request**: one page with eight steps (#403). It
  also asks for the right to change files and starts the first task.
- **Remove from the app** forgets a repository; its folder and GitHub stay as they
  are. The folder for a new copy is chosen with a folder picker.
- **Pull requests from finished work**, prepared for one click or opened by
  themselves, as you choose for each repository. This choice never covers
  merging (#364).
- **Development**: the work folder of every task, its changes, the actions you
  approved, and a clean-up that lists unsaved work first (#359).
- **Testing**: every recorded test run with its real result. Run tests again, or use
  a passed run as proof (#358).
- *GitHub was played by a stand-in in the tests of these steps.*

### Notifications, updates and help

- A sound for what needs you, and a test button (#371).
- The bell and the search use your language and name the company (#390).
- **Report a problem** in **Settings > About** opens a public form on GitHub with
  only the version and Windows filled in. You send it yourself (#376).
- Update Git, Node.js, rustup, PowerShell 7 and the .NET 8 SDK from inside the app.
  Windows asks for permission where it is needed (#354, #355, #393). *Not tried
  with a real update.*
- App updates: a finished download is kept (#361), and the release is checked again
  before it is installed. A withdrawn version is not installed (#392).

### Fixes

- A task that waited for another one starts even while something else is being
  saved (#353).
- A failed backup copy says so (#384). A window that is busy stays open when you
  press Escape (#351), and Escape closes only one window (#366, #402).
- Reasons, errors, the assistant, company templates and numbers follow your language
  in many more places (#351, #368, #375, #384, #402, #411).
- Small windows: headers, rows and cards fit (#360). Marketplace apps without a
  logo show an icon of what they do (#348).
- A repository whose folder is gone no longer breaks the Repositories page (#403).
- German texts address you as "Sie" everywhere. Polish texts are more consistent.

### Security

- **Secrets on their way out are held.** Before a tool call that can reach outside,
  the app looks for keys and passwords in it. A hit waits for the owner or an
  admin, whatever was allowed before. It does not see what a started program sends,
  what an outside agent does with its own tools, or the text sent to the AI service
  (#389).
- **Text that gives orders is marked**, wherever it comes from. The employee is
  warned and you get a quiet notice. Reworded orders are missed (#385).
- **Stop** also ends a request that is running (#382), a plan or assistant answer
  being written (#408), and work that has only just begun (#430). The AI service
  may still charge for a request that was cut off.
- The approval of one start of an outside agent counts only for the employee it was
  asked for (#430).
- Links that lead out of a task's folder are never followed when finished work is
  collected (#364, #387).
- Text of a failed task can no longer slip into later instructions as if it were
  yours (#391).
- A rating given under AI Models is in the security log (#417).

### For developers

- CI: faster Rust checks with the same tests (#369).
- New crate `aai-voice`. It runs ONNX Runtime 1.28.2 in a process of its own; the web view
  gets no microphone permission.

## v0.1.2 (21 December 2026)

The app is now simple first. It opens in a chat with your employees, looks and
works like a messenger, and the first start takes three short steps. You can use
your own Claude or ChatGPT plan.

### Good to know when updating

- **Make a backup first** (**Settings > Backups** in v0.1.1).
- **Your colours stay.** New installs use orange. If v0.1.1 saved your accent
  colour, it stays, so the blue of v0.1.1 stays blue. Blue is still one of the
  accent colours in **Settings > Look and language**.
- **The app opens in the chat.** Every other screen is under **More**, and
  **Show all features** there brings back the full bar. Your pins are kept.
- **Some screens have new names:**

  | v0.1.1 | v0.1.2 |
  |---|---|
  | AI Workspace | Model chat |
  | Agents (your AI accounts) | AI accounts |
  | Runs | Who is working |
  | Reviews | Approvals |
  | Budgets | Spending limits |
  | Permissions | What AI may do |
  | Provider dashboard | AI services |
  | Resources overview | AI health and limits |
  | Agent apps | AI apps on this PC |
  | MCP Servers | Outside tools (MCP) |
  | Audit Log | Security log |

- **More is hidden in logs.** In a line such as "login failed: password=...", the
  password could stay readable. It is now hidden: passwords and keys are hidden
  when they match known patterns. Log lines and memories
  written before the update stay as they were. An ordinary word after "password:"
  is hidden too (#154).
- **Fewer notifications.** If you never saved notification settings, decisions
  still come at once and the rest arrives as one summary. Saved settings stay as
  they were (#112).
- **A task with a pull request is done only after the merge.** This also applies
  to tasks you already have (#155).
- **ssh addresses for repositories are refused.** Employees' git uses https and
  your token. A repository that was set up with an ssh address shows what to do
  in plain words (#278).
- **AI apps on this PC now go through spending limits.** Task runs and chat
  answers through Claude Code, Codex and other AI apps on this PC count towards
  the company's and the employee's limits. Their cost is always "unknown". Under
  a money limit, with "allow work with no known price" off (the default), they
  wait for you. Under a token limit a task run does not start, and a chat answer
  does not start either, because these apps cannot promise to stay within a
  number of tokens. Under a money limit a chat answer through Claude Code is
  held to one turn and 8,192 output tokens. Before v0.1.2 these task runs
  skipped the limits, and the chat showed an invented estimate (#284, #286,
  #290). Requests to other AI services carry the output limit that the spending
  check counted (#277).
- **Only the owner can put their own plan to work.** An admin can no longer
  connect, switch on or staff an employee on the owner's own Claude Code
  sign-in or ChatGPT plan. Anyone with the right can still switch it off. The
  employee page and the chat say when an employee works on the owner's own
  account (#289).
- **AmericasM Expert is no longer a built-in skill.** It is a download in the
  Marketplace. If you used it, you keep it (#222).
- **AmericanAI is now open source** under AGPL-3.0-only, with a paid commercial
  licence for companies that want other terms. Versions up to v0.1.1 keep "all
  rights reserved" (#145).

- **Your ChatGPT plan is not used under a token limit.** OpenAI does not let a
  plan request carry an output limit, so the app cannot hold its answer to the
  tokens it counted. The run stops and says why. A money limit alone works as
  before (#340).
- **Stop holds waiting approvals.** While the emergency stop is on, waiting
  approvals for automation steps, repository pushes, outside agents and plans
  cannot be approved. They stay waiting until you release the stop and decide
  (#305).
- **"What's new" after an update.** After an update the app shows a short window
  once, with a few highlights and a link to the full release notes. A new
  install does not show it (#293).
- **Database changes.** This version adds migrations up to 0118, among them
  0116 (archived chats), 0117 (start points kept for a repository's clone
  folder) and 0118 (spending warnings). Make a backup before you update.

### Chat

- A chat screen for you and your employees, with people on the left and the
  conversation on the right. Search, filters, unread counts and open tabs
  (#108, #131, #198).
- Employees answer your messages. If someone is working, your message reaches
  them at their next step. If they are free, it starts one answer (#113).
- You see an answer while it is written, can stop it, and can see what it used.
  A message that could not go out says why and waits for your click (#184).
- Steps, plans, approvals and questions are inside the conversation (#150).
- Messages to someone who is busy wait. You can change or take back your
  message until the employee reads it. A held message says why it waits, with
  the button that fixes it, and stays held until you send it (#174, #240, #250,
  #258, #261, #276, #288).
- Attach pictures and text files: pick, paste or drop them. Files from earlier
  in a chat go to a newly chosen AI only after you were told. At most 20 files
  or 40 MiB can wait unsent per person (#191, #252).
- **Question cards**: an employee can ask you to choose. The card shows in the
  chat and in Needs you. An answer is never an approval and never grants a right
  or money (#141).
- Quote a message, pin a person, mark as unread, and "unread from here" (#139,
  #226).
- **Archive a chat.** It comes back by itself when there is a newer message or
  the employee waits for you. The Chat button shows how many chats have unread
  messages (#316).
- Every message shows when it was sent (#300).
- **Save as**: a conversation or a task as a Markdown or web page (HTML) file.
  Costs are shown only where they are known, never estimated (#332).
- Why work stopped, with **Keep going**; the question about money; context use;
  **Save as skill** on finished work (#156, #226).
- Choose how hard a model thinks, per employee and per conversation, when the
  model is known to have levels (#230).
- Answers show tables, code, checklists and diagrams (#125, #196). An answer
  that was cut off at its length limit says so in the run details (#277).
- Model chat and the main assistant have the same look (#85, #189).

### First start and accounts

- The first start connects an AI, asks what you need and introduces one employee.
  Nothing is sent before you press Send (#121, #183, #239).
- Practice mode is called by its name everywhere, Start says in plain words when
  work waits for an AI, and after you connect an AI, work that waited goes on
  (#280, #281, #287).
- **Leave practice mode in one click.** **Connect a real AI** in the chat
  header and in the first chat's welcome replaces practice mode for that
  employee (#315).
- **Use your Claude account.** You sign in on Anthropic's website through
  Anthropic's Claude Code app. A missing Claude Code can be installed from the
  card (#127, #129, #192, #226). *Not tried with a real account yet.*
- **Use your ChatGPT plan.** You sign in on OpenAI's website, and the app uses
  your own plan if OpenAI allows it. The app never moves work between a ChatGPT
  plan and an OpenAI API key on its own (#157, #226). *Not tried with a real
  account yet.*
- **Choose who may use your account**: on the account card, under AI apps on
  this PC, and on the company and employee pages. Taking it back stops running
  work that relied on it (#226, #239).
- Your own plan answers only you. Another signed-in person cannot use your
  ChatGPT plan, and a linked device never can. Only you can put your Claude
  Code sign-in or ChatGPT plan to work for an employee (#275, #289).
- A simpler page for connecting an AI, with a guide for getting a key (#162).
- Simpler pages for models, local AI and AI services (#161, #180, #182).
- **Check it now**: test in the hire step whether an AI can use tools. The step
  says what the check costs before you click. Moving an account to another
  address forgets earlier checks (#256, #275).
- Hire on an AI nobody has rated yet, knowingly (#229).
- **Settings** shows the installed version of Claude Code, Codex CLI and Git, and
  can update them when you click (#147, #185).

### Look

- A messenger look: near-black or off-white, our own orange, rounder cards (#78,
  #91, #111).
- Five buttons on the left and **More** (#152).
- Every employee has their own bird, every company a birdhouse (#137, #201).
- Plain words in all 8 languages, with a test that keeps technical words out
  (#231, #239).
- Error messages, reasons, activity lines and the texts of Settings, Reports, AI
  apps and the Marketplace now show in your chosen language. The English detail
  is behind **Details** (#274, #279).
- Settings for contrast, text size, density and the send key, and a list of all
  shortcuts (Ctrl+/) (#193, #226).
- **Quick search** (Ctrl+K, or the new search button on the bar) finds people,
  chats, tasks, Marketplace apps and skills by name, with a few plain actions
  such as New task (#194, #299).
- The shortcut sheet lists every real key, grouped by screen, and opens from
  Settings. Text sizes have names: Small, Normal, Large, Larger (#304).
- **Accessibility**: focus rings in Windows high contrast, a models table that
  screen readers can read, keyboard use for the usage chart and the calendar,
  and focus that stays in place when you close a chat tab (#303).
- **While you were away**: after at least 30 minutes, Home and the chat show a
  short card with what happened since you last looked: approvals, questions,
  finished and stuck work, and known spending (#298).
- A **work bar** in the title bar: how many are working and when the next
  scheduled run is (#302).
- Home shows what needs you and who is working, for all companies. Start and
  Companies use one meaning of working, waiting and done (#195, #262).
- Settings in four groups (#89, #165).
- Simpler screens for employees, companies, permissions, tasks, approvals,
  projects, planning, repositories, activity, the security log, analytics,
  reports, spending limits, backups and the health check (#146, #160, #163, #164,
  #167, #168, #169, #171, #175, #176, #177, #178, #179, #239).
- Dates and numbers follow your language (#80).

### Companies and employees

- A **handbook** with your rules for every employee of a company (#104).
- **Goals**, linked to projects and tasks. Employees are told the goal (#133).
- **Hire by describing the job** in a sentence (#120, #123).
- **Six small company templates** for newcomers: Small Online Shop, Content
  Creator, Freelance Developer, Study Helper, Local Business and Research Team.
  They write drafts; you post and send them yourself (#325).
- **Own this result**: give an employee a result, a deadline and a spending
  limit, with "ask me first before it goes online" (#136, #255).
- **Suggested work**, off by default. Employees may suggest the next task; Add
  only creates a task that has not started (#128).
- Share an employee as a template, without secrets or company data (#187, #260).
- See, correct or delete what an employee remembers (#105).
- See what fills an employee's working memory, and shorten it (#122).

### Work and approvals

- Send a note to an employee who is working, without stopping them (#90).
- Comment on passages of a plan and send all comments as one note (#140).
- Correct the text of a message, comment or pull request summary while you
  approve it (#119).
- Approvals say in plain words what an employee wants to do, can be decided on
  the task page and show how long they have waited (#81, #117, #239).
- A wall of everyone at work, with two runs side by side (#97, #130).
- Each step of a run shows tokens, time and cost, as far as they were reported.
  Runs on Claude Code show its own cost estimate, which is never counted as
  spending (#92, #143, #241, #254).
- A company can hold new tasks while too many wait for your review (#106).
- Approvals are a list beside the selected item, and the list can be used with the
  keyboard (#77, #98).
- Due dates and filters on the task board, and one switch between list and board
  (#76, #86). Press C to create a task (#86).
- **Files**: everything employees made or changed, with a text preview (#115).
- Turn a finished run into a skill and run it on a schedule. Save test requests
  for a skill and run them as ordinary tasks (#144, #235).
- What a task waits for, and the merge status on tasks and projects (#199,
  #226).

### Automations

- Schedules in plain words, "Ask me first" steps, and a calmer page (#172, #173,
  #190).
- A calendar of scheduled work with a monthly cost range, and an optional
  "ask me first when one run would cost more than" limit (#88).
- Choose what happens after a missed time or a failed step, or start one
  automation after another succeeds (#153).
- Start an automation from a GitHub issue, label or review comment by people you
  list (#134, #166).
- You are told when an automation waits for your answer (#170).
- Each automation's card shows when it last worked, when it last failed and why,
  and a **Failing repeatedly** badge after three failures in a row (#301).
- Calmer run history and starters (#188).

### Marketplace

- A new **Agents** tab with 18 official agents, and agent packages from your own
  sources, reviewed like skills. **Add and hire** adds one and opens the hire
  window (#79, #102, #226).
- **65 official skills to download**, for a company or an employee (#212, #213,
  #214, #215, #222, #309).
- 113 apps, up from 10. 74 can be connected today, including the built-in
  Telegram and Discord links. 39 sign in only through the browser and cannot be
  connected from the Marketplace yet, because none was tried (#206, #207, #209,
  #211, #236).
- **Browser sign-in for outside tools (MCP).** Before the browser opens, a window
  says whose page it is and who gets the access (#217, #218).
- One search for everything, calmer cards, and official logos where the owner
  allows it (#204, #205, #210).
- Go back to an earlier approved version of a skill (#159).
- **Outside agents through the Agent Client Protocol (ACP).** Each permission an
  outside agent asks for needs a person's one-time yes. Only the owner or an
  admin can manage them, and the emergency stop ends them (#242, #243).

### GitHub

- **Connect GitHub from the app** with an access token. The app opens GitHub's
  page with the rights filled in, names any missing right, and stores a new token
  only after GitHub confirms it (#224, #232).
- Check results that cannot be read are named. Automatic merging then leaves the
  merge to a person (#232).
- Comments by reviewers you list become tasks for the employee who opened the
  pull request. Off until you turn it on (#124, #181, #200).
- Commits and pushes are checked against files other tasks are working on, and
  overlap notices survive a restart (#100).
- **Repository actions.** Save a setup script and named commands for a
  repository, such as "run tests". You approve each one after seeing exactly
  what will run, in which folder and with which files; then it runs with one
  click, and a passing run can be the proof for a task. A changed file means a
  new approval (#267, #268).
- **Start points.** New work starts from the commit the app read from the host,
  not from a branch a work folder may have moved. One clone folder belongs to
  one repository, and a start point read from the host is kept for the clone
  folder (#267, #268, #344).

### Notifications, phone and Discord

- Choose between everything, decisions only, or decisions plus a summary.
  Reminders for old decisions. Silence never approves anything (#112).
- Notification settings start with five plain choices ("An approval is needed",
  "Work is finished" and so on). Quiet hours have their own group, with a
  **Still tell me about approvals** switch (#295).
- The phone gets open approvals again after a restart, and a reminder while they
  wait (#93, #118). *The reminder was not tried with a real Telegram bot yet.*
- **Discord bot**: write to your employees from Discord, add tasks, pause work
  or stop everything, through a bot you own. Only the owner can set it up (#236,
  #237).
- **Approvals from Discord**, off by default. The owner can turn it on for one
  confirmed account. Waiting actions then come to that account's direct
  messages, with a typed one-time code to approve or deny. Risky actions can only
  be denied there. `stop` voids every code (#307). *Tested only against a
  stand-in for Discord, not the real Discord.*
- **GitHub updates in a Discord channel**: paste a webhook address, pick
  repositories and kinds of news, send a test. New channels start switched off
  (#211, #246).
- Discord settings explain that Discord hides your own button from you (#202).

### Money

- A task can stop once and ask when it passes an amount you set (#142).
- **Spending warnings** at 70% and 85% of a money limit, once per period, on
  Home, on the spending limits page and as a notification. Only known costs
  count; with unknown costs the warning says "at least" (#333).
- Under a spending cap, a request without its own output limit now carries the
  one the check counted, so the estimate is a ceiling (#277, #284).
- The setting for use without a known price can no longer be changed before it has
  loaded (#87).

### Starting, closing and updating

- Closing the window while work runs asks what to do. The app can keep working
  next to the clock, and can keep the computer awake (#126).
- A second start ends at once when the app is already running (#269).
- After three failed starts a recovery window opens. It can start the app safely,
  and can bring back a backup if the data cannot be opened (#138, #186).
- A bar tells you about a new version, and the restart can wait for running work
  (#84).
- The health check shows storage size and can remove old run records, only when
  you say so (#132).
- Home and the status bar no longer load every finished task, bursts of events
  cause far fewer reads, and the window no longer waits for the security-log
  check (#135, #220, #223).
- **Settings > About** shows the licence, the source code and the licences of
  other software in the app (#221).

### Fixes

- **Web links work again.** Links to web pages did nothing in the desktop app
  (#221).
- **Telegram phone link: only the owner can set it up.** Any signed-in person
  could set up or pair the phone link, which would let their Telegram act as
  the owner. This was also in v0.1.1. Now only the owner can set it up, pair,
  unpair, resume or turn it off (#249).
- **Bug fixes:** chat reasons in your language; a task waiting on its spending
  question starts no run; a run stopped by its job's spending limit says so; the
  calendar lists a run at the first moment of its range; GitHub automations no
  longer skip a check after another automation; task reasons in your language;
  Discord answers a command that finds too many waiting items, few connections
  and one unanswerable question no longer hold up others; putting chat messages
  back and holding them are each one step (#297, #308, #310, #323, #324, #335,
  #336, #341, #342, #343, #345).
- **Newcomer fixes (QA):** practice mode named the same everywhere, Activity,
  the notification bell and task results in your language, the stop notice goes
  away when the stop is released, a plain not-found page, hiring from the chat
  opens the new chat, the first start asks what you need only once, and smaller
  layout and wording fixes (#312 to #334).

### Security

- Secrets are kept out of employee memory, tags and lessons, and passwords are
  hidden in log lines, when they match known patterns (#154).
- **Employees' git uses none of your logins.** No credential helper on any git
  command, no extra HTTP headers, and ssh without your keys or ssh-agent (#259,
  #264, #278).
- **Restores are checked.** The app checks that the restore it applies is the one
  you asked for, in one read of its signed marker. A marker for another restore
  is set aside and its copy of the data deleted (#263). If an unfinished restore
  that was not expected stops the start, the recovery window can undo it after
  you confirm. Nothing is deleted, and the security log says "undone" only when
  the undo's own signed record is there (#273, #282).
- **Emergency stop first.** Pressing Stop ends every running thing before any
  save. Linked devices are told first, each in its own time, and the app says
  which ones it could not reach. No task can be leased again after a stop (#219,
  #247, #272).
- The app's windows load only the app's own pages, and open at most one web page
  a second in your browser (#228).
- **This PC only.** Every tool of a connected app counts as going online for
  "ask me first", unless you mark the app **This PC only** (#265, #271).
- The guard on destructive commands has a page. You can add your own "always ask"
  patterns. It cannot be turned off (#94, #110).
- A skill's website limits survive a restart, and an employee's package website
  limit survives company export and import (#96, #238).
- Reading and changing runs, tasks, companies and the rest checks the person's
  role and company, and every command asks who is signed in (#107, #109, #114,
  #251).
- Letting a company use the AI apps on this PC is the owner's decision, also
  for a company made from a template (#226).
- **Employees' shell.** Commands cannot start ssh or PuTTY programs or set git's
  ssh command. They get a home folder of their own, and their git does not see
  your global git config, credential helper or extra web headers. The deny list
  also reaches script hosts, interpreters and git aliases (#283, #285).
- Limits of the command guard are written down in the README: it checks names
  and settings, and commands still run as your Windows user (#285).
- **Hardening:** CLI chat answers count from the moment they start; the app says
  who can use the ChatGPT plan; undo records are signed so they cannot pass for
  another kind of signed record;
  the command guard knows more launchers and refuses fewer harmless commands;
  fences around other people's text also catch look-alike letters; Send checks
  again for a hold after messages are put back (#311, #318, #319, #337, #338,
  #339).

### For developers

- New shared sign-in code, `aai-oauth` (PKCE, a return address on 127.0.0.1)
  (#116).
- **Test profile build**, debug only, for trying the app beside an installed
  copy: Cargo feature `test-profile` and `AMERICANAI_TEST_PROFILE=<folder>`. A
  release build with the feature does not compile (#253, #266).
- RELEASE.md: the bundled web runtime adds about 295 MB to the installer (#234).
- New dependency `mermaid` 12.4.1 for diagrams (#196). `object` 0.41.1 (#74).
  `parking_lot` 0.13, `base64` 0.23 and `windows-sys` 0.101 (#294).
- Shared layout parts and design tokens (#75, #83).
- Run activity has employee pictures and links to the run (#82).
- The backup bit-flip test names exactly which changes cannot alter restored data
  (#244).

## v0.1.1 (2026-12-20)

Most of v0.1.1 connects work that v0.1.0 had as "backend
ready" to the app and to employee runs.

### Added

Marketplace
- Marketplace has its own icon in the left rail, with Skills, Apps and
  Agents tabs. Agents is still planned (#51).
- Skills tab: a Featured row, categories, a detail page, sources and the
  **AmericanAI Essentials** pack of 17 new original skills (#55, #56).
  Skill sources can be public GitHub repositories or a skill index. Every
  package is scanned and reviewed before approval. Only built-ins are marked
  Official.
- Apps tab: GitHub, Linear, Notion, Trello, Jira and Confluence, Stripe,
  Grafana and Playwright, connected as MCP servers with keys in the credential
  store, plus an honest test of their tools. Slack is listed, but OAuth is not
  supported yet. Telegram points to the phone link (#64, #65).

Work and review
- Review inbox: one ranked list of everything waiting on you, with fixed-rule
  risk ranking, file diffs and a refusal to approve an item that changed
  (#47).
- Cost preview before a task runs, and a live spent / cap meter (#48).
- Rewind a run's chat and files to step N, and continue from there (#49).
- Undo snapshots before employee file writes; the Undo screen restores real
  runs (#30).
- Run report attached to the task when a run ends (#34).
- Plan, then approve, then run, for large or risky tasks (#61).
- Owner event hooks: notify, start an automation or post a webhook when an
  app event happens (#43).
- Wake rules (timers, runs at the same time) and the quiet-run indicator
  (#44).
- Assistant inbox (staff proposals, clarifications) and "Save as skill" from
  a finished run (#36).
- Import review: fill in placeholders and accept looser permissions one at a
  time (#21).

Company and staffing
- Staffing: the right model per position. The boss sets up hires within your
  rules. New company wizard with a checked boss model (#33).
- Hiring from the Researcher and Reverse Engineer job profiles, with their
  tools registered (#37).
- External CLI agents: the Agent apps screen, launch gate and repository
  trust (#31). Employees staffed on an agent CLI now do their tasks through it
  (#53).
- Subscription usage windows, shown only as the vendor CLI reports them
  (#58).

Models and providers
- Connection test that says first whether it is billed, catalogue refresh
  and local server detection (#25).
- Model catalogue and provider dashboard screens. Local AI uses detection
  (#26).
- Local model capability probe: tool calls, JSON, speed and context (#42).
- Router fallback for employee runs, with switch-back (#23).

Phone and notifications
- Telegram phone link end to end: approvals and `/stop` from a paired phone
  (#40).
- Desktop notifications, quiet hours and the taskbar badge (#39).
- First-run Discord and update choices saved in the backend. Discord presence
  is connected (#22).

Repositories and CI
- Repository sync in the app: the Repositories screen, connecting a
  repository, sync settings, and an approval queue for held pushes and
  branch clean-up. Opened pull requests trigger the `pr.opened` owner hook
  (#60).
- CI watch in the app: fix tasks for newly failing CI, a fix-attempt cap
  (1 to 10) and the `ci.failed` owner hook (#62).
- AmericasM defaults: connecting `Vonsek/AmericasM` sets its sync settings
  (work branch and PR base `dev`, branch per change), and the AmericasM dev
  team template enables the AmericasM Expert skill for its named roles (#66).
- Overlap detection and expiring file leases for parallel tasks: a task that
  shares a file with running work waits (or warns, per company), with badges
  on the board (#68).

Setup and checkup
- Project setup, prerequisite checks and the missing-tool popup (#29).
- Checkup runs and applies its safe fixes (#38).

Research
- Ruflo study and candidates RF-01 to RF-08 (#14).
- User-demand feature gaps FG-01 to FG-15 (#18).

### Changed

- The budget gate is checked before every model call of an agent run (#15).
- Standing and per-run grants are checked for every tool call of a run (#16).
- "Allow for this run" and "Always allow" work on the approval card (#41).
- Scoped pauses now hold and park real work (#28).
- Token shaping: prompt-cache marks, cache token usage and a request shaper
  (#27).
- `cargo` and `git` output is filtered before it reaches the model (#45).
- The prompt-cache prefix stays stable, tool steps get a larger output cap,
  and Bedrock gets cache points (#46).
- Repository `AGENTS.md` and similar files reach runs as untrusted project
  notes (#32).
- Pre-approved installs run through the tool gatekeeper (#52).
- Budgets and Permissions show the current safety settings. Backend errors
  carry translation keys (#19).
- Large `aai-workforce` files split into modules, with no change in behaviour
  (#20).
- Dependabot opens update pull requests against `dev` (#17).

### Fixed

- Sidebar and menu links were underlined (#50).
- Three intermittent bridge test failures: an in-memory database lost on
  cancel, a reconcile race, and a repeat offer after a decline (#67).

### Security

- Destructive-command guard: recursive deletes, hard resets, force-pushes,
  dropped databases and similar always ask, and the files are saved first
  (#57).
- Loop breaker and re-delegation cap stop runaway runs (#24).
- Per-package network allowlists for skills, enforced in the tool layer
  (#54). One source of truth for a skill's network hosts (#59).
- Undo restore and run rewind are authorised through the security service by
  role and company; the paired phone is refused (#63).
- The phone link refuses approvals while the app is locked (#40).

## v0.1.0 (2026-12-18)

### Latest work

Written after commit `804c571` and merged in pull request #11. Before the
merge the whole workspace was tested together (3,431 tests, including a run
with short Windows temp paths), plus clippy, fmt and the front-end checks.
Where a crate was not re-checked, its row in [TASKLIST.md](TASKLIST.md) says so.

#### Added

Models and accounts
- 45 provider kinds (was 20), among them Amazon Bedrock (with AWS SigV4
  request signing), Azure AI Foundry, IBM watsonx, NVIDIA NIM, Cerebras,
  DeepInfra, Novita, SambaNova, SiliconFlow, Baidu Qianfan, Alibaba Model
  Studio, Tencent Hunyuan, Z.ai, Moonshot, MiniMax, Cloudflare Workers AI,
  Vercel AI Gateway, LiteLLM, Jan and GPT4All. Each has a profile that
  classifies its errors and reads its model list. The account screen offers
  all 45.
- Model catalogue (`aai-models`): discovered and manual models with
  capabilities, prices and access tier. Backend ready, not yet in the app
  (the catalogue screen is built but has no route; "Refresh" is not
  connected).
- Fallback chains with switch-back to the primary account when it recovers
  (`aai-router`, migration `0035`). Backend ready; the chain editor screen is
  not connected.
- Staffing (`aai-staffing`): model tiers, position requirements, eligibility
  and fallback-chain proposals for each position. Most staffing commands
  work; the "new company with a boss" wizard is built but not yet in the app.
- Vendor app sign-in (`aai-extagent`): runs the vendor's own coding CLI
  (Claude Code, Antigravity, GitHub Copilot CLI and others where the vendor
  allows it) in an employee's worktree. Backend ready, not yet in the app.
- Local AI: detection of more local runtimes (Jan, GPT4All and others).
  Backend ready; the Local AI screen does not use it yet.

Employees and work
- Job profiles (`aai-jobs`) such as Researcher and Reverse Engineer. The job
  list is in the app's commands; hiring from a profile is not connected yet.
- Reverse-engineering tools (`aai-retools`): read-only file identification,
  PE/ELF/Mach-O headers, strings, hexdump, entropy, diff and ZIP listing.
  Registered as employee tools.
- Research notebook (`aai-researchkit`), code navigation tools
  (`aai-codeindex`), repository sync (`aai-reposync`), CI watcher
  (`aai-ciwatch`), project rules and the missing-tool installer
  (`aai-projectkit`). Backend ready, not yet in the app.
- Token saving (`aai-context`): tool-output truncation, history compaction,
  tool-schema trimming and prompt-cache plans. Backend ready; agent runs do
  not use it yet.
- Budget caps per company and employee (`aai-budget`), standing approvals
  ("Allow always", `aai-security` grants), undo of an employee's file changes
  (`aai-undo`), the setup checkup (`aai-checkup`), company export and import
  (`aai-bundle`), run reports (`aai-runreport`) and the owner digest
  (`aai-digest`). Built into the app's core and commands, but there is no
  screen for them yet, and runs do not yet check budgets or grants, take undo
  snapshots or write run reports.
- Scoped pause of an employee, department or company (`aai-org`). The pause
  buttons on the company and employee screens record the pause; the
  background worker does not check it yet, so work is not held yet.
- AmericasM company template (`aai-org`). Applying its repository defaults
  and skill after creation is not connected yet.
- Ten more built-in skills (15 in total), including AmericasM Expert and
  token-frugal working. Skill proposals from reviewed work and a curator that
  marks unused skills stale (backend ready; "save a run as a skill" is not
  connected).
- Main assistant: proposals for approval and a reason for each delegation
  (backend ready; some screens not connected).
- Automation health: failure streaks, grouped errors and a cheap pre-check
  (backend ready).
- Telegram owner link (`aai-ownerlink`, off by default), desktop
  notifications (`aai-notify`) and Discord presence (`aai-presence`). Backend
  ready, not yet in the app.

Desktop app
- The app is available in eight languages: English, Polish, Swedish, German,
  Spanish, French, Ukrainian and Portuguese (Brazil). Pick one in Settings or
  on first run. The translations are machine-made and have not yet been
  reviewed by native speakers.
- Error messages from the backend carry stable codes and are shown in the
  chosen language.
- Screens now in the app: Main assistant, Automations, MCP servers, Skills,
  Reports, AI Resources, Backups, Onboarding, Search, and Settings → Updates.
- Auto-update from GitHub releases, checked against the update signing key.
  It starts working once the first release is published.

Tooling and tests
- CI workflow, tag-triggered release workflow, Dependabot and issue
  templates (`007e9f2`).
- `tools/check-deps.py` checks every crate's dependencies against its class
  (`007e9f2`).
- End-to-end test crate (`aai-e2e`) and property tests for code that reads
  untrusted input (`aai-proptests`).

#### Changed

- Screens and translation files load only when opened, so the app starts
  with a much smaller first download (about 2,444 kB to 678 kB of
  JavaScript).
- A model with a price of 0 is shown as "$0 / $0", never as "Free".
- **Test connection** says before it runs whether the test is billed:
  Billed (a 1-token chat request, sent only after you confirm), Not billed
  (local providers) or Unknown (cloud model-list and account-info checks). A
  public model list no longer counts as proof that a key works.
- Task search uses a search index (migration `0032`): a title edit on
  20,000 tasks went from 9.5 ms to 0.31 ms. The task list is still loaded in
  full.
- Many large source files were split into smaller ones.

#### Fixed

- Streaming replies no longer break when a character is split across two
  network chunks (`aai-gateway`).
- The router saved some times in the wrong unit (nanoseconds read as
  microseconds).
- A built-in skill was held for review at every start-up because the scanner
  mistook `| shell.run` for a pipe into a shell.
- A shell-policy file that could not be read was treated as empty; it is now
  an error.
- Webhook signatures with a leading `+` are refused (`aai-git`).

#### Security

- Git commands ignore risky repository settings: hooks, fsmonitor,
  submodules, signing programs and unsafe transport protocols (`aai-git`).
- Shell commands need approval when the project's own files could change
  what they run (for example a `.cargo/config` or `rust-toolchain` file)
  (`aai-tools`).
- The "never allow" list for standing approvals can no longer be bypassed
  with wildcards, moves or overwrites (`aai-security`).
- A vendor CLI run cannot plant configuration for the next run in
  git-ignored files (`aai-extagent`).
- Restoring a backup needs a signed restore marker, so another program
  cannot plant one (`aai-backup`).
- Importing a company resets its approval policy and tool permissions to the
  defaults instead of copying them (`aai-backup`, `aai-bundle`).
- Summaries of untrusted tool output stay fenced and are not sent as the
  owner's words (`aai-context`).
- Telegram pairing and unpairing need a signed-in person (`aai-ownerlink`;
  not tested yet).
- MCP results: the MIME type is cleaned and the whole body is defused at
  once, so a fence tag split across parts no longer gets through (`aai-mcp`).
- Budget, repository sync and project setup accept only a verified person,
  not a look-alike type.

### Earlier work (committed)

Each entry names the commit that added it.

#### Added

Foundation and storage
- Cargo workspace; `aai-core` with typed UUIDv7 ids, error type, event bus,
  risk levels and approval policy; `aai-storage` with SQLite (WAL), embedded
  migrations, durable event log and settings (`635c1bb`).
- `AppCore` composition root with a persisted emergency stop (`4ea838f`).
- Database indexes for a busy workforce, with a test that fails if 60 hot
  queries fall back to full scans (`6076b84`, migration `0031`).

Model gateway and routing (used by the desktop app)
- Provider-neutral chat API with streaming and tool calls; adapters for the
  OpenAI Chat Completions protocol, Anthropic Messages, Ollama and a
  deterministic mock; 20 provider kinds; several accounts per provider with
  keys in Windows Credential Manager; live model registry with user
  overrides; usage and cost recording; classified failures with account
  health and cooldowns (`4ea838f`). Contract tests against local HTTP
  servers (`4b3151b`).
- Per-account default model, or automatic (`52638d9`, migration `0011`).
- Model router: explainable candidate scoring, fallback, context fitting,
  measured per-model statistics, routing policies (`f38aa11`).

Engine only
- Agent runtime: persistent runs with step checkpoints, progress notes,
  handover reports written before a replacement model is chosen, model
  switching, idempotent tool execution records, crash recovery (`52638d9`,
  `e5239e8`).
- Task engine: state machine, dependency graph, evidence-gated completion,
  scheduler (`d3cea64`); board columns, atomic claims, milestones, roadmap,
  status history, time from status intervals, project pause, dependency
  override, links, saved views, search, period reports, timeline (`54c0609`).
- Memory: six-level scoped memory, keyword + vector search, dedupe,
  consolidation, context assembly within a token budget (`e257d0e`).
- Organisation (companies, departments, employees, templates, recruitment)
  and communication (channels, task discussion, inbox, notifications)
  (`828af7d`).
- Tool system: registry, permission and approval gatekeeper, audit, workspace
  path check, file, shell, HTTP and toolchain tools (`ac90cd5`).
- Git and GitHub: git CLI wrapper, worktrees, repository policy, GitHub REST
  provider, pull-request modes, issue watcher (`738a415`).
- Windows application testing through UI Automation (`54c0609`).
- Web research with safe fetching and citations (`e5239e8`).
- Workforce: router-backed model client, owner fallback order, dispatcher
  from task to run to review, organisation and tool adapters (`7582c89`,
  `3af7550`, `59ee383`, `e5239e8`); background `Worker` (`22741c5`).
- Multi-computer Bridge, automations, MCP client, skill packages (with five
  built-in skills), analytics, backup and restore, local users and roles, CEO
  planning engine, 30-tool employee toolkit (`22741c5`); toolkit wired into
  the workforce with per-company git worktrees (`9e6f0ee`).
- Employees learn from reviewed work: send-backs, verified acceptances and
  repeated failures become per-employee lessons that reach later runs on any
  model; the owner can delete lessons or turn learning off (`9f2fc77`,
  migration `0025`).
- Automations do real work: create, assign and start tasks, notify, post to a
  channel, with a loop guard, rate limit and emergency-stop check
  (`9f2fc77`).
- Employees can use owner-approved MCP tools and granted skills; approval is
  tied to the server's tool list and revoked when it changes (`f4c1875`,
  migration `0026`).
- Main assistant (`aai-assistant`): one conversation that delegates work to
  companies as real tasks or plans and reports back once (`80ac2a6`,
  migration `0030`).

Desktop app
- Tauri 2 + React shell: Home, AI Workspace (chat), AI Models, AI Accounts,
  Local AI, Analytics, Activity, Settings, command palette, themes,
  emergency stop in the title bar (`738a415`).
- Companies, org chart, employees, task list and board, agents and run
  transcripts, reviews, tool approvals, notifications bell, status bar
  counts (`ecd50ea`).
- Projects, CEO planning (objective to plan to approval to tasks) and audit
  log screens, with a banner when the audit trail fails its check
  (`d01b822`).
- Chat goes through the router and fails over to another account; startup
  recovery of interrupted work (`ecd50ea`).

Tools
- Always-on-top build progress window, `tools/progress-monitor` (`52638d9`).

#### Changed

- Desktop: number and date formatters are cached, and old chat messages are
  not re-rendered while a reply streams (`8dbf8d8`).
- A held tool call now pauses its run in a new "waiting for approval" state;
  the decision is fed back as that call's result and the run continues from
  there without repeating it (`d01b822`).
- A task shows as in progress only once its run has really started;
  failures return it and the worker backs off (`d01b822`).
- The provider's "retry after" time is carried through the router and used
  for waiting runs (`d01b822`).
- Waiting runs resume when an account recovers (`ecd50ea`).
- Mentions never break a post: people who may not read a channel are
  dropped with a reason and the post still goes through (`c70d426`).
- System task actions record where they came from (automation, worker,
  planner, run) and the timeline shows it (`c70d426`, migration `0027`).
- Notifications and timelines name people and reasons instead of ids and
  codes (`85b79a7`).
- Whole Rust workspace formatted with rustfmt defaults; 1,922 tests passed
  afterwards (`cb6d019`).
- Progress window no longer scans build output or linked folders, which had
  kept it from appearing (`7439948`).
- `.cargo/config.toml` turns off incremental builds, because per-agent target
  directories filled the disk (`ac90cd5`).

#### Security

- Moving a provider account to another server address now requires a new key,
  so a stored key is never sent to a server it was not made for (`5d195c9`).
- SECURITY.md documents the rules for the new crates (`a23f281`).
- Approvals can only be given by a real person; OS-backed key storage;
  precise redaction of credential-shaped text (`1ed16bc`).
- Approvals and reviews in the app are decided through `aai-security` by the
  owner session; employees and the system are refused; the emergency stop is
  audited (`ecd50ea`, `d01b822`).
- The audit trail never loses records under load and marks any gap (`85b79a7`).
- Company boundaries: other companies' employees cannot read, post to, be
  mentioned into or search a task discussion (`a11175d`).
- Only the assignee or responsible manager may change a task; results never
  drop reviewer evidence; deleting a company, task or employee cleans up its
  channels, notifications and memories (`a11175d`, `e75a0b5`).
- Untrusted tool output can no longer break out of its fence, whatever the
  spelling of the tag; Critical tools, untrusted MCP servers and MCP tools the
  owner marked for approval are always held for a person (`6669d05`).
- The MCP result and planner data fences are hardened the same way
  (`f1b1aaf`).
- Notification events carry ids only, never message text (`c70d426`).

#### Docs

- Architecture, security and contributing documents (`4b3151b`); agent
  runtime (`83660ed`); documentation set under `docs/` (`54c0609`).
- UI direction brief (`403609e`), with team map and Today panel ideas
  (`805cec2`).
- Owner's user guide under `docs/user-guide/`; outdated pages removed
  (`89e2639`).
- Research on five similar agent apps (`6e6b2c3`).
- Task list matched to commits; provider integration tracker (`50cdfe7`).
- README rewritten with diagrams, an honest status table and the safety
  model (`0601dd4`).
- One fact sheet per provider for 45 providers, aggregators and local
  runtimes, plus a safe local-detection design (`8959c97`).
- Map of the new crates (`NEW_CRATES.md`) and research on the seven products
  the owner requires (`MUST_SUPPORT.md`) (`977ba31`).
- Provider tracker says which subscriptions may be used, and how (`9250020`).
- Integration plan for wiring the new crates and screens (`07f64ad`).
- Provider updates: Mistral plan API allowance, end of Gemini CLI Google
  sign-in, DeepSeek URL; README says subscription sign-in happens only in the
  vendor's own app, where allowed (`a1380b8`).
- Plain-language owner's guide under `docs/user/` with "available now" and
  "coming soon" labels (`804c571`).
- Token-saving research per provider (`docs/integrations/TOKEN_SAVING.md`,
  `2fa22b5`) and an audit of where AmericanAI's own prompts spend tokens
  (`docs/development/TOKEN_AUDIT.md`, `60287a0`).
- Must-support research: more vendor sign-in apps and free-key options
  (`139dae5`).
- Translation guide, glossary and error-code list under `docs/i18n/`, and
  the Discord presence page (being committed now).
