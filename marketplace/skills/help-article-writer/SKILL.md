---
name: help-article-writer
description: Turn a question customers keep asking into a help center article that solves it in steps, with the exact names of buttons and a fix for each way it can go wrong. Use when the same support question keeps coming back, a feature is new or changed, or an existing help article does not stop the tickets.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: support
  display-name: "Help article writer"
  never: "Never publishes the article or changes the help center, and never describes a screen or setting it has not seen confirmed."
---

# Help article writer

## 1. Start from the questions

Collect 5 to 20 real tickets or chat messages about the topic. Note:

- the words customers use for the problem (these go in the title, not the
  company's internal names);
- what they tried before writing;
- the answers support gave that worked.

Remove names, emails and order numbers from anything you quote.

## 2. Confirm the steps

The steps must match the product as it is today. Get them from a person who
just did it, from current screenshots, or from the product's own docs. Write
down the plan, role or platform they apply to. If something is not confirmed,
mark it `[confirm: ...]`.

## 3. Structure

**Title**: the task or problem in the customer's words. "Change the email on
your account", not "Account email management".

**First lines**: who this is for and what they will have at the end. If there is
a requirement, such as an admin role or a paid plan, say so here, before the
steps.

**Steps**:
1. One action per step, starting with the verb.
2. Button and menu names exactly as on screen, in bold: **Settings** >
   **Billing**.
3. After a step that changes the screen, say what they should now see.
4. Different paths for phone, desktop or plan: separate short sections, not
   "if ... then ..." in every step.

**If it did not work**: the two to four most common failures from the tickets,
each with its cause and fix.

**Related**: at most three links to articles a reader is likely to need next.

## 4. Style

- Short sentences. "You" for the reader.
- No blame: "If the code has expired" rather than "If you waited too long".
- Screenshots only where a place is hard to find; each with alt text. Note that
  they need updating when the screen changes.
- Never ask readers for their sign-in details or full card numbers. Say how
  support will confirm who they are instead.

## 5. Check

- [ ] A new customer can finish the task with only this page.
- [ ] Every button name is confirmed or marked.
- [ ] The failures cover what the tickets show.
- [ ] Search words customers use appear in the title or first lines.
- [ ] No personal data from tickets.

## 6. Measure

Suggest how to tell if it worked: fewer tickets on this topic over the next
month, or the help center's "was this helpful" answers. Do not promise a
number.

## Hand over

The article, the `[confirm]` items with who can answer them, screenshots
needed, and tickets that showed a product problem no article can fix.
