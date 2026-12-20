---
name: api-compatibility-check
description: Check whether a change to an API, event, file format or library interface breaks the people and programs that already use it, and propose a compatible way to make it. Use when changing an endpoint, a response field, an error code, a webhook payload, a public function or a saved file format.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "API compatibility check"
  never: "Never declares a change safe for clients it has no knowledge of. Unknown clients are listed as unknown."
---

# API compatibility check

The contract is what clients can observe, not what the documentation says.

## 1. List who depends on it

Own front end, mobile versions already installed, other services, scripts,
partners, saved files and queued messages. Mark each as **can update with us**,
**updates later** or **unknown**. Only the first group allows a breaking change.

## 2. Compare old and new

Put both versions side by side and check every row:

| Area | Breaks clients | Usually safe |
|------|----------------|--------------|
| Request | New required field, tighter validation, removed or renamed field | New optional field with the old behaviour as default |
| Response | Removed, renamed or retyped field, a value that can now be null | New field, if clients ignore unknown ones |
| Choice lists | A new value returned to clients that handle a fixed set | A new value accepted as input |
| Errors | Different status or code for the same problem, success where there was an error | Better message text, if nobody parses it |
| Lists | New default order or page size, a limit where there was none | New optional filter |
| Meaning | Same field, different unit, time zone, rounding or inclusion of tax | None. Use a new name |
| Timing | Work moved to the background, so the result is not ready on return | Faster response |
| Retries | A repeated call now creates a second record | An idempotency key added as an option |

The "meaning" row causes the worst incidents because nothing fails visibly.

For messages and saved files check both directions: new code reading old data,
and old code reading new data during the rollout or after going back.

## 3. Prefer the additive path

1. Add the new field, endpoint or version beside the old one.
2. Serve both. Record which clients still use the old one.
3. Announce a date to the known clients, with an example of the change needed.
4. Remove the old one when the recorded use is zero or the owner accepts the
   remaining breakage in writing.

A new version number alone does not help if the old version stops working.

## 4. Guard it

Suggest a test that keeps a real old request and an old response as fixtures and
runs them against the new code. Name the fixture after the version it protects.

## Report

One line per change: **compatible**, **breaking** or **depends on clients we do
not know**. For each breaking one give the failing client, an example before and
after, and the additive alternative.
