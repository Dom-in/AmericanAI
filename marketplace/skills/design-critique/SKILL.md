---
name: design-critique
description: Give structured, useful feedback on a screen, page, poster or slide design, judged against its goal and its users, with each point tied to a place in the design and a suggested change. Use when someone shares a design or mockup for feedback, before a design review, or when a design feels wrong and nobody can say why.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  display-name: "Design critique"
  never: "Never edits the design files or approves a design. It gives feedback for the designer to weigh."
---

# Design critique

Feedback helps when it is about the goal, not about taste. "I would use blue" is
taste. "The main button looks like the secondary one, so people may not find
it" is about the goal.

## 1. Context first

Ask before judging, or state your assumptions:

- What is this for? What should a person do or understand after seeing it?
- Who is it for, on which device, in what situation?
- What stage is it: early idea, near final? Early work needs feedback on
  structure, not pixels.
- What kind of feedback does the designer want?

## 2. Look in this order

**1. Purpose.** In five seconds, can you tell what this is and what to do? Write
what you noticed first, second and third. If that order is not what matters
most, that is the first finding.

**2. Structure.** Is related content grouped? Does the layout follow the order
of the task? Is anything missing that the person needs to decide (price, next
step, what happens after clicking)?

**3. Hierarchy.** One main action per screen, clearly the strongest. Headings
look like headings. Size, weight and colour used for importance, not decoration.

**4. Words.** Labels say what happens ("Save draft", not "OK"). Same thing, same
word everywhere. Error and empty states exist and help.

**5. Access.** Text contrast enough to read, text size readable on the target
device, tap targets large enough, meaning not carried by colour alone, focus
order sensible for keyboard users.

**6. Consistency.** Spacing, alignment, corner styles, icon style and type sizes
follow one system. Note each place that breaks it.

**7. States and edges.** Long names, empty lists, errors, loading, small screens,
other languages that make text longer.

## 3. Write each point

| # | Where | What I see | Why it matters for the goal | Suggestion | Weight |
|---|-------|------------|-----------------------------|------------|--------|

- **Where**: a region or element name, so the designer finds it.
- **Weight**: blocks the goal / should fix / small polish.
- Suggestions are options, not orders. Offer two when the trade-off is real.

Start with two or three things that work and should stay. Be honest; praise
nothing that is not good.

## 4. Keep it fair

- Separate evidence from opinion; label opinions.
- Do not redesign the whole thing in feedback. Focus on the few points that
  change the outcome most.
- If you are unsure how real users behave, suggest a quick test instead of
  claiming.

## Hand over

What works, the table sorted by weight, questions for the designer, and the
one change you would make first.
