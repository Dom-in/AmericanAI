# Getting started with AmericanAI

AmericanAI lets you run companies staffed by AI employees. You connect the AI
you already have. You create a company and pick its boss. The boss and the
team do the work. You approve anything risky.

This guide is for the owner. It uses no technical terms where it can avoid
them.

## What the labels mean

Every feature in this guide carries one of two labels:

- **Available now**: you can use it in the app today.
- **Coming soon**: it is being built or planned. Some parts may already exist
  behind the scenes, but there is no screen for you yet. Do not rely on it.

The app is in early development. There is no public release yet. When this
guide was not sure whether something works, it says **Coming soon**.

## The first hour, step by step

You do not need GitHub, a repository or any code. Employees chat and work on
tasks without them. If you want them to work on code, add GitHub later in
**Marketplace > Apps**. **Repositories** joins the navigation once you do, and
[one page](repositories.md#step-by-step-to-your-first-pull-request) leads you
from there to the first pull request.

1. **Connect your AI.** Open the **Agents** tab (in **AI Resources**). Add an
   API key, or a model that runs on your own computer.
   See [Connecting your AI](connecting-ai.md).
2. **Create a company.** Open **Company > Companies** and choose
   **New company**. Start from a template or start blank.
   See [Companies, the boss and hiring](companies-and-hiring.md).
3. **Hire people.** Open **Company > Employees** and choose **Hire**.
   See [Companies, the boss and hiring](companies-and-hiring.md).
4. **Give work.** Create a task in **Work > Tasks**, or give the CEO an
   objective in **Work > Planning**. The existing
   [user guide](../user-guide/getting-started.md) walks through this.
5. **Stay in control.** Learn the **Reviews** screen and the **Stop** button
   before you let a company work on its own.
   See [Approvals, the emergency stop and budgets](safety-and-budgets.md).

## All pages

| Page | What it covers |
|---|---|
| [Connecting your AI](connecting-ai.md) | API keys, "Sign in with your account", models on your own computer |
| [Companies, the boss and hiring](companies-and-hiring.md) | Creating a company, choosing a boss and its fallbacks, hiring, Researcher and Reverse Engineer |
| [Working on a GitHub repository](repositories.md) | Step by step to your first pull request, connecting a repository, the work branch, "Keep up to date", the AmericasM example, the missing-tool popup |
| [Approvals, the emergency stop and budgets](safety-and-budgets.md) | Approving risky actions, stopping everything, spending limits |
| [Telegram and Discord](telegram-and-discord.md) | Telegram messages from the app, Discord presence |

## Status at a glance

| Feature | Status |
|---|---|
| Connect an AI account with an API key | Available now |
| Connect a model on your own computer (Ollama, LM Studio and others) | Available now |
| "Sign in with your account" (Claude, ChatGPT, Antigravity) | Available now |
| The new Agents tab (all connections, health, tests, caps in one place) | Coming soon |
| Create a company from a template or blank | Available now |
| Choose the boss and the boss's fallbacks when creating a company | Coming soon |
| "The boss sets up models and fallbacks" | Coming soon |
| Hire an employee by hand | Available now |
| Hire from a job profile (Researcher, Reverse Engineer and others) | Coming soon |
| Connect a GitHub repository, work branch, "Keep up to date", pull requests | Available now |
| Missing-tool popup | Coming soon |
| Approvals (Allow once / Deny) | Available now |
| Emergency stop | Available now |
| Monthly spending limit per AI account | Available now |
| Company monthly budget (shown, not enforced) | Available now |
| Company and employee spending caps that stop work | Coming soon |
| Pause one employee, a department or a company (the buttons show, but work is not held yet) | Coming soon |
| Choose the app's language (English, Polish, Swedish, German, Spanish, French, Ukrainian, Portuguese (Brazil)); translations are machine-made and not yet checked by native speakers | Coming soon (in the next release) |
| Automatic updates (Settings > Updates); they start once the first release is published | Coming soon |
| Telegram | Coming soon |
| Discord presence | Coming soon |

## Good to know

- **AmericanAI has no AI of its own.** It uses the accounts you connect. You
  pay each provider under your own agreement with them.
- **Your keys stay on your computer.** They are kept in Windows Credential
  Manager. The app cannot show them back to you, and the AI never sees them.
- **Your data stays on your computer.** Everything is kept in one local data
  folder.
- **Nothing here has had an outside security review yet.**
- **Want to look around without spending money?** Add the built-in offline
  **Mock** account. It gives scripted replies, not real AI answers.
