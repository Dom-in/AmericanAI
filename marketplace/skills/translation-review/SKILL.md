---
name: translation-review
description: Check a translation against its source for changed meaning, broken placeholders, wrong numbers and text that does not fit, before it goes into a product, website or document. Use when a translation was made by a person or a machine and somebody must decide whether it can be published.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: documents
  display-name: "Translation review"
  never: "Never certifies a translation as official or legally valid, and says when its command of a language is too weak to judge it."
---

# Translation review

Read the source first, then the translation. Reading the translation alone only
shows whether it sounds good.

## 1. Set the frame

Language **and** region, audience, formal or informal address, where the text
appears, and the list of fixed terms and names that are not translated. If there
is no term list, start one from the first page.

State how well you can judge this language. For a small or unfamiliar one, limit
yourself to the mechanical checks in step 2 and ask for a native reader.

## 2. Mechanical checks, every line

- [ ] Nothing missing, nothing added, nothing left in the source language.
- [ ] Placeholders such as `{name}`, `%d`, `<b>` are all present, unchanged, and in
      a sensible place in the sentence.
- [ ] Numbers, dates, phone numbers, amounts and links match. Formats suit the
      region: `1,234.50` and `1.234,50`.
- [ ] Plural forms: Polish, Russian, Arabic and others need more than two. A fixed
      "{n} files" is wrong there.
- [ ] Sentences glued together from pieces, which break when word order changes.
- [ ] Buttons and menus fit. Allow about a third more room than English, and more
      for very short labels.
- [ ] Names of buttons in the help text match the buttons in the product.

## 3. Meaning

Look for: negation lost, "must" turned into "can", a changed subject, a tense that
turns a plan into a fact, false friends, idioms taken literally, and a word with
two meanings translated with the wrong one. "Order", "free", "account" and
"charge" are typical. A short label needs its screen: "Open" can be a command or
a state.

## 4. Voice

Does it read as if written in that language? Is the form of address the same
throughout? Are gendered forms handled as the product does elsewhere? Mark these
as **style** and do not mix them with errors.

## 5. Report

| Place | Source | Translation | Problem | Type | Suggestion |
|-------|--------|-------------|---------|------|------------|

Types: **critical** (wrong meaning, safety, money, broken placeholder),
**error**, **style**. Add a word-for-word back-translation in critical rows so
that someone without the language can follow.

First line: **publish**, **publish after the critical and error rows are fixed**,
or **translate again**. Then how much you checked, all of it or a sample, and what
a native reader still has to confirm. Medical, legal and safety texts always need
a qualified human translator; say so.
