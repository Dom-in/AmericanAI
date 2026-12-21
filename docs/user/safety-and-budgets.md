# Approvals, the emergency stop and spending limits

[Back to Getting started](GETTING_STARTED.md)

You stay in charge. These rules are enforced by the app itself, not by the AI. An AI
cannot talk its way past them.

## Approvals

An employee asks you before doing something risky. The work waits, and the request
appears in the chat and under **Approvals**. It shows who is asking, for which task, how
risky it is, and exactly what will run.

You choose:

- **Allow once**: it runs once, exactly as shown. The next time, it asks
  again.
- **Allow for this run**, **Allow for 24 hours** or **Always allow**: it runs
  now, and exactly the same action may run again without asking until the work
  ends, for 24 hours, or for 30 days. The end time is shown. Deletions and the
  most dangerous actions never get these choices.
- **Deny**: it does not run. You can give a reason. The employee is told.

Good to know:

- The most dangerous actions always need a yes for that one time, whatever you allowed
  before. Some are never allowed, such as wiping a disk.
- Only people can approve. Employees and the app itself cannot.
- Keys: **J** and **K** move, **Alt+A** allows once, **D** denies.
- A request of someone who was retired or suspended can only be denied.
- Every decision is in the **Security log**, which can check itself for changes.
- You can also decide [from your phone](telegram-and-discord.md).

## When a secret would leave

If a tool call would send out a key or password that the app recognises, it is held, even if
you allowed everything before. The card says who wants to send it and where to, never the
secret itself. Choose **Deny** if you did not expect it, or **Send once**.

This helps against mistakes. It does not see what a started program sends, what an app such
as Claude Code does with its own tools, the text sent to your AI service, or a secret that is
hidden cleverly.

## What each employee may do without asking

Open **What AI may do** and choose an employee. For files,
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

The red **Stop** button at the top halts all AI work at once. The keys are
**Ctrl+Shift+E**.

While it is on:

- no new requests go to any AI, and running ones are dropped;
- chat answers, plans and automations stop, and employees pause;
- nothing can be approved;
- a linked PC is cut off, and the microphone closes.

It stays on, also after a restart, until you release it. Paused tasks go on when you choose
**Continue work** on the task.

An AI service may still charge for a request that was cut off.

You can also pause one employee, a department or a company. Then no new work starts there, and
work already under way is left as it is.

## Spending limits

Open **More > Spending limits** and choose **Add a limit**: for a company or one employee, per
day or month, in dollars or in tokens (amounts of text).

- The app checks the limit before each request. Work that would go over it waits.
- You get a warning at 70% and at 85% of a money limit.
- Only you can raise a limit.
- When a price is not known, work under a money limit waits for you, unless you allow use
  without a known price for that company.

What limits do not do:

- **Prices are estimates.** The bill of your AI service is the final word. Set a limit on its
  website too.
- **Claude Code and other AI apps on this PC** never report a cost we can count on. Under a
  money limit their work and chat answers wait for you, unless you allowed use without a known
  price. Under a token limit they do not start.
- **Your ChatGPT plan** is not used under a token limit.
- **Model chat** is your own and is not held back by a company's limits.

Two other amounts are easy to confuse with a limit:

- **Monthly limit** of an AI account, under **AI accounts**: once this month's recorded cost
  reaches it, the app stops using that account.
- **Monthly budget** of a company: only a number to compare with. It stops nothing.

## Also see

- [Approvals and safety](../user-guide/approvals-and-safety.md): more detail, and the app lock.
- [What the command guard does not stop](../../README.md#what-the-command-guard-does-not-stop).
