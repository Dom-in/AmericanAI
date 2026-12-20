---
name: design-handoff
description: Turn a finished screen design into a specification a developer can build without guessing, covering states, odd content, small screens, behaviour and words. Use when a design goes to development, when a developer keeps asking questions, or when the built result never matches the picture.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  display-name: "Design handoff"
  never: "Never fills a gap in the design with its own decision. Open points are listed as questions for the designer."
---

# Design handoff

A picture shows one screen, on one size, on its best day. This document adds the
rest.

## 1. Name things the way the code does

List the parts of the screen and match each to an existing component of the
project. Mark: **reuse**, **reuse with a change**, **new**. Use the project's
names for colours, spacing and text styles instead of measured values. A value
that is close to an existing one, such as 15 beside 16, is a question, not a new
value.

## 2. Every state

For each interactive part: normal, hover, keyboard focus, pressed, disabled with
its reason, loading, error, success. For the screen as a whole:

| State | What is shown | Words | Way onward |
|-------|---------------|-------|------------|
| First use, nothing there | | | |
| Loading, and after several seconds | | | |
| No results for this search | | | |
| Some parts failed | | | |
| No permission | | | |
| Offline | | | |

An empty cell is an open question.

## 3. Awkward content

Say what happens with: a name of 60 characters, a title in German or Finnish, a
language that runs right to left, 0, 1 and 10,000 items, a missing picture, a
very tall picture, a negative or very large amount, text at 200%. For each text:
wrap, cut with a way to read the rest, or scroll.

## 4. Sizes

Describe **what changes and why**, not three fixed pictures: "Below the width
where two cards fit, they stack. The filter becomes a button." State the smallest
supported width, what stays visible while scrolling, and what can scroll.

## 5. Behaviour

- Trigger, result, and what the person sees within a tenth of a second.
- Where keyboard focus goes after opening, closing, deleting and an error.
- Tab order when it differs from reading order. Accessible names for icon buttons.
- Motion: what moves, how long, and what happens with reduced motion.
- Which data may be old, and what happens if two people edit at once.

## 6. Acceptance list

Ten or fewer checks that a person can answer with yes or no: "With an empty list,
the button *Add the first one* is visible without scrolling."

## Hand over

Parts table, states, content rules, sizes, behaviour, final words as text and not
as a picture, acceptance list, and the **questions for the designer** at the top.
Say from which files or screenshots you worked and which screens you did not get.
