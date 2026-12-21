# Approvals, the emergency stop and budgets

[Back to Getting started](GETTING_STARTED.md)

You stay in charge. These rules are enforced by the app itself, not by the
AI. An AI cannot talk its way past them.

## Approvals

**Available now.**

An employee asks you before doing something risky, or something above what
it may decide alone. The work pauses with **Waiting for your approval**. The
request appears on **Work > Reviews**. Home and the notification bell show it
too.

Each request shows:

- who is asking, and for which task;
- the risk level;
- whether it only reads, changes files or data, or reaches outside your
  computer;
- **Exactly what will run**, and in which folder.

You choose:

- **Allow once**: it runs once, exactly as shown. The next time, it asks
  again.
- **Allow for this run**, **Allow for 24 hours** or **Always allow**: it runs
  now, and exactly the same action may run again without asking until the work
  ends, for 24 hours, or for 30 days. The end time is shown. Deletions and the
  most dangerous actions never get these choices.
- **Deny**: it does not run. You can give a reason. The employee is told.

Keyboard: **J** and **K** move between requests, **A** allows once, **D**
denies.

Good to know:

- The most dangerous actions always need you, whatever the company's
  settings say.
- Only you can approve. Employees and the system cannot.
- Every decision is recorded in **Insight > Audit Log**, which can check
  itself for tampering.
- Sending code to GitHub and opening pull requests are treated as high risk.
  They wait for you unless you set the company to allow them within limits.

Coming soon:

- **Approving from your phone** through Telegram. See
  [Telegram and Discord](telegram-and-discord.md).

## What each employee may do without asking

**Available now.** Open **What AI may do** and choose an employee. For files,
programs, the internet, messages, git, money and notes you see what they do
alone, what they ask you about and what they may never do, with the reason.

- The answers come from the same check that decides the real actions.
- **Change** gives an ability or takes it back. Taking back counts at once,
  also for work under way. Giving counts from the next piece of work.
- **When employees ask you** sets, for the whole company, how much is asked.
- **When (name) asks you** gives one employee a stricter rule than the
  company. It can never be looser. Some jobs, such as DevOps Engineer, come
  with such a rule.
- Below the list are the actions you allowed one by one, with their end time
  and a button to take each back.
- **Save as a file** writes the list for all employees of the company.
- Only you can change this. No employee can give itself or anyone else more.

Good to know:

- A permission for 24 hours ends at once if the computer's clock is set back
  while the app runs, or if the clock shows an earlier time than before when
  the app starts. If the clock was set back while the app was closed and still
  shows a later time than the app last saw, this cannot be noticed.
- Some tasks are stricter than the list: automations refuse whatever would
  ask, except that what can wipe work waits for you, and a task can need an approved plan first.
- An employee who works through an outside program such as Claude Code is
  different. AmericanAI decides whether the program may start and can stop it,
  but cannot control or list each step the program takes. Its working folder
  does not lock it in.

## The emergency stop

**Available now.**

The **Stop** button in the title bar halts AI activity at once. Shortcut:
**Ctrl+Shift+E**.

While it is on:

- no new requests go to any AI provider;
- chat replies that were being written are halted;
- employees pause after the step they are on;
- the title bar shows **Stopped**, and a red banner shows on every screen.

It stays on after a restart, until you release it. It also works from the
lock screen.

To release it, choose **Release** in the title bar (or **Release stop** in the
banner), then confirm. Halted chat replies do not restart by themselves.
Paused tasks continue when you choose **Continue work** on the task.

Good to know:

- A request that already reached a provider is cancelled on your side, but
  the provider may still bill you for it.
- Making the stop reach automations is still being finished.

## Budgets

### Monthly limit per AI account

**Available now.**

Each AI account can have a monthly limit in US dollars. Set it when you add
or edit the account in the Agents tab (**Monthly limit (USD)**). Once this
month's recorded cost reaches it, the app stops using that account and moves
to another one, if you have one.

Good to know:

- The app counts the cost of requests it recorded, using the provider's
  published prices. Your provider's own bill is the final word.
- Some models have no known price. Their cost cannot be counted, so a limit
  cannot catch them. Check your provider's dashboard as well.
- Set a spending cap on the provider's own website too. That is the only cap
  the provider itself enforces.
- A "Sign in with your account" connection (coming soon) has no dollar limit
  here. Your subscription's own limits apply.

### Company monthly budget

**Available now, but it does not stop work.**

Open a company and choose to edit it. **Monthly budget (USD)** sets a budget.
The app compares this month's spending with it. It is not a cap: no request
is refused or stopped when the budget is used up.

### Spending caps that stop work

**Coming soon.** Built and tested, not connected yet:

- caps per company and per employee;
- daily or monthly;
- in dollars or in amounts of text (tokens);
- checked before every AI request;
- work running without you stops before it goes over a cap;
- your own chat is only warned, never blocked;
- when a price is unknown, work running without you is held under a dollar
  cap, unless you allow it for that company;
- a cap cannot be set below what was already spent.

Answers an employee writes in the chat through your own Claude sign-in do
**not** add to these caps, also not to a cap on tokens: they use your Claude
plan, which has its own limits. What Claude Code reports using is kept with
each answer, apart from what you were billed. A cap that is already reached
still stops such answers.

## Also see

- [Approvals and safety](../user-guide/approvals-and-safety.md) in the
  existing guide, including the app lock.
