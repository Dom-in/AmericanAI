# Companies, the boss and hiring

[Back to Getting started](GETTING_STARTED.md)

A company is a team of AI employees. The **CEO** is the boss. Directors lead
departments. Managers and specialists do the work. Each employee keeps their
name, role, memory and task history, even when the AI model behind them
changes.

## Create a company today

**Available now.**

1. Open **Company > Companies** and choose **New company**.
2. Under **How to start**, choose **From a template** or start blank.
   - A template hires a whole team in one step. Templates include Solo
     Founder, Software Studio, Game Studio and Research Lab.
   - A blank company has nobody yet. Hire the CEO first.
3. Optionally type a name and a mission.
4. Choose **Create company**.

Today, the app picks a model for each request from all your connected
accounts. It tries accounts in priority order and moves to another account
when one hits a limit. You do not choose the boss's model in this step yet.

## Choose the boss and its fallbacks

**Coming soon.** A new step-by-step "New company" flow is built and waiting
to be connected. It has five steps:

1. **Basics**: name, mission, template or blank.
2. **Choose the boss**: one card for each model you connected in the Agents
   tab. Each card shows how it is connected (API key, Signed in or Local) and
   how strong the model is. Models that are not ready, or too weak to be a
   boss, are greyed out with the reason.
3. **Boss's fallback agents**: what to try if the boss's model is busy or
   out of credit.
4. **How the boss runs the team**: the "Boss sets up models and fallbacks"
   choice, explained below.
5. **Review and create**: a summary with a **Change** button on each line.

If you have connected nothing yet, the flow offers **Open the Agents tab**.

### What "fallbacks" are

A fallback list says what to do when a model cannot answer. It is built from
blocks, top to bottom:

- **Try**: use this model. You can pick any account of that provider, or one
  account, and how many attempts (1 to 5).
- **When it fails because of...**: rate limit, out of credit, usage limit,
  sign-in problem, provider down, model unavailable, network, server error, or
  any problem. Listed problems move on to the next block.
- **Wait**: pause for a while before the next block.
- **Ask me** or **Stop**: how the list ends. There is always exactly one, at
  the bottom.

**Auto set up** proposes a list from what you connected. You see the changes
before anything is saved.

When nothing suitable is left, the answer is always "wait and ask you". The
app never quietly drops to a weaker model than the job allows.

### Model strength levels

Each model has a strength level: **Frontier**, **Strong**, **Standard**,
**Light** or **Unrated**. Each position needs a minimum:

| Position | Minimum by default | Lowest you can allow |
|---|---|---|
| CEO | Frontier | Strong |
| Director | Strong | Standard |
| Manager | Standard | Standard |
| Specialist | Any | Any |

An **Unrated** model never becomes a boss unless you make a recorded,
deliberate exception for that one employee.

### What "the boss sets up models and fallbacks" means

When the CEO or another boss hires someone, the boss can also propose which
model the new person uses, and their fallback list. You choose how much the
boss may do:

| Setting | What happens |
|---|---|
| **Ask me** (default) | The boss proposes. Nothing changes until you approve. |
| **Automatically, within the rules** | A proposal that passes every rule is applied at once and recorded. You can change it any time. |
| **I'll do it myself** | Bosses do not set up models. You do it. |

Rules the app enforces whatever you choose:

- A boss can only use models **you** connected.
- A boss can never go below the minimum strength for a position.
- A boss never changes the CEO's models. Only you do.
- A boss never changes its own models.
- After three rejected proposals for one hire, the boss stops and waits for
  you.

## Hire someone by hand

**Available now.**

1. Open **Company > Employees**.
2. Choose **Hire** (or **Hire the first employee** in an empty company).
3. Fill in name, job title, role (CEO, director, manager or specialist),
   department, manager and skills.
4. Confirm. The new employee's page opens.

A company's first hire should be its CEO. Everyone else reports up to them.

## Hire from a job profile

**Coming soon.** A hiring flow built on ready-made job profiles is built and
waiting to be connected. Built-in profiles:

- Researcher
- Reverse Engineer
- Security Auditor
- Software Engineer
- Code Reviewer
- QA Tester
- DevOps Engineer
- Data Analyst
- Product Manager
- Technical Writer

Each profile lists the duties, skills, tools, the minimum model strength, how
often it asks you first, and its full working instructions. You pick a
profile, then the name, department, manager and model. Models that do not
meet the profile's minimum are greyed out with the reason.

You will also be able to clone a built-in profile and change it, or write
your own.

### Researcher

Answers questions from evidence. It plans the questions, searches the web,
reads the original sources and writes a report. Every fact comes with its
link and the date it was read. It separates facts from guesses. It needs at
least a **Strong** model.

### Reverse Engineer

Studies how existing files, programs and formats work, for compatibility,
security research or fixing bugs. It needs a **Frontier** model and is set to
always ask you first.

It has strict rules, shown before you hire:

- It only works on files **you** put in the company's folder, and only files
  you have the right to study.
- It only looks at files. It never runs them.
- It never helps get around copy protection or licence checks.

When you hire one (or a Security Auditor), you must say why: compatibility,
security research, debugging or working with another program. You write a
short statement and tick "I have the right to analyse the files". Requests
for cracking, key generators, removing copy protection, getting around
licence checks, stealing passwords or piracy are refused.

### Suggested hires

**Coming soon.** The CEO, a manager, the main assistant or the planner can
suggest a hire. Each suggestion says who asked, why, and for which task. You
choose **Accept**, **Edit** or **Reject**. Nothing is hired without your
click.

## More

- The existing guide page
  [Companies and employees](../user-guide/companies-and-employees.md) covers
  departments, suspending, retiring and the org chart.
