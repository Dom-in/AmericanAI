---
name: form-review
description: Review a sign-up, checkout, contact or application form and cut it to what is needed, then fix its labels, order, errors and recovery. Use when designing a form, when people abandon one, or when the answers that arrive are incomplete or wrong.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  display-name: "Form review"
  never: "Never claims a change will raise completion by a given amount, and never removes a field the business or the law may need without asking."
---

# Form review

## 1. Justify every field

| Field | Who uses the answer | For what | If we did not ask? | Verdict |
|-------|---------------------|----------|--------------------|---------|

Verdicts: **keep**, **make optional**, **ask later**, **work it out**, **drop**.
"Might be useful" is drop. Ask the owner about fields needed for tax, age, safety
or delivery. Personal data that is never collected cannot leak.

## 2. Order and layout

- Easy and expected first; sensitive ones such as phone or payment near the end,
  after the person has seen what they get.
- One column. Two short related fields may share a row.
- Show what will be needed before the start if it must be fetched, such as a
  document number.
- Several pages only when each is a clear topic. Show progress truthfully and
  keep answers when going back.

## 3. Each field

- A visible label above the field. Grey text inside disappears on typing and is
  not a label.
- Mark the rarer kind: "(optional)" if most are required.
- State the rule before the mistake: "At least 12 characters".
- The right keyboard on phones, and the browser's own autofill names such as
  `email`, `postal-code`, `one-time-code`.
- Accept what people type. Spaces in card numbers, `+48`, capitals in an email
  address: clean them up yourself.
- Names: one field, any length, accents, hyphens, a single word. Addresses: do
  not force a state or a postal code pattern on other countries.
- Up to about five choices: show them all. Include "other" or "none" if real.
- No box is ticked beforehand for marketing or extra cost.

## 4. Errors

- Check a field when the person leaves it, not at the first character.
- After sending, keep **everything** they typed, move to the first error, and
  list all errors together.
- Say what to do: "Enter the date as day, month, year, for example 4 2 1990",
  not "Invalid input". Never with colour alone.
- Prevent double sending, and say what happened after a lost connection.

## 5. After sending

Say what happens next, when, by whom, and how to correct a mistake. "Thank you"
alone makes people send it again.

## Test it

Fill it in yourself on a phone with: a one-letter surname, a foreign address, a
pasted email with a trailing space, the back button halfway, the keyboard only,
and 200% zoom. Mark what you could not try as not tested.

## Report

Fields before and after, the table, the problems in the order in which people
meet them, the new wording ready to paste, and one number to watch, such as
started against finished per field.
