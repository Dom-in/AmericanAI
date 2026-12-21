# Getting started

This page takes you from an empty app to your first reviewed task.

## 1. Connect an AI account or a local model

You need at least one way to reach a model.

**A cloud provider (API key)**

1. Open **More > AI accounts** and choose **Add account**.
2. Pick the provider on the left. Providers are grouped as **Cloud APIs**,
   **On this machine** and **Other**. Read the note shown for the provider: it
   says where to get a key.
3. Fill in **Account name** and **API key**. Leave **Base URL** empty unless you
   use a proxy or a custom endpoint.
4. Choose **Add and test**. The connection is tested as soon as the account is
   saved, and the account's models are listed.

**Your own plan**

A chat subscription is not an API key, but some plans can be used by signing in:
choose **Continue with Claude** or **Continue with ChatGPT** on the same page. See
[Connecting your AI](../user/connecting-ai.md#2-sign-in-with-your-account).

**A model server on this computer**

1. Start your server (Ollama, LM Studio, llama.cpp, LocalAI or vLLM) and load a
   model in it. AmericanAI does not install servers or download models.
2. Open **More > Local AI** and choose **Detect on default ports**.
3. Next to a server that was found, choose **Add**.

**Just looking around?** On **Home** or **AI accounts**, choose **Use the offline
mock provider**. It runs inside the app and never touches the network. Its
replies are scripted echoes, labelled **Mock**, not AI output.

## 2. Create a company from a template

1. Open **More > Companies** and choose **New company** (or **Create a
   company**).
2. Under **How to start**, keep **From a template**.
3. Pick a template. The right side shows who will be hired and a few first
   tasks to try. New to this? Pick a small team such as Small Online Shop,
   Content Creator, Freelance Developer, Study Helper, Local Business or
   Research Team; the bigger studios hire 13 to 27 people.
4. Optionally type a **Company name** and **Mission** (leave them empty to use the
   template's).
5. Choose **Create company**.

The company page shows employees, who is working now, open tasks and what is
waiting for you.

## 3. Give the first task

1. Open **More > Tasks** and choose **New task**.
2. Write a **Title** and a **Description**. The description is what the employee
   is given, so include everything they need to know.
3. Add one or more **Acceptance criteria**: what must be true for the task to
   count as done.
4. Under **Assign to**, pick an employee (or leave it and use a suggestion from
   the task list later).
5. Save the task, open it, and choose **Start work**.

Not sure what to write? Open **Chat** and pick someone. An empty chat shows three first
messages that suit their job. Choosing one only fills the message box; you press Send.

## 4. Watch it

- The task page shows "… is working on it", the runs, tool calls and a timeline.
- **More > Who is working** shows every run: **Working now**, **Held up** (with the
  reason) and **Recently finished**. Open a run to read the employee's own
  notes, model switches and the full transcript.
- If the employee wants to do something that needs your yes, the task shows
  **Waiting for your approval** and a **Review the request** button. See
  [Approvals and safety](approvals-and-safety.md).
- To stop, choose **Stop** on the task. The run pauses after the step in
  progress; **Continue work** picks it up again.

## 5. Review it

1. When the employee hands the task in, open **More > Approvals**. It appears
   under **Work to review**.
2. Read the summary, and choose **Read the full run** if you want detail.
3. Tick each criterion you have checked yourself. Criteria that already have
   passing evidence are ticked for you.
4. Choose **Mark verified and complete**, or **Send back** with what needs to
   change. See [Tasks and reviews](tasks-and-reviews.md).

## Useful keys

| Keys | What it does |
|---|---|
| Ctrl+K | Search screens and commands |
| Ctrl+N | New conversation (Model chat) |
| Ctrl+B | Collapse or expand the navigation |
| Ctrl+, | Open Settings |
| Ctrl+Shift+E | Engage the emergency stop |
| Esc | Stop the reply being generated, or close a dialog |

## Where your data is

Everything is stored on this computer, in the data folder shown on
**Settings** under **Safety and data**. API keys are kept in Windows Credential
Manager, never in the database. Make a backup early: see [Backups](backups.md).
