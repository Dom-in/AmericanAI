# AmericanAI user guide

AmericanAI is a Windows desktop app where you own and run companies staffed by
AI employees. You connect your own AI accounts and local models, create a
company, give it tasks, and decide what gets approved and what counts as done.

This guide is for the owner: the person using the app. New here? Start with the
shorter [Getting started for new users](../user/GETTING_STARTED.md).

## The main ideas

**Accounts and models.** AmericanAI does not come with AI built in. It uses the
accounts you connect on **AI accounts** (a sign-in with your own plan, a provider
API key, a model server on this computer, or a custom endpoint) and the models those accounts report on
**AI Models**.

**Companies.** A company has its own people, tasks and approval policy. You can
start one from a template, which hires a whole staffed organisation in one step,
or start blank and hire people yourself.

**Employees.** An employee is a persistent AI worker with a name, a job title, a
manager, skills, tools and a rule for when they ask you (**Asks you**). The
employee stays the same when the model behind it changes: AmericanAI keeps the
work, and a model is a replaceable worker.

**Tasks.** A task says what needs doing and how you will know it is done
(acceptance criteria). You assign it to an employee and choose **Start work**.
One employee working on one task is called a **run**.

**Checking work.** When an employee hands in a task that has acceptance criteria, it
waits on the **Approvals** page until you check each criterion. You complete it or send it
back with feedback. Employees learn lessons from
these decisions, and from work that failed or got stuck.

**Approvals.** When an employee wants to do something its company's policy does
not let it do alone, the exact action is held on the same **Approvals** page.
Nothing runs until you allow it.

**Emergency stop.** The **Stop** button in the title bar (Ctrl+Shift+E) halts all
AI activity at once: no model requests, no tools. It stays on, even after a
restart, until you release it.

## Finding your way

The menu on the left shows the main screens. **More** lists all the others in groups:
Chat, Home, Company, Work, Your AI, Marketplace, Insight and Settings. **Repositories**,
**Development** and **Testing** are listed once you connect GitHub or a repository. Press **Ctrl+K** to search for any screen
or command. Type a question there, such as *how do I hire someone*, for a short answer that
opens the right screen. The bell in the title bar shows notifications (completed tasks,
blocked or failed work, approval requests). The status bar at the bottom shows
how many employees are working and how many items are waiting for you.

Windows notifications play a sound when someone needs you or something failed. **Settings >
Alerts and phone** turns the sound off and sends a test notification. Quiet hours are always
silent.

**Home** lists what needs you first (approvals, work that could not continue,
work interrupted when the app closed), then what is in progress.

## Pages in this guide

| Page | What it covers |
|---|---|
| [Getting started](getting-started.md) | First run, from an account to a reviewed task |
| [Accounts and models](accounts-and-models.md) | Accounts, local models, preferred model, fallback, limits |
| [Companies and employees](companies-and-employees.md) | Templates, org chart, hiring, channels, tools and grants |
| [Tasks and reviews](tasks-and-reviews.md) | Task list, board, statuses, criteria, review, lessons |
| [Approvals and safety](approvals-and-safety.md) | Approvals, emergency stop, audit log, app lock |
| [Planning](planning.md) | Asking the CEO for a plan |
| [Backups](backups.md) | Backing up, copying and restoring |
| [Automations](automations.md) | Scheduled and event-driven work |
| [Knowledge Base](knowledge-base.md) | Documents for your employees, and who may read them |
| [Extensions](extensions.md) | MCP servers and skills |
| [Voice](../user/voice.md) | Speaking, voice messages, answers read aloud |
| [Telegram and Discord](../user/telegram-and-discord.md) | Writing to your team from your phone or from Discord |
| [Bridge Network](../user/bridge-network.md) | Using a second PC of yours |
| [Working on a GitHub repository](../user/repositories.md) | From connecting GitHub to a pull request |
| [Spending limits](../user/safety-and-budgets.md#spending-limits) | What they stop and what they do not |
| [Troubleshooting](troubleshooting.md) | Common messages and what to do |
