# Planning with the CEO

Give your company's CEO an objective. The CEO drafts a plan (a project with
milestones and tasks) from the company's real roster and open work. Nothing is
created until you approve it.

## Before you start

- The company needs a CEO (an employee at the **Chief executive** level) who is
  not suspended. Companies from a template have one. Otherwise the app says the
  company has no CEO to draft a plan; hire or reinstate one first.
- Drafting uses your AI accounts, so you need a working account and the emergency
  stop must be released.

## A boss in Claude Code

The boss does not have to use a model from AI accounts. If you signed in to
Claude Code with your own account (**AI accounts > Use your own account**), the
boss can plan and answer in it:

- **New company**: on **Choose the boss**, pick it under **Coding apps with your
  sign-in**.
- **Later**: open the boss's page (**Organisation**, then the boss) and choose it
  under **The boss's AI**. Choose **Agents in AI accounts** to go back.

Only you, the owner, can choose this, because the app runs on your own account.
The change is recorded in Activity.

How it works:

- Plans are drafted in Claude Code, started with no tools in an empty folder,
  and checked exactly like a plan from a model. If the answer is not a valid
  plan, the app asks again, at most three times in all.
- It uses your Claude plan's limits; the app shows no usage numbers it does not
  get from Claude Code itself.
- **No switching.** When Claude Code reaches its limit, planning stops and says
  so ("Claude Code reached its limit until 14:00"). The same when it is signed
  out ("Claude Code is not signed in"). The app never moves the work to another
  model or to another login of the same app.
- Chat with the boss is answered by Claude Code, which only writes there; work
  on files goes through tasks.
- Autopilot works the same way: the boss plans in Claude Code, and the people it
  hires use the models you rated.

**What does not work in a coding app:** the boss cannot set up the models and
backups of the people it hires (you set them; on **How the boss runs the team**
choose **I'll do it myself**), and it uses no tools in chat.

**Which apps can be the boss.** Only an app that can plan and answer by itself:
today that is Claude Code signed in with your own account. Apps that cannot are
listed, switched off, with the reason, for example: "Freebuff only opens in a
terminal you drive, so it cannot plan or answer by itself." Codex, Copilot CLI
and the others can work on tasks, but not answer by themselves here.

## Autopilot: one goal, and the boss does the rest

You can skip the review. Write one goal, and the company plans, hires and works
by itself.

1. Open **More > Planning** and pick the company. After you create a company
   with **New company**, the app opens this page for you.
2. Under **Give your boss a goal**, write the goal as you would to a person,
   for example: "Work on our repository: look at similar projects, make the
   design better, fix what is broken and write down what changed."
3. Set **Most new people the boss may hire** (3 unless you change it, at most
   10; 0 means only the people you already have).
4. Choose **Start on autopilot**.

What happens next:

- **The CEO plans.** It makes reasonable guesses instead of asking. If it still
  has a question that blocks the plan, the plan opens for you. Answer it, then
  choose **Hand to autopilot**.
- **The boss hires who is missing.** For each skill nobody has, the app picks
  the job that fits best and hires it on the cheapest model you have rated as
  good enough for that job. If someone you already have can do it, they get the
  work instead.
- **The work starts.** Tasks go to the right people, and tasks that can start
  begin straight away. When a task is done, the tasks that waited for it start
  by themselves, also after a restart of the app.
- **You hear when it is done.** You get a notice when every task is finished.

**What it leaves for you** (listed under **Left for you**):

- a job when no model you have rated is good enough for it;
- jobs where you must say why you need them and confirm your rights, such as
  Reverse Engineer;
- tasks the plan marks as needing your approval.

Everything else stays as it is: budgets, pauses, the emergency stop and the
questions before risky actions. The projects on autopilot are listed under
**On autopilot** with their progress. **Stop autopilot** means nothing new starts
by itself. Work already running goes on, and you can stop it on its task.

You can also hand any plan waiting for your OK to autopilot: open it and choose
**Hand to autopilot**.

## Ask for a plan

1. Open **More > Planning** and pick the company with the company picker.
2. Under **New objective**, write **What should the company achieve?** Be specific
   about the outcome.
3. Choose **Ask the CEO for a plan**.

Drafting can take a minute or more; you can leave the screen. You get a message
when "The CEO's draft is ready". The plan appears in the **Plans** list.

## Read the draft

Open the plan. It shows:

- the project name, summary and **Assumptions**;
- each milestone, with **Reached when**, and its tasks;
- for each task: kind, priority, estimate, what it comes **After**, the
  **Suggested owner**, and what it is **Done when**. Tasks marked **Needs your
  approval to run** will ask you before running;
- **Things to weigh before approving**: **Risks**, **Staffing gaps**, **The CEO's
  own review of this draft**, and **Checks the plan did not fully pass**.

Earlier drafts are listed under **Drafts**.

## Ask for changes

In **Your review**:

1. Answer **The CEO's questions**, if any. Some questions block tasks until
   answered.
2. Write **Changes you want**. The CEO redrafts the whole plan with your notes.
3. Choose **Ask for a revision**.

If drafting failed, choose **Try again** (or **Resume drafting**).

## Approve or reject

- **Approve plan**, then **Approve and create**: the project, its milestones and
  tasks are created. Tasks with no prerequisites become ready for employees to
  pick up. After approval you can still edit each task. If creation stopped part
  way, the button reads **Finish creating the tasks**.
- **Reject**: say **Why** (it is kept with the session). Nothing is created and
  this cannot be undone; you can start a new objective.

The created project then appears on **More > Projects**, with **Open the project**
on the plan page.
