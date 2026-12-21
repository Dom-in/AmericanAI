# Working on a GitHub repository

[Back to Getting started](GETTING_STARTED.md)

**Everything on this page is coming soon, except [working without a
repository](#working-without-a-repository).** The parts are built and tested on
their own, but the **Repositories** screen is not connected yet. In the app it
shows as planned. This page explains how it will work, so you can plan ahead.

A repository is a project's code, kept on GitHub. When you connect one, your
employees can read the code, make changes on their own branches, and propose
those changes to you.

## Connect a repository

**Coming soon.**

1. Open **Build > Repositories** and choose **Connect a repository**.
2. Pick your GitHub account.
3. Type the repository as `owner/name`, or paste its web address.
4. If you have several companies, choose which one works on it. Only that
   company's employees see and change the repository. If only one of its
   projects uses the repository, choose the project too.
5. Choose the folder on your computer where the copy will live.

Then, in the list, tick **Selected for agents**. Only selected repositories
are worked on. Untick it and agents stop working there (and "Keep up to date"
turns off with it).

A task works in its project's own repository. If the project has none, it uses
the company's. A repository that nobody was chosen for shows **Which company
works on this?** and nobody works in it until you answer. Tasks that waited
for the answer then go on by themselves.

You can change the company later in the repository's **Settings**. While
another company still has unfinished work or an open pull request in it, the
app names that work and leaves the repository where it is.

## Working without a repository

You do not need a repository. When a task's company or project has none, an
agent app such as Claude Code works in a plain folder that AmericanAI makes on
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

**Coming soon.**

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

**Coming soon.**

With **Agents may create new branches** on (the default), each task gets a
fresh branch, made from the work branch. When the work is done, the employee
proposes it back into the work branch as a pull request.

Branch names follow a pattern. The default is `ai/{employee}/{task-slug}`,
for example `ai/ada/fix-login-timeout`. You can change it, for example to
`dom/{task-slug}`. The settings show a preview of the real name.

Turn it off and employees only work on branches you assign to a task.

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

**Coming soon.** Off by default.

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
does it at once. **Sync history** shows past checks.

## Worked example: AmericasM on the `dev` branch

AmericasM (`Vonsek/AmericasM` on GitHub) is a large project. Its team works
like this: start from `dev`, make a new branch for each change, and propose
each change back into `dev`. Its automatic checks on GitHub cover formatting,
code warnings and tests, on Windows and Linux.

How you would set it up:

1. **Connect** `Vonsek/AmericasM` and choose a folder for the copy.
2. Tick **Selected for agents**.
3. Set the **work branch** to `dev`.
4. Keep **Agents may create new branches** on. If you want your usual prefix,
   set the branch pattern to something like `dom/{task-slug}`.
5. Tick **Keep up to date**, so employee branches follow `dev` as others add
   to it.
6. Open the **Project setup** tab and choose **Detect now**. The app reads how
   the project is built and tested, and builds a matching list of checks your
   employees run before proposing a change. You can edit the list. Steps you
   add by hand start switched off.
7. If a tool such as Rust or the .NET 8 SDK is missing, the
   [missing-tool popup](#missing-tools-the-install-popup) appears.

What then happens for each task:

1. The employee gets a new branch from `dev`.
2. They make the change and run the checks.
3. Sending the change to GitHub and opening a pull request into `dev` are
   high-risk actions. They wait on **Reviews** for your **Allow once**, unless
   you set the company to allow them within limits.
4. If GitHub's checks fail on that pull request, the employee gets one task to
   fix it. After three tries the app tells you instead of trying again.
   (Turn this on with **Watch CI on agent pull requests** in the repository's
   settings. You can set the number of tries from 1 to 10.)
5. You, or the project's maintainers, review and merge on GitHub. AmericanAI
   never merges.

If you only have permission to work on your own copy (a "fork") of a
project, there is a fork mode for that too.

## Missing tools: the install popup

**Coming soon.**

Some projects need programs on your computer to build and test. For
AmericasM, that includes Rust and the .NET 8 SDK. When one is missing, a
popup says so, for example "You're missing Rust", and why it is needed.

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

**Settings > This app > Updates** lists the programs AmericanAI uses that are on
your computer: Claude Code, Codex CLI, Git, Node.js, Rust (rustup), PowerShell 7
and the .NET 8 SDK. **Check for updates** asks which versions are published. With
automatic checks on, a quiet line at the top of the window tells you when there
is one. Nothing is updated until you click.

- **Installed only for you**: click **Update**.
- **Installed for everyone on the computer** (the usual Git): click **Update**,
  and Windows asks for administrator permission. AmericanAI says beforehand who
  the publisher is. AmericanAI itself never gets that permission. If you say no,
  the update is cancelled and the old version stays.
- **Installed another way**: AmericanAI says so and links to the publisher's page.
- **Update all** updates them one after another. Each has its own result, and
  Windows may ask for each one.

Updates are refused while an employee, a chat reply or a repository action is
running. New tasks wait until the update ends. While Git itself is updated, other
Git work, such as a clone you start, is refused with the reason. After **Stop**,
an installer that already has administrator permission may go on, so AmericanAI
waits until it has ended, or one minute if it cannot see it.

If AmericanAI was started as administrator, Windows would ask nothing. Programs
installed for everyone are then not updated here: start AmericanAI normally.
Updating rustup does not change
the Rust compiler versions you have.
