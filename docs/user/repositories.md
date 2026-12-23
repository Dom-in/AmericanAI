# Working on a GitHub repository

[Back to Getting started](GETTING_STARTED.md)

A repository is a project's code, kept on GitHub. When you connect one, your
employees can read the code, make changes on their own branches, and propose
those changes to you.

GitHub is optional. Employees chat and work on tasks without it, and an agent
app such as Claude Code can work
[without a repository](#working-without-a-repository).

## Step by step to your first pull request

One page leads from connecting GitHub to the first change made by an employee.
Nothing sends you there by itself. You find the link **Step by step to your
first pull request**

- on GitHub's page in **Marketplace > Apps**,
- on the **Repositories** page,
- on a task that works without a repository.

The page has eight steps:

1. Install Git, the program that copies code and keeps its versions.
2. Connect GitHub, with the rights that are needed.
3. Choose a repository and download it.
4. Choose the company that works on it.
5. Choose who may work on it.
6. Decide how finished work comes back.
7. Give the first task.
8. Open the pull request.

What is already done is ticked. The next step is open, with one button that
does it. The app looks at the real state each time, so a step opens again if
you undo it later, for example if you delete the folder. You can leave at any
point and come back. At the end you see the real pull request with a link to
it, and you can start again for a second repository.

Each permission has a button of its own, and the page says what you allow
before you press it. Pull requests are only prepared until you choose
something else.

The words on that page:

| Word | What it means |
|---|---|
| Repository | The folder on GitHub that holds a project's code and every earlier version of it. |
| Branch | A separate copy of the code to work in, so that nothing changes for others until you agree. |
| Pull request | A proposal on GitHub: here is a change, look at it and take it over if you like it. |
| Project | A group of tasks in your company with one goal; it can have a repository of its own. |
| Keep up to date | The app regularly fetches what others changed on GitHub, so that employees start from the newest code. |

## Connect GitHub

GitHub is one app in the Marketplace. Open **Marketplace > Apps > GitHub** and
choose **Connect GitHub**. The app opens GitHub's own page for a token (a key
made for this app) with the needed rights filled in, and checks each right
after you paste it. You choose on GitHub which repositories the token reaches.

The same page shows what GitHub adds, lets you choose which employees may use
GitHub's own tools, and is where you disconnect. With the connected account those
tools only reach repositories of the employee's own company. Before disconnecting, the app
lists what stops. Folders on your computer stay.

**Repositories** appears in the navigation once GitHub is connected.

## Connect Forgejo

Code on Codeberg or on your own Forgejo server works too. Open **Marketplace >
Apps > Forgejo** and choose **Connect Forgejo**:

1. Type the server address, for example `codeberg.org`. It must start with
   `https://` (only a server on your own computer may use `http://`).
2. Press **Open the token page**. On the server, give the token a name and
   these permissions: **Repository: Read and write**, **Issue: Read and write**
   and **User: Read**. Press "Generate token".
3. Paste the token and press **Connect**. The app checks it with your server and
   lists any missing permission.

The token is kept like a GitHub token and is sent only to that server. After
that, pick the Forgejo account in **Connect a repository**; the rest of this page
works the same: branches, pull requests, test results and merging.

Fix tasks when tests fail and tasks from review comments work for Forgejo too
(from v0.1.6); Forgejo hands out no job logs, so a fix task names the failed
checks. Some things still work with GitHub repositories only: automations
started by new issues or comments, and updates in a channel. For a Forgejo repository they are
greyed out, with the reason next to them. Gitea servers are not supported. Details:
[Forgejo](../integrations/FORGEJO.md).

## Connect a repository

1. Open **Repositories** and choose **Connect a repository**.
2. Pick your GitHub or Forgejo account.
3. Type the repository as `owner/name`, or paste its web address.
4. If you have several companies, choose which one works on it. Only that
   company's employees see and change the repository. If only one of its
   projects uses the repository, choose the project too.
5. Choose the place on your computer where the copy will live. The app shows the
   full folder it will make there; nothing is filled in for you.
6. Choose what happens when an employee finishes (see
   [Pull requests](#pull-requests-how-finished-work-comes-back)).

Then, in the list, tick **Employees may work here**. Employees only push to
repositories you tick. Untick it and "Keep up to date" turns off with it. The
short line under the tick says what happens with finished work.

### Remove a repository from the app

Open its **Settings** and press **Remove from the app**. Nothing is deleted on
your computer or on GitHub: the folder, the branches and the pull requests stay.
The app forgets its own settings and records of the repository. Finish or cancel
the tasks that are not finished in it first; the app lists them. To connect it
again later, choose an empty folder.

## Who may work on the code

An employee changes code in a repository when all of this is true:

- They belong to the company the repository belongs to.
- **Employees may work here** is ticked for the repository.
- They may change files and use Git. You choose this when you hire them, and
  see it again under **What AI may do**.
- They have an AI. If they work through an agent app such as Claude Code, the
  app is installed and signed in, you allow them to use it and to change files
  with it, and you have said that you trust the repository.

If something is missing, the step **Choose who may work on it** names it for
each employee.

## Pull requests: how finished work comes back

A pull request is a proposal on GitHub: "here is a change, please look at it".
You, or the project's maintainers, read it and merge it there.

Each repository has one choice, **When an employee finishes**:

- **Prepare it and let me open it.** Nothing leaves your computer. The
  prepared pull request, with its title, text and changed files, waits on the
  task and on the repository's **Work** tab. Press **Open pull request** when
  you are happy with it. If newer work came in while you were looking, nothing
  is sent and you see the new version first.
- **Open a pull request by itself.** RivoBot sends the employee's own
  branch to GitHub and opens the pull request into the work branch.

You make this choice when you connect a repository, and change it under
**Settings** on the repository. Until you choose, pull requests are only
prepared.

"By itself" is a lasting permission from you, for exactly those two steps in
that one repository. It is listed under **What AI may do**, where you can take it
back. It also covers employees and companies set to ask you before every
change: for these two steps they no longer ask. It never covers merging, or
pushing to the work branch or to a protected branch. An employee cannot turn
it on. Work that an automation started is never sent by itself. What an
outside agent made then waits as a prepared pull request on the task.

The permission ends when the repository goes to another company or its company
is deleted; pull requests are then only prepared until you choose again.

For employees who work through an outside agent such as Claude Code:

- When the agent finishes with changes, RivoBot (not the agent) saves them
  as one commit on the task's own branch, runs the checks from the **Checks**
  tab, and then prepares or opens the pull request.
- If a check fails, the pull request is only prepared, whatever you chose.
- If anything the agent asked for was not allowed during that run, the checks
  are skipped, because the agent could have put it into a test. The pull request
  and the task say so.
- A run that failed, was stopped or changed nothing publishes nothing.
- More work on the same task updates the same pull request. If you closed that
  one on GitHub, nothing is opened again until you press the button.
- If the change breaks a rule of the repository, for example it contains a
  password, nothing can be published. The pull request shows the reason.
- The emergency stop holds all of this back.
- Commits carry the employee's name and an address that belongs to nobody. Your own
  e-mail address is not used.

Employees who work with a model you connected yourself push and open pull
requests themselves. With "by itself" on they do not ask first, as long as they
push the task's own branch and propose it into the work branch. In every other
case, and in a fork, the request waits under **Approvals**.

A task works in its project's own repository. If the project has none, it uses
the company's. A repository that nobody was chosen for shows **Which company
works on this?** and nobody works in it until you answer. Tasks that waited
for the answer then go on by themselves.

You can change the company later in the repository's **Settings**. While
another company still has unfinished work or an open pull request in it, the
app names that work and leaves the repository where it is.

## Working without a repository

You do not need a repository. When a task's company or project has none, an
agent app such as Claude Code works in a plain folder that RivoBot makes on
your computer.

- Each task has its own folder, so two tasks at once never overwrite each
  other. The files are listed on the task and in **Files**, and **Open the
  folder** shows them on your computer.
- When you accept the work, the files are added to the project's folder. The
  next tasks of the project start from there. If you or another task changed
  the same file meanwhile, nothing is overwritten: the task says which files
  it kept apart. Links that lead out of the task's folder are never followed;
  the task lists what was left out.
- Nothing in these folders is sent to GitHub, and no pull request is opened.
- The history of the files is kept with Git. If Git is missing, the task
  offers to install it.

If several repositories could be meant, the task asks where to work: in one of
them, or without one.

## Choose the work branch

A branch is a separate line of work inside a repository. The **work branch**
is the one your employees start from, and the one their changes are proposed
into. By default it is the repository's main branch. Many projects use
another one, such as `dev`.

- Pick the work branch from the dropdown next to the repository.
- The branch must already exist on GitHub. If it does not, the change is
  blocked.
- Changing it always asks you first. The app lists the open proposals
  (pull requests) on the old branch. They stay where they are unless you tick
  the ones to move.

## New branch per change

With **Employees may create new branches** on (the default), each task gets a
fresh branch, made from the work branch. When the work is done, it is
proposed back into the work branch as a pull request.

Branch names follow a pattern. The default is `ai/{employee}/{task-slug}`,
for example `ai/ada/fix-login-timeout`. You can change it, for example to
`my/{task-slug}`. The settings show a preview of the real name.

Turn it off and employees only work on branches you assign to a task. Outside
agents then do not start in this repository, and the task says why.

## See the work of each task

Every task that changes code gets its own copy of the repository: a **work
folder** with its own branch. **Development** lists these folders, with the
employee, the branch, what is running and how many files changed. Open one to:

- see every changed file and what changed in it;
- run the build, test and server actions you approved, watch their output and
  stop them;
- open the folder on your computer;
- go to the task, the approvals and the pull request;
- **Clean up**: delete the folder when you no longer need it. The branch and
  its commits stay. Anything that is in no commit is listed first, and nothing
  is deleted if the folder changes after you looked. If the task goes on, the
  folder comes back.

A work folder is not a sandbox. It keeps tasks from overwriting each other,
but a program that runs there has the same rights as you and can reach your
other files and the internet.

## Keep up to date

Off by default.

Other people keep adding to the work branch. When **Keep up to date** is on,
the app checks the work branch every 5 minutes (you can choose from 1 minute
to 1 day). When it has moved:

- Your local copy is updated, if it is clean.
- Each employee branch is brought up to date with the new work.
- A branch that is busy (an employee is mid-step) is tried again at the next
  check.
- If an update would clash with other changes, nothing is forced. The owning
  employee gets one task to sort out the clash, for example
  "Rebase PR #12 onto dev: conflicts in X, Y".

It needs a local copy of the repository. Without one, the tick box is off and
says why.

Things it never does:

- change the work branch, the main branch or a protected branch;
- touch a branch no employee owns;
- merge, open or move a pull request without you;
- delete a branch;
- run while the emergency stop is on.

**Preview sync now** shows what would happen, without doing it. **Sync now**
does it at once. The **Updates** tab lists past checks.

## Worked example: a project with a `dev` branch

Many teams work like this: start from a branch called `dev`, make a new branch
for each change, and propose each change back into `dev`. Automatic checks on
GitHub then look at every proposal.

How you would set it up:

1. **Connect** the repository, choose a folder for the copy, and choose
   what happens when an employee finishes.
2. Tick **Employees may work here**.
3. Set the **work branch** to `dev`.
4. Keep **Employees may create new branches** on. If you want your usual prefix,
   set the branch pattern to something like `my/{task-slug}`.
5. Tick **Keep up to date**, so employee branches follow `dev` as others add
   to it.
6. Open the **Checks** tab and choose **Detect now**. The app reads how
   the project is built and tested, and builds a matching list of checks your
   employees run before proposing a change. You can edit the list. Steps you
   add by hand start switched off.
7. If a tool such as Rust or the .NET 8 SDK is missing, the
   [missing-tool popup](#missing-tools-the-install-popup) appears.

What then happens for each task:

1. The employee gets a new branch from `dev`.
2. They make the change and run the checks.
3. The change becomes a pull request into `dev`: prepared for you to open, or
   opened by itself, as you chose for this repository.
4. If GitHub's checks fail on that pull request, the employee gets one task to
   fix it. After three tries the app tells you instead of trying again.
   (Turn this on with **Watch CI on agent pull requests** in the repository's
   settings. You can set the number of tries from 1 to 10.)
5. You, or the project's maintainers, review and merge on GitHub. RivoBot
   never merges.

If you only have permission to work on your own copy (a "fork") of a
project, there is a fork mode for that too.

## Missing tools: the install popup

Some projects need programs on your computer to build and test, for example
Rust or the .NET 8 SDK. When one is missing, a popup says so, for example "You're missing Rust", and why it is needed.

It shows exactly what would be installed: the package, who publishes it, the
exact install command, and where that recipe came from. Known tools today:
Rust, the .NET 8 SDK, Node, PowerShell and Git.

Your choices:

- **Download**: choose who does it (the company boss by default, or an
  employee). Optionally tick "I accept the licence terms". Windows may ask you
  for administrator permission. Nothing installs without your click.
- **Cancel**: close. You are not asked about that tool again until the app
  restarts.
- **Remind me later**: hide it for 24 hours.

If Windows' built-in installer (winget) is not available, the button becomes
**Open download page**. It opens the publisher's official page. Nothing
downloads by itself.

When several tools are missing, they come one at a time, for example
"Missing tool 1 of 3". This lets you read each publisher and licence before
you agree.

The popup says "installed" only after the tool has really been run and its
version checked. If an install fails, **Show details** shows what went wrong,
and **Try again** starts over.

Each tool comes with its own licence terms from its publisher. Read them
before you tick the box.

## Keeping Git and other programs up to date

**Settings > This app > Updates** lists the programs RivoBot uses that are on
your computer: Claude Code, Codex CLI, Git, Node.js, Rust (rustup), PowerShell 7
and the .NET 8 SDK. **Check for updates** asks which versions are published. With
automatic checks on, a quiet line at the top of the window tells you when there
is one. Nothing is updated until you click.

- **Installed only for you**: click **Update**.
- **Installed for everyone on the computer** (the usual Git): click **Update**,
  and Windows asks for administrator permission. RivoBot says beforehand who
  the publisher is. RivoBot itself never gets that permission. If you say no,
  the update is cancelled and the old version stays.
- **Installed another way**: RivoBot says so and links to the publisher's page.
- **Update all** updates them one after another. Each has its own result, and
  Windows may ask for each one.

Updates are refused while an employee, a chat reply or a repository action is
running. New tasks wait until the update ends. While Git itself is updated, other
Git work, such as a clone you start, is refused with the reason. After **Stop**,
an installer that already has administrator permission may go on, so RivoBot
waits until it has ended, or one minute if it cannot see it.

If RivoBot was started as administrator, Windows would ask nothing. Programs
installed for everyone are then not updated here: start RivoBot normally.
Updating rustup does not change
the Rust compiler versions you have.
