---
name: api-reference-writer
description: Write reference documentation for an HTTP API, library or command-line tool from its code or specification, with one tested example per call and every error a caller can get. Use when documenting a new endpoint or function, when the docs and the code disagree, or when people keep asking how to call something.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "API reference writer"
  never: "Never publishes the docs, never invents a parameter, limit or error the code does not have, and never puts real keys or customer data in examples."
---

# API reference writer

The code is the truth. Old docs, comments and tickets are hints to check against
it. Where they disagree, write what the code does and list the difference for
the owner.

## 1. Collect before writing

For each call, fill in from the code or the specification:

| Item | Value | Where it came from |
|------|-------|--------------------|
| Name, method and path (or signature) | | `file:line` |
| Who may call it: sign-in, role, scope | | |
| Every input: name, type, required, default, allowed values | | |
| The answer on success: shape, status code, an example | | |
| Every error: code, when it happens, what the caller should do | | |
| Limits: size, rate, page length, time-out | | |
| Side effects: what it changes, sends or charges | | |
| Safe to repeat? Same request twice gives what? | | |

If a cell cannot be filled from the code, write `[unknown: ...]`. Do not fill
it from how such APIs usually behave.

## 2. One page per call, always in this order

1. **One sentence**: what it does, in the caller's words. "Creates an invoice
   draft", not "Invoice POST handler".
2. **Request**: method and path or signature, then a table of inputs. Mark
   required inputs and units (seconds or milliseconds, cents or units).
3. **Example**: the smallest request that works, then the real answer to it.
   Use obviously fake values: `acme-test`, `0000`, `example.com`. Placeholders
   for secrets look like `<your API key>`.
4. **Errors**: a table of code, meaning, and what to do next. Include the errors
   that come from shared layers, such as sign-in failed or too many requests.
5. **Notes**: ordering, paging, time zones, what is eventually consistent,
   what is deprecated and its replacement.

## 3. Examples that work

- Each example is copied from a real run or a test, not typed from memory. Say
  which test or run it came from.
- If you cannot run it, mark it `untested` in the draft so a person runs it.
- Show the full answer once. Shorten later answers with a comment, never by
  dropping fields silently.
- Give the example in the language most callers use; one more is fine, five is
  noise.

## 4. Words

- Same word for the same thing on every page. Pick "workspace" or "project",
  not both.
- Write "must" for rules the server enforces and "should" only for advice.
- Never write "simply" or "just". If it were simple they would not be reading.
- Dates as `2026-03-01T14:00:00Z`, with the time zone.

## 5. Changes and versions

When the call changed: say since which version, what changed and what an old
caller must do. Removed items stay listed as removed, with the date, for at
least one release.

## 6. Check

- [ ] Every input in the code is documented, and nothing documented is missing
      from the code.
- [ ] Every error the code can return is in the table.
- [ ] Every example is tested or marked `untested`.
- [ ] No real keys, tokens, email addresses or customer names.
- [ ] A newcomer can make the first successful call from this page alone.

## Hand over

The pages, the list of differences between old docs and code, the `[unknown]`
items with the question for each, and the examples still marked `untested`.
