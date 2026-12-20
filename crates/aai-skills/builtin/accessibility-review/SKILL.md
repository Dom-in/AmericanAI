---
name: accessibility-review
description: Review a screen, component or page for accessibility problems — keyboard use, focus, names and roles, contrast, motion, forms and errors — and report each with its impact and a fix. Use when asked for an accessibility check, a WCAG review, keyboard or screen-reader testing notes, or before shipping a new screen.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  never: "Never claims a screen is compliant or certified. It reports what it checked and found; a full audit needs testing with assistive technology and real users."
---

# Accessibility review

The aim is that people using a keyboard, a screen reader, zoom, or reduced
motion can do everything others can. Report concrete problems with fixes, and
be clear about what you could and could not check.

## 1. Say what you are reviewing

Name the screen or component, the states covered (empty, loading, error,
dialog open) and how you reviewed it: source code, screenshots, a running
build. Reviewing code alone cannot confirm contrast or reading order on screen.

## 2. Checks

**Keyboard**
- Every interactive element is reachable with Tab and works with Enter/Space.
- Focus order follows the visual order. Focus is always visible.
- Dialogs move focus in, keep it inside while open and return it on close.
- No keyboard trap; Escape closes overlays.

**Names, roles and states**
- Buttons and links have an accessible name that says what they do ("Delete
  invoice", not "icon").
- Native elements are used where possible (`button`, `a`, `input`) instead of
  clickable `div`s.
- Toggles, tabs and expanders expose their state (`aria-pressed`,
  `aria-selected`, `aria-expanded`).
- Images that carry meaning have text alternatives; decorative ones are hidden.

**Forms and errors**
- Every field has a visible label tied to it.
- Errors say what is wrong and how to fix it, are linked to the field, and
  are announced (for example through a live region).
- Required fields are marked in text, not only by colour.

**Visual**
- Text contrast at least 4.5:1 (3:1 for large text and for UI component
  edges). Information is never carried by colour alone.
- Content works at 200% zoom and at narrow widths without loss.
- Motion respects the reduced-motion setting; nothing flashes more than three
  times a second.

**Structure**
- One main heading; headings in order. Landmarks for main regions.
- Status messages ("Saved") reach screen readers without moving focus.

## 3. Report

```markdown
| # | Where | Problem | Who is affected | Guideline | Fix | Severity |
|---|-------|---------|-----------------|-----------|-----|----------|
| 1 | Invoice list / delete icon | Button has no accessible name | Screen-reader users | WCAG 4.1.2 | Add aria-label="Delete invoice <number>" | high |
```

Severity: **high** blocks a task, **medium** makes it much harder, **low** is
friction. End with "Not checked" — what needs manual testing with a screen
reader, magnifier or real users.
