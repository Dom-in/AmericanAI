# Extensions: MCP servers and skills

Extensions give employees more to work with. **MCP servers** add tools from
third-party programs or services. **Skills** add instructions for a kind of work.
Neither reaches an employee until you approve it and grant it to both the company
and the employee.

## MCP servers

An MCP server is a third-party program or service that speaks the Model Context
Protocol. Treat it as untrusted: it can see what employees send it, and its
answers may try to mislead them. Its answers are always marked as untrusted, and
each call still passes the employee's permissions, the company's approval policy
and the emergency stop.

### Add a server

1. Open **AI Resources > MCP Servers** and choose **Add server**.
2. Under **Kind**, choose **Program on this computer** or **Remote service**.
3. Enter a **Name**, and either the **Command** (the program and its arguments) or
   the **Address** (https://, or http:// only for this computer).
4. Confirm. The server is added as untrusted, and nothing runs yet.

Servers that need a password or token are not supported from this screen in this
version.

### Approve it, step by step

Each server panel shows a **Next:** line telling you the next step.

1. **Launch** (programs only): choose **Review and approve the command**. It runs
   on this computer with your Windows account's rights. Approve only a program you
   trust: **Approve this command**. If the command changes, it has to be approved
   again.
2. Choose **Connect and read tools**. The server's tools are listed, each with what
   the server says it does and a switch to enable it.
3. Set **Trust**:
   - **Untrusted**: every call needs your approval; it cannot be approved for
     employees.
   - **Standard**: each tool's policy decides whether a call needs approval.
   - **Trusted**: as standard, with the server's longer descriptions and usage notes
     shown to models.
4. Choose **Approve for employees**. Set a risk level for each tool (high by
   default), type **APPROVE** and confirm. The approval covers exactly the enabled
   tools listed. If the server adds, removes or changes a tool, the approval is
   withdrawn automatically ("Tool list changed: approval withdrawn").
5. Grant the server to the company and the employee (below), then **restart
   AmericanAI**. Newly approved servers reach employees after a restart.

### Other actions

- **Server on** switch: turns the server off without removing it.
- **Withdraw from employees**: its tools stop being offered and calls are refused.
  Grants stay but give nothing until you approve it again.
- **Remove server**: stops it and deletes its configuration and approvals. Its
  call history stays.
- **Last problem** shows the most recent error from the server.

## Skills

A skill is a set of instructions an employee can be given for a kind of work. A
skill adds no tools or permissions.

Open **Knowledge > Skills**. The built-in package, **AmericanAI starter skills**
(marked **Built in**), contains: acceptance criteria, bug report triage, code
review checklist, handover note and research with citations.

- **Package on** switches a whole package on or off.
- Each skill shows its description, any tools it mentions (it cannot grant them),
  and who it is assigned to.

A skill reaches an employee only when its package is installed and on, and both
the company and the employee hold its grant.

### Download a skill made by AmericanAI

Some skills are not part of the app. You download the ones you want:

1. Open **Marketplace > Skills** and choose **Download** on a skill. The app gets it
   from this project's page on GitHub and checks that it is exactly the version in its
   list. This needs an internet connection.
2. Read the review and approve it. Nobody can use the skill yet.
3. Choose who gets it: one employee, or everybody who works in a company now. This
   also switches on both grants described below.

A skill you have shows **Downloaded**. Its page lists who has it. There you can give it
to more people (also to people hired later), take it away, or choose **Remove** to take
it away from everybody and delete the download.

**AmericasM Expert** used to be built in. If a company or employee of yours used it, they
keep it, and you get a notification about the change. If the app cannot find its copy, the
notification asks you to download the skill again.

## Grant to a company and an employee

1. Open the company on **Company > Companies**. In **MCP servers and skills**,
   switch on what employees of the company may be given.
2. Open the employee's profile. In the same panel, switch on what this employee may
   use. A grant the company does not allow gives nothing ("allow it for the
   company first").

Items marked **No longer installed** have been removed and can only be switched off.
