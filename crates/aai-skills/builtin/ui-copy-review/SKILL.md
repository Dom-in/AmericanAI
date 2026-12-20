---
name: ui-copy-review
description: Review the words in a user interface — labels, buttons, errors, empty states, confirmations — for clarity, consistency and tone, and propose concrete rewrites. Use when asked to review UI text, microcopy, error messages, onboarding wording or a screen's copy before release.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  never: "Never edits product files or translation files itself and never changes meaning the product team has not agreed. It returns a table of suggested rewrites."
---

# UI copy review

Interface text is read in a hurry, often by someone who is stuck. Each string
should say what will happen or what to do next, in the user's words.

## 1. Gather the strings in context

- Collect the strings with where they appear: screen, element, state
  (normal, loading, empty, error, success).
- A string judged without its screen is often judged wrong. Ask for a
  screenshot or description when the context is unclear.

## 2. Check each string

| Check | Good | Needs work |
|-------|------|-----------|
| Says what happens | "Delete project" | "OK" |
| Plain words | "Couldn't save. Check your connection and try again." | "Error 0x80004005" |
| Next step on errors | Says what to do | Only says something failed |
| Consistent terms | One word for one thing everywhere | "Workspace" here, "project" there |
| Button verbs match the result | "Send invite" opens nothing else | "Continue" that sends something |
| Destructive actions are explicit | "Delete 3 files" | "Are you sure?" |
| Empty states help | Say why it is empty and how to fill it | "No data" |
| Length | Fits the space in the longest supported language | Truncated in German or Polish |

Also note: sentence case versus title case used inconsistently, blame on the
user ("You entered an invalid…"), jokes in error messages, and jargon from
the code leaking into labels.

## 3. Translation readiness

- No sentences assembled from fragments; word order differs between languages.
- Placeholders are named (`{count} files`) and plurals are handled by the
  translation system, not by adding "s".
- Leave room: many languages run 30% longer than English.

## 4. Report

```markdown
| Screen / element | Current | Problem | Suggested | Priority |
|------------------|---------|---------|-----------|----------|
| Settings / Save button (error) | "Failed" | No cause, no next step | "Couldn't save your changes. Try again." | high |
```

Then a short list of terminology decisions the team should make once ("pick
one: workspace or project"). Priorities: **high** blocks or misleads users,
**medium** slows them, **low** is polish.
