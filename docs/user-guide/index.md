# AmericanAI user guide

AmericanAI is a Windows desktop app where you own and run companies staffed by
AI employees. You connect your own AI accounts and local models, create a
company, give it tasks, and decide what gets approved and what counts as done.

This guide is for the owner: the person using the app. It describes the app
as it is in the code today. Where a screen still says "Planned", the guide says
"Coming soon" and nothing more.

## The main ideas

**Accounts and models.** AmericanAI does not come with AI built in. It uses the
accounts you connect on **AI Accounts** (a provider API key, a model server on
this computer, or a custom endpoint) and the models those accounts report on
**AI Models**.

**Companies.** A company has its own people, tasks and approval policy. You can
start one from a template, which hires a whole staffed organisation in one step,
or start blank and hire people yourself.

**Employees.** An employee is a persistent AI worker with a name, a job title, a
manager, skills, tools and a level of authority ("May decide alone"). The
employee stays the same when the model behind it changes: AmericanAI keeps the
work, and a model is a replaceable worker.

**Tasks.** A task says what needs doing and how you will know it is done
(acceptance criteria). You assign it to an employee and choose **Start work**.
One employee working on one task is called a **run**.

**Reviews.** When an employee hands in a task that has acceptance criteria, it
waits on **Reviews** until you check each criterion. You complete it or send it
back with feedback. Employees learn lessons from these decisions.

**Approvals.** When an employee wants to do something its company's policy does
not let it do alone, the exact action is held on **Reviews**. Nothing runs until
you choose **Allow once** or **Deny**.

**Emergency stop.** The **Stop** button in the title bar (Ctrl+Shift+E) halts all
AI activity at once: no model requests, no tools. It stays on, even after a
restart, until you release it.

## Finding your way

The rail on the left groups the screens: Home, Company, Work, Chat, AI Resources,
Build, Knowledge, Marketplace, Insight and Settings. Press **Ctrl+K** to search for any screen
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
| [Companies and employees](companies-and-employees.md) | Templates, org chart, hiring, tools and grants |
| [Tasks and reviews](tasks-and-reviews.md) | Task list, board, statuses, criteria, review, lessons |
| [Approvals and safety](approvals-and-safety.md) | Approvals, emergency stop, audit log, app lock |
| [Planning](planning.md) | Asking the CEO for a plan |
| [Backups](backups.md) | Backing up, copying and restoring |
| [Automations](automations.md) | Scheduled and event-driven work |
| [Knowledge Base](knowledge-base.md) | Documents for your employees, and who may read them |
| [Extensions](extensions.md) | MCP servers and skills |
| [Troubleshooting](troubleshooting.md) | Common messages and what to do |

## Coming soon

These screens appear in the navigation marked as planned and do nothing yet:
Communication, Bridge Network, Development, Testing and the
Marketplace **Agents** tab. The Marketplace **Skills** and **Apps**
tabs work; the root [README](../../README.md#marketplace) describes them.
