# Automations

Automations are work that starts on a schedule, on an event, or when you choose
**Run now**. Open **More > Automations**. There are three ways to make one: from a
ready-made starter, from a sentence with a schedule, or from an event on GitHub.

Automations act as the system, never as you. Risky steps wait for your decision,
and the emergency stop halts them: while it is engaged, no automation runs or
takes its next step.

Work that an automation started is stricter than work you start. Its tools are
refused unless a lasting permission covers the exact call, even for reading a file.
Try an automation with **Run now** before you rely on it.

## Create one from a starter

1. Choose **New from a starter**.
2. Read the list. Each starter says what it does and what starts it. Choose
   **Use**. A starter showing **Not available** cannot be used in this version.
3. Pick a **Company** if asked. Starters that create tasks or messages belong to a
   company.
4. Choose **Create, switched off**. Nothing happens until you switch it on.

Starters include:

| Starter | What it does |
|---|---|
| Morning industry research | Every weekday morning an employee researches industry news and sends you a summary, or ends silently if there is nothing new |
| Evening project report | Every evening a status report across active projects is sent to you |
| New GitHub issue: create task and assign | Creates a task for a new issue and assigns an employee |
| Pull request opened: request code review | Asks an employee for a code review |
| Build failed: notify development manager | Tells the development manager, with the branch and a log link |
| Computer reconnected: resume eligible tasks | Resumes tasks waiting for a paired computer |
| Model became available: retry queued work | Retries work that was queued for lack of a model |
| Project completed: prepare release report | Prepares a release report and, after you approve it, sends it to you |

Which of these show **Use** depends on what this version can run; trust the
dialog.

## Describe a schedule in one sentence

1. Choose **New automation**, then **On a schedule**.
2. Write what should happen and when, for example "Every Monday at 9, summarise
   open pull requests". The sentence is read on this computer, without AI.
3. Check the next times, the cost and what the employee may use. Then choose
   **Confirm and switch on**, or save it switched off.

**More choices** in the last step holds the two options below. For an automation
you already have, open the three dots in its row and choose **Checks and AI
model**.

## Work only when something changed

Under **Do the work**, instead of **Every time**, choose what to watch. At each
scheduled time the app looks first, without using AI. Only when something changed
does the employee get the task, together with what changed.

| Watch | What counts as a change |
|---|---|
| A web page | Its text is different. The employee gets the new and the removed lines |
| A feed (RSS or Atom) | An entry that was not there before. An entry that disappears does not count |
| A file in the company's work folder | Its text is different; for other files, its size or time |
| A folder in the company's work folder | A file was added, removed or changed, in subfolders too |
| A connected repository | New commits on the main branch |

Good to know:

- The app looks for the first time when you save. What is there at that moment
  counts as already seen. If that look does not work, nothing is saved and you see
  why.
- The history shows **Checked, nothing new** with the time, so you can see that it
  looked. A look that did not work shows as **Failed** with the reason, never as
  nothing new. It is tried again at the next scheduled time, but not sooner than
  the time shown in the row; after several failures in a row that takes up to four
  hours. A change in the meantime is not lost.
- The app looks with the employee's own permissions: **Fetch web pages** for pages and
  feeds, **Read workspace files** for files and folders, **Use git** for repositories. What the employee
  may not read, or would have to ask you for, is a failed check.
- Addresses inside your own network stay blocked, as for employees, and so do pages
  behind a sign-in.
- Only the first 60,000 characters of a page are compared. A page that shows the
  current time, a counter or changing ads looks changed every time.
- What the employee saves in a watched folder counts as a change too. Watch a
  folder the employee does not write to.
- **Run now** always starts the work, without looking.
- The app keeps the last thing it saw on this computer, without anything that looks
  like a password or key, to compare with it next time.

## Choose an AI model for one automation

**AI model** is **The employee's usual model** unless you pick one of your
connected models. Your choice applies only to the tasks this automation creates.

If the chosen model cannot be used, for example because its account was removed or
signed out:

- The row says why, and the app tells you once.
- Another of the employee's models takes over, in the employee's usual backup order,
  but only if it is known to cost no more than the one you chose.
- If there is none, the task waits. It goes on when the model works again or when you
  choose another one.

Company budgets and account limits apply as always. If you delete the automation,
tasks it already created use the employee's usual model.

## Start one from GitHub

An automation can start when a new issue is opened, a label is added, or someone
writes a review comment on a pull request. Connect the repository on the
**Repositories** screen first.

1. Choose **From GitHub**.
2. Pick the repository and what should start the automation.
3. Under **Who may start it**, enter the GitHub user names you trust. Everyone
   else is ignored. For a label, what counts is who adds it.
4. Pick what happens: create a task, notify you, or start another automation of
   the same company. If you choose an employee for the task, the work can start by
   itself and cost money, within your limits.
5. Choose **Create, switched off**, then switch it on in the list.

Good to know:

- The app looks at GitHub about every three minutes while it is open. It only
  reads there, and nothing on your computer is opened to the internet.
- The first check only remembers where to start. Older issues do not start
  anything.
- It starts at most 6 times an hour unless you change that, and 48 times a day.
  Further events wait for up to a day, then they are skipped.
- Text from GitHub is passed on as information, not as instructions. Still, only
  list people you trust.
- **Latest from GitHub** in the row shows what started, what waits and what was
  ignored.
- To change the people or the repository, delete the automation and create it
  again.

## Switch on, run and watch

Each automation in the list shows its company, what triggers it, the next run
time, how often it ran and when it last ran. Problems are shown in the row, for
example a step that cannot run in this version.

1. Use the switch to turn it on or off.
2. Choose **Run now** to start a run immediately (it must be switched on first).
3. Choose the history icon (**Show its runs**) to see past runs. Open a run to see
   its status, when it started and finished, any **Problem**, and each step.
4. To stop a run that has not finished, open it and choose **Cancel run**. It
   stops before its next step. Tasks, messages or notifications it already created
   stay.

## Steps waiting for you

Some steps need a decision, for example "Send the release report?". They appear
under **Waiting for you** at the top of the Automations screen.

- Add an optional note, then choose **Approve** (the run continues) or **Reject**
  (the step does not run).

If the app stopped in the middle of a step, the step appears there too, because it
is not known whether it finished. Check its result (a task or a message it would
have created), then choose:

- **Run the step again**, only if it did not happen, or
- **End the run**, which ends it as failed.

## Delete an automation

Choose the bin icon (**Delete automation**) and confirm. It stops running and its
definition is removed. Its past runs stay in the history, and the tasks and
messages it created are kept. This cannot be undone.

## What is not there

Automations with several steps come only from the starters. You cannot put your own
steps together.
