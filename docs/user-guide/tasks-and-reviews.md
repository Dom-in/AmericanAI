# Tasks and reviews

A task says what needs doing and how you will know it is done. You assign it to
an employee, start work, and check the result.

## Create a task

1. Open **Work > Tasks** (pick the company with the company picker) and choose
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
**Work > Reviews** under **Work to review** until you have checked each one.

1. Read the employee's summary. **Read the full run** opens the transcript.
2. For each criterion, the card says either "Already has passing evidence",
   "No evidence recorded" or that the evidence says it is not met. Tick a
   criterion only after you have checked it yourself.
3. Choose one:
   - **Mark verified and complete** (or **Accept and complete** when the task has
     no criteria). It is enabled once every criterion is ticked.
   - **Send back**: write **What needs to change**. Keep **Start work again
     straight away** on to have the employee work on it again immediately.

## Own this result

**Work > Results** gives one employee a result to reach instead of a list of
tasks. You write the result, how you will know it is done, the deadline and the
spending limit. Saving starts nothing: work and spending begin when you choose
**Start**.

- **Done** means every line of proof has passing evidence. The card shows how
  many are proven out of the total.
- **Spending limit** covers the job's task and all its subtasks. Each step is
  checked before the model is called, and work stops when the next step could
  pass the limit. If two subtasks call a model at the same moment, both can be
  let through, so the total can end slightly over the limit, by about the cost of
  those calls. Leave a small margin when the amount matters. The company's own
  budget applies as well. Follow-up work an employee only suggests is not part
  of the job.
- **Ask me first** holds the kinds of action you tick until you answer on
  **Reviews**, even when the company's policy would allow them. A job never gives
  an employee a new permission.
- **Check-ins** are read from the records and call no model. A passed deadline
  is reported; it does not stop the work.
- Only the owner can raise the limit or take something off "ask me first".
- An employee who works through a vendor's own app cannot own a result, because
  that app's cost cannot be held to a limit.

## Lessons

Employees learn from your reviews. When you send work back with feedback, or
accept work with every criterion checked, the employee keeps a lesson that is
given to its later tasks.

On an employee's profile, the **Lessons** panel shows:

- the acceptance rate and number of send-backs;
- each lesson, with a delete button (deleting cannot be undone; the review it
  came from stays in the task history);
- the **Learn from reviews** switch. With it off, nothing new is learned and
  lessons are not given to runs. Existing lessons are kept.

## Projects

**Work > Projects** groups tasks under objectives, with milestones. Progress is
counted from the tasks themselves. You can also have the CEO draft a project:
see [Planning](planning.md).
