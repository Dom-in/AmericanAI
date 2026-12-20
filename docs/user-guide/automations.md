# Automations

Automations are work that starts on a schedule, on an event, or when you choose
**Run now**. Open **Work > Automations**.

Automations act as the system, never as you. Risky steps wait for your decision,
and the emergency stop halts them: while it is engaged, no automation runs or
takes its next step.

## Create one from a starter

1. Choose **New from a starter**.
2. Read the list. Each starter says what it does and what starts it. Choose
   **Use**. A starter showing **Not available** cannot be used in this version.
3. Pick a **Company** if asked. Starters that create tasks or messages belong to a
   company.
4. Choose **Create, switched off**. Nothing happens until you switch it on.

Starters in this build include:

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

## Coming soon

Building your own automation from scratch is not in this version; automations are
created from starters.
