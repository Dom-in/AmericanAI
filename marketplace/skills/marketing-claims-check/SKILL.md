---
name: marketing-claims-check
description: Check every claim in an advert, web page, product description or post for whether it can be proved, and rewrite the ones that cannot. Use when marketing text is about to be published, especially with words such as best, free, guaranteed, proven or green, or with prices, comparisons and customer quotes.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: marketing-sales
  display-name: "Marketing claims check"
  never: "Never invents proof, customer quotes or figures, and never says that a text is legally cleared."
---

# Marketing claims check

Rules on advertising differ by country and sector. This check finds claims that
need proof or a specialist. It is not legal advice.

## 1. Pull out every claim

Read the headline, small print, pictures, buttons, star ratings and logos. A
picture can claim too: a before-and-after photo, a doctor's coat, a partner's
logo. List each claim as a reader would understand it, not as the writer meant it.

## 2. Sort and demand proof

| Kind | Example | What is needed |
|------|---------|----------------|
| Measurable | "Saves 5 hours a week" | Who measured it, how many, when, and the typical result, not the best one |
| Superlative | "The fastest", "No. 1" | Compared with whom, on what, at which date |
| Comparison | "Cheaper than X" | Same product and conditions, the current price with its date |
| Free | "Free" | Nothing to pay and no card, or the condition right beside the word |
| Price | "Was 99, now 49" | It really was sold at 99, recently and for long enough |
| Scarcity | "Only 3 left", a countdown | It is true, and does not restart |
| Quote or rating | "Changed my life" | A real person, their consent, their words, any payment stated |
| Guarantee | "Risk free" | The terms, and that they are honoured |
| Green | "Eco-friendly" | Which part, compared with what, which evidence |
| Health, money, safety | "Relieves pain", "earn 1,000 a week" | **Stop.** A specialist checks before publication |

Opinion such as "we think it is beautiful" needs no proof. "Experts agree" does.

## 3. Give each a verdict

- **Keep**: the proof was shown to you. Note where it is and its date.
- **Reword**: true in a narrower form. Write that form.
- **Remove**: no proof, or not true.
- **Specialist**: health, finance, children, legal rights, safety, competitions.

"The owner says so" is not proof. Put it down as "proof to be supplied by
`<name>`".

## 4. Reword without losing force

Concrete and modest beats big and empty.

- "The best booking tool" becomes "Booking tool used by 40 salons in Gdańsk", if
  that number can be shown.
- "Save hours" becomes "Reminders are sent for you, so you do not phone clients".
- "Free" becomes "Free for up to 3 projects. Paid plans from `<price>`".

Conditions that change the meaning stand next to the claim, in readable size, and
not behind a star or a link.

## 5. Report

First line: **can be published**, **after these changes**, or **not yet**.

| Claim, with its place | Kind | Proof seen | Verdict | New wording |
|-----------------------|------|------------|---------|-------------|

Then a list of proof to keep on file and a date to check again: prices, rankings
and comparisons grow old.
