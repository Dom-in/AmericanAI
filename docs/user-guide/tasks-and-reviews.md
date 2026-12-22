# Tasks and reviews

A task says what needs doing and how you will know it is done. You assign it to
an employee, start work, and check the result.

## Create a task

1. Open **More > Tasks** (pick the company with the company picker) and choose
   **New task**.
2. Fill in:

   | Field | What it means |
   |---|---|
   | Title | What needs doing |
   | Description | Everything the employee needs to know. This is what they are given |
   | Priority | Critical, High, Normal or Low |
   | Kind of work | The category of the task |
   | Due | Optional deadline |
   | Assign to | An employee, or "Nobody yet" |
   | Milestone | The project milestone this task counts towards (optional) |
   | Acceptance criteria | What must be true for the task to count as done |
   | Skills needed | Separated by commas; used to suggest who should take it |
   | Depends on | Tasks that must be completed before this one |

3. Save. The task opens on its own page.

**Write good acceptance criteria.** Each criterion needs passing evidence, or your
sign-off in review, before the task can be completed. Without criteria, the task
can be completed on the employee's word alone.

## Assign and start

- On the task page, pick someone under **Assigned to**, then choose **Start work**.
  The button is disabled until the task has an assignee.
- On the task list, **Suggested assignments** proposes an employee for unassigned
  tasks, with how much of the needed skills they cover and their workload.
  Choose **Assign** or **Assign and start**.
- **Stop** pauses the run after the step it is on ("Stopping after this step").
  **Continue work** resumes it.

## The task list and the board

**Tasks** is a sortable list. Filter by **Open tasks** or **All tasks**, by status,
priority and assignee, or search by text.

**Task Board** (or **Board view** on Tasks) shows tasks as cards in columns:
Backlog, Planned, Ready, Assigned, In Progress, Researching, Developing, Testing,
Reviewing, Blocked, Waiting, Paused, Completed, Failed and Cancelled.

- Drag a card to another column, or use the card's **Move…** menu.
- A move the app refuses stays put and shows the reason.
- Moving a task an employee is working on asks first (**Stop the work in
  progress?**). What has been done so far is kept.

## Task statuses

| Status | Meaning |
|---|---|
| Backlog, Planned | Not ready to be worked on yet |
| Ready | Can be picked up; nothing it depends on is open |
| Assigned | Has an employee, not started |
| In progress | Being worked on |
| Waiting | Waiting on something, such as a task it depends on |
| Blocked | Cannot continue without a decision or a fix |
| Testing, Reviewing | Being checked, or handed in and waiting for your review |
| Paused | Stopped between steps; can be continued |
| Completed, Failed, Cancelled | Finished |

The task page also shows **Dependencies** (**Waits for**, **Needed by**), the
**Runs**, **Tool calls** and a **Timeline** of everything that happened. If the
last attempt to work failed, a box says why; choose **Dismiss** once handled.

## Review finished work

When an employee hands in a task that has acceptance criteria, it stops on
**More > Approvals** under **Work to review** until you have checked each one.

1. Read the employee's summary. **Read the full run** opens the transcript.
2. For each criterion, the card says either "Already has passing evidence",
   "No evidence recorded" or that the evidence says it is not met. Tick a
   criterion only after you have checked it yourself.
3. Choose one:
   - **Mark verified and complete** (or **Accept and complete** when the task has
     no criteria). It is enabled once every criterion is ticked.
   - **Send back**: write **What needs to change**. Keep **Start work again
     straight away** on to have the employee work on it again immediately.

## See the tests

**More > Testing** lists every test run of a company, newest first: the command,
who ran it, the project and task, how it ended and when. Filter by project or
result, and open a run to read what it printed (secrets removed).

- **Where results come from.** The app starts the test command itself and records
  its exit code. Employees have no way to write a result. "Passed" needs exit code
  0 from the test tool itself; a script that ends without an error is shown as
  **Unclear**, and a command that ran nothing as **No tests ran**.
- **Out of date** means files in the task's folder changed after the run.
  Committing the same files does not count as a change. Files git ignores, such as
  build output, are not compared.
- **Run tests** runs a test command you approved for a repository, in its own
  folder or a task's. **Run again** on a run opens the same choice.
- **As proof.** A task's page and its card on Approvals show its recorded runs. Open
  one that passed and choose **Use as proof** for a criterion. A run never proves
  anything by itself, because the employee may have changed the tests too.
- **Not listed:** tests an employee runs inside another app, such as Claude Code.
  That app does not report exit codes to this one.

## Own this result

**More > Results** gives one employee a result to reach instead of a list of
tasks. You write the result, how you will know it is done, the deadline and the
spending limit. Saving starts nothing: work and spending begin when you choose
**Start**.

- **Done** means every line of proof has passing evidence. The card shows how
  many are proven out of the total.
- **Spending limit** covers the job's task and all its subtasks. Each step is
  checked before the model is called, and work stops when the next step could
  pass the limit. Nothing is set aside for steps already under way, so every
  employee working on the job at that moment can add the cost of one call over
  the limit. Leave a small margin when the amount matters. The company's own
  budget applies as well. Follow-up work an employee only suggests is not part
  of the job.
- **Not counted in the limit:** models without a known price (refused unless the
  owner allows them in Budgets; then they count as nothing, so the limit does
  not hold them), failed calls a provider still charges for, and paid web
  search.
- **Ask me first** holds the kinds of action you tick until you answer on
  **Approvals**, even when the company's policy would allow them. A job never gives
  an employee a new permission. What each kind covers:
  - "goes online" covers web search, reading web pages, every connected app
    (MCP server), also one that runs on this PC, and everything under "sends or
    publishes something". A connected app is left out only when you switch on
    **This PC only** for it in its server panel;
  - "sends or publishes something" covers pushing code, opening a pull request,
    and tools whose name says send, post, publish, release or deploy;
  - "runs programs" covers every command, also one that installs, deletes or
    publishes something, and connected apps that run on this PC. Tick it to be
    asked about those. The usual approval rules apply either way;
  - a connected app's tool whose name says delete, remove, add or install also
    counts as that kind, and still as going online unless the app is marked
    **This PC only**;
  - the company's own records (results, notes, messages between employees and
    plans) never ask.
- **Check-ins** are read from the records and call no model. A passed deadline
  is reported; it does not stop the work.
- Only the owner can raise the limit or take something off "ask me first".
- An employee who works through a vendor's own app cannot own a result, because
  that app's cost cannot be held to a limit.

## Lessons

Employees learn from their work. A short lesson is kept, and given to the same
employee's later tasks, when:

- you send work back with feedback;
- you accept work with every criterion checked;
- you correct finished work in the chat and press **Remember this as a lesson?**
  at your message. You see the words first and can change them; without that
  press nothing is learned from the chat;
- work goes wrong. AmericanAI looks at what was recorded (steps used, tool
  errors, answers cut off, a refused request) and picks the likely reason by
  fixed rules. No AI model is asked, so this costs nothing.

Employees who work through a coding app (such as Claude Code) get their
lessons too, together with their job title and what they are responsible for.

**More > What your team has learned** shows every lesson, the task it came
from and whether it helped. AmericanAI compares similar tasks of that employee
before and after the lesson. With too few of them it says "Not enough data
yet". A lesson that clearly helped stays. One that did not help is no longer
used. You can:

- **Keep** a lesson, so AmericanAI does not put it away;
- **Change** its words;
- **Forget** it;
- **Undo** your last decision, or use a lesson again that was put away;
- **Pass on** a lesson that is kept to colleagues with the same job title or work
  in the same project. Nobody gets it before you choose them, and each of them
  tries it on their own work.

When the same work was finished three times (the same words in the title,
numbers and names of
months left out), AmericanAI drafts a skill from the latest run and shows it
under **For you to do**. You read it and approve or reject it on the **Skills**
page; nobody can use it before that.

**For you to do** also lists things only you can change, such as choosing another AI
model. AmericanAI never changes a model, a permission, a budget or an account
because of a lesson. **What went wrong** lists the latest failed work with the
likely reason, or says that the reason is not known.

**Who does what best** puts employees, and AI models, side by side for the same
kind of work: how many finished tasks had no problems. Someone is named only
when each has done at least 10 such tasks and the difference is clear; before
that it says "Not enough data yet". Tasks of the kind "Other" are left out,
because they cannot be compared. Who gets the work stays your choice.
Under each name you also see what a usual task took: time (without waiting and
review), tokens and cost. A figure that was not recorded for every task is "not
known"; work through a coding app never has a known cost. These figures do not
decide who is named.

The **Kind of work** of a new task is suggested by fixed rules from the words of
its title or, when the title says nothing, from the job title of the person it is
assigned to. You see it in the task form and can choose another kind there, or
later with **Edit**. Tasks made in other ways get theirs from the title only.

On an employee's profile, the **Lessons** panel shows:

- the acceptance rate and number of send-backs;
- each lesson, with a delete button. Deleting removes the lesson and its history
  for good; the review it came from stays in the task history;
- the **Learn from reviews** switch. With it off, nothing new is learned from
  reviews or failures and lessons are not given to runs. Existing lessons are
  kept.

## When a coding app reaches its usage limit

An employee who works through a coding app on your subscription (such as Claude
Code or Codex) can reach that app's usage limit in the middle of a task. On the
employee's page, under their coding app, **When the limit is reached** sets what
happens next:

- **Wait for the reset** (the default). The task waits and goes on by itself at
  the reset time the app reported.
- **Hand the task to a backup until the reset.** You choose the backups and their
  order (add, remove, move up and down). The first one that can work carries on
  in the same folder, with the files as they are, the same task, role, lessons
  and knowledge. It is told that the previous run stopped at its usage limit.

A backup is either **another company's coding app** (for example Codex when the
employee works through Claude Code), or **an AI model the app runs itself**: one
on an API key, or one on this computer. Each backup says what it costs: a coding
app uses its own plan and limits, an API key costs money for every message, and
only a model on this computer is free. AmericanAI shows only the reset time the
app reported, or that it is not known; it never guesses how much is left.

Never a backup: **another account or login of the same app**, or of the same
company. Moving work to your second Claude account when the first one is used
up would get around the limit the vendor sets for each account, so AmericanAI
refuses it when you save the list and again before every handover. For the same
reason the list holds at most one app per company, and an app whose company
AmericanAI cannot tell for sure (one started through another program such as
`npx`, `node`, `cmd` or `wsl`, a renamed copy, or your own program) is never a
backup.

A backup is skipped while it, or any other app of its company, reports a limit
of its own, while it is switched off, when it can only open a window for you to
type in, or when it does not change files without asking someone. The list says
why. A model that carries on reads and changes files only in the task's own
folder, never elsewhere in the company's folder. Budgets, pauses, the
emergency stop and approvals apply to a backup as to anyone: the emergency
stop hands nothing over. The task's page says who works now and why, for
example "Codex carries on until Claude Code's limit resets at 14:00", and the
task's history and the audit log record the handover. After the reset the next
run goes back to the employee's own app; a backup's run is never cut off.

Only the owner or an admin can change this setting. A coding app that runs on
your own sign-in is yours alone to choose as a backup: an admin can choose
models only.

## Projects

**More > Projects** groups tasks under objectives, with milestones. Progress is
counted from the tasks themselves. You can also have the CEO draft a project:
see [Planning](planning.md).
