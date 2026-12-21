# Official marketplace skills

Skills made by this project that the owner downloads from **Marketplace > Skills** and adds to one
company or one employee. They are not compiled into the app and nobody gets them by default. The app
contains only `marketplace/skills-index.json`; the text is downloaded from this repository, at a fixed
commit, when the owner clicks Download.

## One folder per skill

```text
marketplace/skills/<id>/SKILL.md          required
marketplace/skills/<id>/references/*.md   optional
marketplace/skills/<id>/README.md         optional, notes for maintainers
```

`<id>` is the skill's `name`: lowercase letters, digits and single hyphens.

```yaml
---
name: meeting-notes
description: What it does, in one or two sentences. Use when the user asks for ... or ...
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: productivity
  display-name: "Meeting notes"
  never: "Never sends anything. It writes a draft for you to check."
  requires-apps: "github"          # optional: app ids from crates/aai-app/data/apps.json
  network-hosts: "api.example.com" # optional: hosts it expects to use
allowed-tools: fs.read             # optional, see below
---
```

Categories: `productivity`, `documents`, `design`, `research`, `data-analytics`, `automation`,
`coding`, `marketing-sales`, `support`, `business-admin` (finance, HR, legal admin, operations),
`education`, `community` (Discord, games).

Rules, checked by the test `crates/aai-skills/tests/official_index.rs`:

- Original text only. Text files in UTF-8 with LF line endings, at most 32 KiB each and 10 per skill.
  No `scripts/` folder, programs or archives. File names use letters, digits, `.`, `_` and `-`.
- The front matter is valid in strict mode (only the keys above and `compatibility`), and the
  description contains "Use when".
- The instructions (everything below the front matter) are at most **7,500 bytes**. An employee gets
  about 2,500 tokens of one skill; the rest would be cut off.
- Put everything the employee needs in `SKILL.md`. Employees cannot open `references/` files yet.
- Ask for the fewest tools, best none. A skill without `allowed-tools` works with what the employee may
  already use. If it names a tool and the owner does not tick that tool in the review, the employee
  does not get the skill at all. Naming a tool never gives a permission.
- The scan finds nothing of medium severity or higher. It also looks for phrases that resemble
  attacks, such as telling the reader to ignore earlier rules, so reword those.
- The name is not used by a built-in skill (`crates/aai-skills/builtin/`).
- Every change to a published skill needs a higher `version`. Same version with other content is refused.

## The index

`marketplace/skills-index.json` is generated. Do not edit it by hand.

1. Commit the skill folders.
2. Run `AAI_WRITE_INDEX=1 cargo test -p aai-skills --test official_index --locked`.
3. Commit `marketplace/skills-index.json` and push. Both commits must be on GitHub.

Each entry names its own `commit`: the last one that changed that skill's folder. After a rebase the
commit ids are new, so run step 2 again. On a merge conflict in the index, take either side and run
step 2 again. Without the variable the same test only checks that index and folders match, as CI does.

```json
{
  "format": 1,
  "repository": "Dom-in/AmericanAI",
  "skills": [
    {
      "id": "meeting-notes",
      "name": "Meeting notes",
      "version": "1.0.0",
      "category": "productivity",
      "description": "... Use when ...",
      "never": "Never sends anything. ...",
      "license": "AGPL-3.0-only",
      "requires_apps": [],
      "tools": [],
      "network_hosts": [],
      "updated": "2026-12-20",
      "commit": "<40 hex>",
      "sha256": "<64 hex: content hash of the whole package>",
      "files": [{ "path": "SKILL.md", "size": 2100, "sha256": "<64 hex>" }]
    }
  ]
}
```

`sha256` is the package hash aai-skills uses for approvals: SHA-256 over the sorted list of path, size
and file hash. The app downloads
`https://raw.githubusercontent.com/<repository>/<commit>/marketplace/skills/<id>/<path>`, checks every
file and then the package, and refuses anything that differs. After that the skill goes through the
normal scan and review, and the owner approves it.
