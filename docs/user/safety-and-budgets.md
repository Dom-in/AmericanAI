# Approvals, the emergency stop and spending limits

[Back to Getting started](GETTING_STARTED.md)

You stay in charge. These rules are enforced by the app itself, not by the AI. An AI
cannot talk its way past them.

## Approvals

An employee asks you before doing something risky. The work waits, and the request
appears in the chat and under **Approvals**. It shows who is asking, for which task, how
risky it is, and exactly what will run.

You choose:

- **Allow once**: it runs once, exactly as shown.
- **Allow for this run** or **Always allow**: offered only where that is possible. You find
  these permissions under **What AI may do** and can take them back there.
- **Deny**: it does not run. You can give a reason, and the employee is told.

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
