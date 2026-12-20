# Skills

A skill is a folder with a `SKILL.md` file (YAML frontmatter and Markdown
instructions) that teaches an agent how to do something. `aai-skills` parses
and validates skills, bundles them into packages, and holds every package
from outside behind a review step before an agent can see it.

**Status: In progress.** The crate is uncommitted and was changing fast while
this was written: on the morning of 2026-12-17 its `lib.rs` was a one-line
placeholder; by the end of the day it declared a full module list and a
`SkillService`. Unit tests exist in the source files (about 58 when counted);
`tests/` holds only a `common` helper directory. **This document did not
compile or run the crate, and cannot say whether it builds.** Migration
`0017_skills.sql` is untracked. Nothing outside the crate uses it: the agent
runtime does not load skills, and the desktop's Skills and Marketplace
screens are placeholders. **No skill can be installed or used from the
application.**

What follows describes the source as read on that date.

## Rules stated in the crate

From [crates/aai-skills/src/lib.rs](../../crates/aai-skills/src/lib.rs):

- **Nothing is visible to an agent before approval.** Packages move through
  `Fetched -> Scanned -> PendingReview -> Approved | Rejected`.
- **Approval is bound to content.** It records the granted permissions (a
  subset of those requested) and a SHA-256 over the canonical file set.
  Installed files are re-hashed before content is served; a mismatch
  quarantines the package.
- **Updates are never silent.** A new version waits in review with a diff
  while the approved version keeps working. Rollback is one call.
- **Permissions are a ceiling the crate reports**; the tool layer is meant to
  enforce them. A package cannot grant itself anything.
- **Nothing is executed and no network is touched.** Scripts in a package are
  just files to this crate. Git and HTTP access go through a `Fetcher` trait
  the application must implement; `LocalFetcher` covers local folders.

## Parts

| Module | Role |
|--------|------|
| [skill.rs](../../crates/aai-skills/src/skill.rs) | `SKILL.md` model, parser, validator. `name` and `description` required; `license`, `compatibility`, `metadata`, `allowed-tools` optional. `ParseMode::Strict` follows the specification's reference validator; `ParseMode::Compatible` accepts what real skill folders contain |
| [manifest.rs](../../crates/aai-skills/src/manifest.rs) | Package manifest `aai-package.toml`: id, version, publisher, contents, requested permissions. A manifest is a request shown to the owner; it grants nothing |
| [ingest.rs](../../crates/aai-skills/src/ingest.rs) | `extract_zip`, `copy_folder`: write only regular files at validated relative paths; stop at size, count or compression-ratio limits |
| [paths.rs](../../crates/aai-skills/src/paths.rs) | `normalize_relative` (lexical, Windows rules on every OS) and `read_within` (re-checks on the filesystem for symlinks and junctions) |
| [inventory.rs](../../crates/aai-skills/src/inventory.rs) | One SHA-256 over the sorted (path, size, file hash) list; the identity an approval refers to |
| [signature.rs](../../crates/aai-skills/src/signature.rs) | Optional detached publisher signature `aai-package.sig`. Keeps "valid for the key it names" apart from "the owner trusts that key" |
| [scan.rs](../../crates/aai-skills/src/scan.rs) | Static scan before review. Structural checks (scripts and executables present, files the manifest omits, odd names, undeclared permissions) are exact; text checks for prompt-injection-like phrases are heuristics, by the module's own description, with false positives and misses |
| [catalog.rs](../../crates/aai-skills/src/catalog.rs) | The one-line-per-skill listing for an agent's prompt, within a token budget |
| [fetch.rs](../../crates/aai-skills/src/fetch.rs) | Package sources and index format; the `Fetcher` boundary |
| [service/](../../crates/aai-skills/src/service/) | `SkillService` |
| [store.rs](../../crates/aai-skills/src/store.rs) | SQL for the `skill_*` tables |

## `SkillService` methods seen

| Area | Methods |
|------|---------|
| Install pipeline | `stage_folder`, `stage_archive`, `stage`, `rescan`, `pending_reviews`, `review`, `approve`, `reject`, `rollback`, `uninstall`, `set_package_enabled` |
| Integrity | `verify_package`, `verify_all` |
| Publishers | `trust_publisher`, `revoke_publisher`, `trusted_publishers`, `publisher_status` |
| Assignment | `assign`, `unassign`, `assignments`, `effective_skills`, `granted_permissions`, `allowed_tools_for` |
| Use by an agent (progressive disclosure) | `catalog_for` (names and descriptions), `load_for` (full instructions on demand), `read_file` (one bundled file, path-checked and size-capped), `usage` |
| Sources | `add_source`, `sources`, `set_source_enabled`, `remove_source`, `available`, `refresh`, `stage_available` |
| Official downloads | `official_index`, `stage_official`, `keep_moved_builtin` (see `marketplace/README.md`) |
| Other | `install_builtin_skills`, `audit_log` |

Tables (migration `0017`): `skill_packages`, `skill_package_versions`,
`skills`, `skill_assignments`, `skill_usage`, `skill_sources`,
`skill_source_packages`, `skill_trusted_publishers`, `skill_audit`.

## Relationship to the organisation's "skills"

`EmployeeProfile::skills` in `aai-org` is a list of free-text strings matched
against a task's `required_skills` by the scheduler. It has no connection to
skill packages. The same word names two different things.

## Not built

- Any use by an agent: the runtime builds its prompt from run state only, and
  nothing calls `catalog_for` or `load_for`.
- Enforcement of a skill's permission ceiling. The crate reports it; neither
  `aai-tools` nor the workforce adapter reads it.
- A network `Fetcher` (git or HTTP). Only local folders can be a source.
- Any marketplace service: no hosted catalogue, publishing or payment.
- UI for review and approval.
- Integration tests.

## Open questions for integration

- `allowed-tools` in `SKILL.md` and the permissions in `aai-package.toml`
  form a third tool vocabulary, beside the organisation's tool ids and the
  gatekeeper's permissions ([../agents/TOOLS.md](../agents/TOOLS.md)).
- Scripts bundled with a skill are inert here. Running one would go through
  `shell.run` and the gatekeeper, and nothing connects the two.
- The scan's text checks are heuristics. An approval decision should not rest
  on a clean scan.
