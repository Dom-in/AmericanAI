# Companies and employees

A company is where AI employees are hired and given work. Each company has its
own people, tasks and approval policy.

## Create a company

1. Open **Company > Companies** and choose **New company**.
2. Under **How to start**, choose:
   - **From a template**: hires a staffed organisation in one step. The right
     side lists **Who will be hired** and **First tasks to try**. Templates in
     this build: small teams (**Small Online Shop**, **Content Creator**,
     **Freelance Developer**, **Study Helper**, **Local Business**, **Research
     Team**), **Solo Founder**, the bigger **Software Studio**, **Game Studio**
     and **Research Lab**, and the **AmericasM dev team**. The small teams only
     write drafts and notes: they do not send email, post, pay or connect to
     your shop or booking system. You send what they draft.
   - **Blank**: an empty company. You hire everyone yourself.
3. Enter a **Company name** and **Mission** (optional with a template; employees
   see the mission as context).
4. Choose **Create company**.

The company page shows **Mission**, **Monthly budget**, **Approvals** (the
company's approval policy, in words) and numbers for **Employees**, **Working
now**, **Open tasks** and **Waiting for you**.

To change the name, mission, description or monthly budget, edit the company.
The monthly budget is recorded on the company; spending is not capped by it in
this build. Use an account's **Monthly limit** on **AI Accounts** to limit
spending.

### Approval policies

The policy is shown on the company page as one of:

- "Every action that changes something asks you first"
- "High-risk actions ask you first"
- "Actions within each employee's authority run without asking"

This build has no screen for changing a company's policy.

## The org chart

1. Open **Company > Employees**. Pick the company with the company picker.
2. Choose **Org chart** or **List** under **View**.
3. In the chart, select a person to open their profile; use the arrow to hide
   or show the people under them.
4. In the list, filter by department, employment status and activity
   ("Has a run in hand"), and switch on **Show retired**.

**Company > Departments** lists departments with their head and number of
people. Choose **Create a department** to add one (**Name**, **Part of**,
**Description**). Departments are optional.

## Hire an employee

1. On **Employees**, choose **Hire**.
2. Enter **Name** and **Job title**.
3. Choose a **Level**: Chief executive, Director, Manager or Specialist. Hire a
   chief executive first; everyone else reports up to them. Planning needs a CEO.
4. Optionally pick a **Department** and who they **Report to**.
5. Add **Skills**, separated by commas. Skills are used to suggest who should
   take a task.
6. Describe **What they are responsible for**, and confirm.

## An employee's profile

The profile shows who they report to, their chain of command, direct reports,
and when they were hired and last active. Under **Abilities**:

- **Skills** with a level from 1 to 5.
- **May decide alone**: the risk level up to which the employee acts without
  asking. Anything riskier asks you on **Reviews**.
- **Tools**: the tools the employee may use. Employees hired from a template
  come with the tools of their role; someone you hire by hand starts with "No
  tools granted". This build has no screen for changing built-in tool grants.
  Tools listed as "Not available in this version" do nothing yet.
- **Model policy**: preferred model tier and needs (tool use, vision, local
  models only).
- **Workload**: active, completed, failed and overdue tasks.

Below that: **Runs**, **Open tasks**, **Handovers**, **Recent tool calls** and
**Lessons** (see [Tasks and reviews](tasks-and-reviews.md)).

## Change an employee

On the profile:

- **Edit**: name, job title and what they are responsible for.
- **Department** and **Reports to** can be changed directly in the profile.
- **Suspend**: while suspended, the employee holds no tools. **Reinstate** brings
  them back.
- **Retire**: they stop taking work and leave the org chart. Their history stays,
  and you can reinstate them later. Their direct reports move to their manager,
  and a department they headed has no head; reinstating does not undo that.
- **Reinstate** someone who retired: you choose their department, their manager
  and whether they get their tools back. They return paused, their timer is off
  and their "always allow" answers end, so nothing starts until you press
  **Resume**. The company's limits apply as for a new hire.

## Channels and announcements

**Communication** (under **More**, in the Chat group) is where several people write in one place:

- **New channel**: a name, and the employees who are in it. You can change both later, or
  archive the channel; an archived one can be read and opened again.
- **New announcement**: everyone who works in the company gets it.
- **Between employees** shows what your employees wrote to each other. You can read it, and
  search it by words, person and company.

Employees read channels and announcements the next time they work. Nothing starts because of
them, so nothing is spent. When you want an answer now, write to one employee in **Chat**.
Employees who work through an outside AI app such as Claude Code do not get these messages;
the app names them beside the message box.

Their open tasks stay where they are, with their history, but do not start while
the employee is suspended or retired. The task says so and offers **Assign
someone else** and **Bring them back**. Messages you send them are held.

## Grant MCP servers and skills

MCP servers and skills reach an employee only when **both** the company and the
employee hold the grant.

1. On the company page, find **MCP servers and skills** and switch on what
   employees of the company may be given.
2. On the employee's profile, in the same panel, switch on what this employee may
   use. A grant the company does not allow gives nothing.
3. MCP tools also need the server **Approved for employees**, and reach the
   employee after AmericanAI restarts. See [Extensions](extensions.md).

## Delete a company

Open **Companies** and choose **Delete company** on the company, or the bin
next to it in the list. Only the owner can do this, and the app lock asks for
your passphrase again.

The window says what goes, with real counts, and what stays:

- **Goes:** the company with its employees, tasks, chats, automations, goals,
  notes and lessons, documents, open questions and approvals, and the
  connections and saved sign-ins only it used. Copies the app made of files you
  picked for analysis go too; your own files stay.
- **Stays:** your project folders, repositories and branches, your AI
  accounts, and connections and skills that other companies use. The
  company's folder stays on disk too. Folders with changes that may not be
  merged yet are listed by name.
- **Repositories wait for you:** the deleted company's repositories stay
  connected, with everything automatic off. No other company gets them until
  you choose one under **Build > Repositories**.
- **Stays in the records:** the audit log and the recorded AI use, shown as
  "Name (deleted)".

If something is still running, choose **Stop everything** and wait until it has
ended. Then type the company's name and choose **Delete for good**.

There is no undo. A backup made before can bring the company back (it restores
the whole app to that moment), but removed sign-ins have to be entered again.
**Save the setup to a file** keeps the people, their settings and the
Knowledge Base documents with their readers, which you can import later as a
new company. Tasks and chats are not in it. If something else was left out,
for example a document that did not fit, the window says so after saving.
