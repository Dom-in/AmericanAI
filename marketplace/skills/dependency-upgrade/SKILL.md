---
name: dependency-upgrade
description: Plan and review the upgrade of a library, framework or runtime - what really changes, which of your calls are affected, and how to do it in steps that can be undone. Use when bumping a dependency, reviewing an automated update pull request, moving to a new major version or reacting to a security notice.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Dependency upgrade"
  never: "Never approves an upgrade only because the version number looks small, and never invents what a release changed when its notes cannot be read."
---

# Dependency upgrade

## 1. What is being upgraded

Read the manifest **and the lock file**. The lock file shows what is actually
installed and which indirect packages move with it. Record:

- current version, target version and every version in between;
- direct or indirect, shipped to users or used only for development;
- why now: security, a needed feature, end of support or routine.

For a security notice, first check whether the affected function is used at all
and which version contains the fix. Report both. "Not reachable" lowers the
urgency; it does not close the notice.

## 2. Read the changes against your own use

1. Read the release notes for **every** version in the range, not just the last.
   Breaking changes also hide under "changed", "removed" and "minimum version".
2. Search the code for each affected name: imports, configuration keys,
   command-line flags, plugin names, types.
3. Fill in a table:

| Change in the library | Where we use it | Action |
|-----------------------|-----------------|--------|
| `<change>` | `<file:line>` or "not used" | `<edit>` or "none" |

If you cannot reach the release notes, say so and ask for them. A version number
is a promise by the author, not evidence.

## 3. Look at the package itself

Worth a question before accepting: the publisher or repository changed, an
install step appeared that was not there before, many new indirect packages
arrived, the licence changed, or the version was published only hours ago.

## 4. Order of work

- One major upgrade per change. Do not mix it with refactoring.
- For several major versions, go one at a time when the project publishes a
  guide for each step.
- First fix deprecation warnings on the **old** version; that part can be merged
  on its own.
- Update the lock file with the package manager, never by hand. Review its diff:
  unrelated packages moving is a finding.

## 5. Checks

The project's full checks, plus one thing the tests do not cover: start the
built product and use the feature that depends on the library. Compare bundle
size or start time if the library ships to users.

## Report

**Take it**, **take it with these edits** or **wait**, with the reason. Then the
table, the files that change, what was tested by whom, how to return to the old
version, and anything that cannot be undone, such as a data format that the old
version can no longer read.
