# aai-skills

Skills and marketplace packages for AmericanAI.

A **skill** is packaged expertise in the open Agent Skills format: a folder with a `SKILL.md`
(YAML frontmatter and Markdown instructions) and optional reference files, assets and scripts.
A **package** bundles skills and template files with a manifest that says what it contains and
which permissions it asks for.

Everything that arrives from outside is treated as untrusted until the user has reviewed it:

- Nothing from a package is visible to any agent before the user approves it.
- Approval records exactly which permissions were granted and the hash of the content approved.
- Installed files are re-hashed before content is served; a mismatch quarantines the package.
- Updates wait in review with a diff while the approved version keeps working.
- This crate never executes a package file and never opens a network connection.

## Agent Skills format: what was verified

Verified on **2026-12-18** against the primary sources below. Nothing in this section is from memory.

| Source | What it settled |
|---|---|
| <https://agentskills.io/specification> | Frontmatter fields and constraints, directory layout, progressive disclosure, file references |
| <https://raw.githubusercontent.com/agentskills/agentskills/main/skills-ref/src/skills_ref/validator.py> | How the reference validator applies the rules, and its exact limits |
| <https://raw.githubusercontent.com/agentskills/agentskills/main/skills-ref/src/skills_ref/parser.py> | File lookup, frontmatter splitting, post-processing of fields |
| <https://agentskills.io/client-implementation/adding-skills-support> | What clients are asked to do: lenient loading, catalogue, activation, trust |

Facts, as verified:

- **Layout.** A skill is a directory containing at minimum `SKILL.md`. `scripts/` (executable code),
  `references/` (documentation loaded on demand) and `assets/` (templates, images, data) are optional
  conventions; any other files and directories are allowed.
- **`SKILL.md`.** YAML frontmatter between `---` lines, then a Markdown body with no format restrictions.
- **Frontmatter fields.**

  | Field | Required | Constraint |
  |---|---|---|
  | `name` | yes | 1-64 characters; lowercase letters, digits and hyphens; no leading, trailing or consecutive hyphens; must match the parent directory name |
  | `description` | yes | 1-1024 characters; what the skill does and when to use it |
  | `license` | no | licence name or a reference to a bundled licence file |
  | `compatibility` | no | 1-500 characters when present |
  | `metadata` | no | map of string keys to string values |
  | `allowed-tools` | no | space-separated string of pre-approved tools, e.g. `Bash(git:*) Bash(jq:*) Read`; marked **experimental** |

- **Reference validator behaviour.** Allowed fields are exactly those six; any other key is an error.
  "Letters and digits" is implemented with Unicode `isalnum()` after NFKC normalisation, so non-ASCII
  lowercase names pass. `license`, `allowed-tools` and `metadata` values are not validated. The
  parser prefers `SKILL.md` and also accepts `skill.md`, and stringifies metadata keys and values.
- **Progressive disclosure.** Three tiers: metadata (name and description, about 50-100 tokens per
  skill, loaded at start), instructions (the `SKILL.md` body, recommended under 5000 tokens, loaded
  on activation), resources (bundled files, loaded only when needed). Keep `SKILL.md` under 500
  lines; reference files by paths relative to the skill root, one level deep.
- **Client guidance.** Load leniently: warn but load when the name does not match the directory or
  breaks the naming rules; skip only when the description is missing or the YAML cannot be parsed;
  retry YAML that fails because of an unquoted colon. Hide skills the agent may not use rather than
  listing and refusing them. Omit the catalogue entirely when there are no skills. Skills from
  untrusted places should be gated on a trust decision.

### How this crate applies it

`skill::parse_skill_md` has two modes.

- `ParseMode::Strict` is the specification as its reference validator enforces it. The built-in
  skills are tested in this mode.
- `ParseMode::Compatible` is used for installing, following the client guidance. It accepts and
  reports as warnings: frontmatter keys outside the specification (kept in `SkillMeta::extra`),
  non-string `metadata` values, a YAML list for `allowed-tools`, a name that breaks the naming
  rules or differs from the directory, a definition file named `skill.md`, and single-line values
  with an unquoted `: `. Warnings appear as informational findings on the review screen.

Still errors in both modes: no frontmatter, unparseable YAML, missing or empty `name` or
`description`, `description` over 1024 characters, `compatibility` over 500, wrong value types,
and a name that cannot safely be a directory name (path separators, `..`, a Windows device name,
control characters, over 200 characters).

Two deliberate differences from the reference implementation:

- Names are not NFKC-normalised. The name is used as written.
- `allowed-tools` is split on whitespace and commas **outside parentheses**, so `Bash(git add:*)` is
  one tool. The specification says "space-separated" but its own example relies on parenthesised patterns.

`allowed-tools` is only ever a request here. See [Permissions](#permissions).

## Progressive disclosure API

| Call | Returns | Cost |
|---|---|---|
| `catalog_for(&ScopeSet, token_budget)` | one line per effective skill | tens of tokens per skill |
| `load_for(&ScopeSet, name, caller)` / `load(&SkillRef, caller)` | the instructions, the list of bundled files, the allowed tools | the skill body |
| `read_file(&SkillRef, relative_path)` | one bundled file | that file |

**Catalogue.** Deterministic order (skill name, then package id). Never exceeds the budget:
descriptions are shortened uniformly first (400, 240, 140, then 80 characters); if the list still
does not fit, skills are dropped from the end and reported in `Catalog::omitted`; if not even the
header fits the text is empty. Descriptions are flattened to one line so an entry cannot add lines to
the prompt. Two visible skills with the same name are shown as `package/name`. The catalogue is
built from what was recorded at review time, not from disk.

The default token counter, `estimate_tokens`, is one token per three UTF-8 bytes rounded up. That is
an estimate that runs high for English prose; it is not a tokenizer. For an exact budget pass the
model's own counter to `catalog_for_with`.

**Reading files.** `read_file` cannot leave the skill directory:

- lexical checks on every platform: no absolute paths (`/x`, `\x`, UNC, `\\?\`, `\\.\`), no `:`
  (drive letters and NTFS alternate data streams), no `..`, no empty components, no component ending
  in `.` or a space, no control characters, no wildcard or look-alike separator characters, no Windows
  device names (`NUL`, `CON`, `COM1`, `nul.txt`, ...), bounded length and depth;
- the path must name a file in the approved inventory;
- every component is checked on disk for symbolic links, junctions and other reparse points, then
  both ends are canonicalised and compared;
- size is capped (`Limits::max_read_bytes`, 1 MiB by default) on bytes actually read;
- the bytes returned must hash to the value recorded at approval.

Hard links are not detected. Creating one needs write access to the data directory, and the content
hash check still applies to whatever is read.

**Relevance.** `rank(&ScopeSet, task, limit)` scores skills by shared word stems between the task
and each skill's name and description, weighting rarer terms and name matches higher. It has no
understanding of meaning: synonyms, paraphrases and other languages do not match, and a
keyword-stuffed description ranks well regardless of quality. Use it to shortlist; let the model
choose from the catalogue.

Not in this crate, by design: remembering which skills are already in a conversation, and protecting
skill text from context compaction. Those belong to the runtime.

## Packages

A package is a folder or `.zip` with `aai-package.toml` at its root. Only zip archives are read
(stored or deflate; no encryption).

```toml
format = 1
id = "acme.code-tools"          # lowercase ASCII letters, digits, '.', '-', '_'
name = "Acme code tools"
version = "1.2.0"               # semantic version, at most 64 characters
publisher = "Acme Ltd"          # self-declared; see Signatures
license = "MIT"
description = "Review helpers."
homepage = "https://example.com" # optional

[contents]                       # paths relative to the package root
skills = ["skills/code-review"]  # directories holding a SKILL.md
role_templates = ["roles/reviewer.json"]
company_templates = []
workflow_templates = []
prompt_packs = ["prompts/pack.md"]

[permissions]                    # a request, never a grant
tools = ["fs.read", "Bash(git:*)"]
network_hosts = ["api.github.com", "*.example.com"]
scripts = false                  # true if the package ships scripts it expects to be run

[[permissions.filesystem]]
path = "workspace"               # a label the tool layer interprets
access = "read"                  # read | write
```

Unknown keys are rejected. Ids starting with `americanai.` are reserved for built-in content.

**Agent profiles.** A role template whose JSON says `"kind": "americanai.agent"` is an agent profile
for the Marketplace's Agents tab (format and validation: `aai_jobs::market`). The scan reports a tool an
agent asks for that the manifest does not request (medium) and any key that would pick a model,
provider or price (high): an agent package names a model class only. Listings carry the agent files
in `ListingDetails::agents` (index entries may list names under `agents`).
Role, company and workflow templates are JSON files that this crate stores, hashes and serves as
opaque bytes (`list_contents`, `read_content`); it does not depend on `aai-org` and does not
validate their shape beyond "parses as JSON" (a finding if not).

**Bare skill folders.** A folder or zip with a `SKILL.md` and no manifest installs as a single-skill
package with inferred metadata: id `local.<skill name>`, publisher from `metadata.author`, licence
from `license`, requested tools from `allowed-tools`, `scripts = true` if it has a `scripts/`
directory. Its version is `metadata.version` if that reads as a version (else `0.0.0`) with
`+sha.<first 12 hex of the content hash>` appended, so changed content is always a different version
and goes back through review. A zip that wraps everything in one top-level folder is unwrapped.

## Install pipeline

```text
Fetched -> Scanned -> PendingReview -> Approved -> Superseded      (kept for rollback)
                                    \-> Rejected
                    Approved | Superseded | PendingReview -> Quarantined
```

`VersionState` is stored per fetched version. `PackageStatus` is derived per package: `Fetched`,
`Scanned`, `PendingReview`, `Installed`, `Disabled`, `UpdateAvailable`, `Quarantined`, `Rejected`.

1. **Fetch.** `stage_folder`, `stage_archive`, `stage(locator, fetcher)` or
   `stage_available(source, id, version, fetcher)`. Content is copied or extracted into a private
   staging directory under hard limits enforced on bytes actually produced: archive size 32 MiB,
   unpacked total 64 MiB, single file 16 MiB, 2000 entries, compression ratio 100:1 per entry and
   overall once past 1 MiB. Crossing a limit aborts, leaves nothing staged and records
   `package_refused`. Unsafe archive paths, symbolic links, junctions and duplicate paths are not
   written and become findings. Version-control directories are not copied.
2. **Scan.** See below.
3. **Pending review.** `review(id, version)` returns the manifest, file inventory, findings,
   requested permissions, diff (for updates) and publisher verification.
4. **Decision.** `approve(id, version, Approval { content_hash, granted, approved_by,
   acknowledge_findings })` or `reject(id, version, reason)`.

Approval fails if `granted` contains anything not requested (`PermissionNotRequested`), if the hash
is not the one staged (`Conflict`), if there are findings at high or critical severity and
`acknowledge_findings` is false (`ReviewRequired`), or if the staged files no longer hash to the
recorded value (the version is quarantined).

**Integrity.** The content hash is SHA-256 over the sorted list of `(path, size, file SHA-256)` of
every file except the detached signature. `load`, `load_for`, `read_file`, `list_files`,
`list_contents`, `read_content` and `verify_package` re-inventory the installed directory and
compare. Any difference (changed, added or removed file, or a link planted in the tree) marks the
version `Quarantined`, writes a `package_quarantined` audit entry and event, and returns
`SkillError::Quarantined`. Quarantine does not lift by itself, even if the files are put back:
fetch and review again, roll back, or uninstall.

**Updates.** A different version of an installed package goes to `PendingReview` with a
`PackageDiff`: files added, removed and changed, skills added and removed, permissions newly
requested and no longer requested, publisher-name and signing-key changes, a downgrade flag and a
one-paragraph summary. The installed version keeps being served until the new one is approved.
The same version number with different content is refused. `restore(id, RestoreRequest)` makes any
kept earlier approved version the installed one again, together with the permissions that were
granted to *it*, after verifying its files. The request names the content hash and the permissions
the person was shown; anything else is refused. `rollback(id)` does the same for the previous
version. The installed version and up to `KEPT_VERSIONS` (5) earlier approved ones are kept on disk.
Built-in packages follow the application's version and cannot be restored.

**Uninstall.** `uninstall(id)` deletes the package's rows (versions, skills, assignments, usage) and
its directory. Built-in packages can be disabled, not uninstalled.

## Static scan

The scan reads files; it executes nothing. Every report carries `HEURISTIC_NOTICE`.

Exact, structural checks:

- scripts (by extension, by location under `scripts/`, by a `#!` first line) and native executables
  (by extension and by MZ, ELF and Mach-O headers);
- archive problems, as above;
- files the manifest does not declare (root `README`, `LICENSE`, `NOTICE`, `CHANGELOG` excepted);
- hidden files, invisible or direction-changing characters in file names, non-ASCII names, document-like
  double extensions (`report.pdf.exe`);
- a skill asking for a tool its manifest does not request; scripts present without `scripts = true`;
  requests for every tool or every host;
- a signature file that does not verify; templates that are not valid JSON.

Heuristic text checks, by phrase matching on each line of every UTF-8 file up to 1 MiB:
instructions to disregard existing instructions, attempts to redefine the agent's role, attempts to
switch off approvals or claim wider permissions, directions towards credentials and secrets,
instructions to send data out, instructions to hide things from people, download-and-run and
decode-and-run patterns, invisible characters in text, and HTML comments in Markdown.

**Limits of the heuristics, stated plainly.** They match known English phrasing. Rewording,
translation, encoding, splitting an instruction across lines, or putting it in an image all get
past them (the test suite contains a reworded example that is deliberately not caught). They also
flag legitimate security documentation. A clean scan is not evidence that a package is safe, and
no API in this crate says it is. The scan informs the reviewer; the user decides.

## Permissions

`Permissions` has four parts: `tools`, `network_hosts`, `filesystem` scopes and `scripts`.

- A manifest *requests*. An approval *grants* any subset. Nothing else creates a grant.
- `allowed_tools_for(&SkillRef)` reports the skill's own `allowed-tools` request intersected with its
  package's grant, plus the package-level network, filesystem and scripts grants. A granted bare
  tool name covers a narrower pattern (`Bash` covers `Bash(git:*)`), never the reverse.
- For a package that is not installed, approved and enabled the answer is empty.

**This crate only reports.** Enforcement belongs to the tool layer, outside the model, which may
apply stricter policy of its own. The network grant is enforced there: while a third-party skill is
in a run, every network tool call (and every redirect hop) must go to a host its package was
granted (`aai_tools::NetworkScope`, wired by `aai_workforce::SkillPreparer`). Anything else is held
for a person's one-time approval, or refused when nobody can answer. A package granted no hosts
gets no network. Only a person can grant network hosts. Skill text cannot change a grant: grants live in the database and
are written only by `approve`.

## Signatures

Optional. A package may carry `aai-package.sig` at its root:

```json
{ "algorithm": "ed25519", "public_key": "<64 hex>", "signature": "<128 hex>" }
```

The signature covers the bytes `aai-package-signature-v1\n<id>\n<version>\n<content hash>\n`.
Verification uses `ed25519-dalek` in strict mode and is tested against an RFC 8032 vector.

Two questions are kept apart:

- `SignatureState` (`Unsigned`, `Invalid`, `Valid`) is the mathematics only. Anyone can make a key
  and sign a package.
- `PublisherVerification` is what to show. It is `Verified` only for a valid signature from a key
  the user added with `trust_publisher(name, key)`, and it carries the name the *user* gave the key,
  not the name the package claims. Everything else is `Unverified` with a reason.

There is no key distribution, revocation list or certificate chain. Trusting a key is a manual act.
`SignatureVerifier` is a trait so the application can supply another implementation.

## Assignment and usage

A skill is effective for an employee when its package is installed, approved and enabled, and the
most specific assignment that applies says "enabled". Specificity is employee, then department,
then company, then global. If two assignments at the same level disagree, "disabled" wins. No
applicable assignment means not effective: installing a package gives nobody its skills.

`assign(&SkillRef, &Scope, enabled)`, `unassign`, `assignments`, `effective_skills(&ScopeSet)`.
Scope ids are opaque strings. `usage(&SkillRef)` returns times loaded and last used, in total and
per caller, recorded when `load` or `load_for` is given a caller id.

## Saved tests

`add_test`, `update_test`, `delete_test` and `tests` keep typical requests for a skill, each with
texts a good answer contains. A test belongs to the package, so it is tried again after an update or
a restore. This crate never starts work: the application creates an ordinary task per try and
records it with `record_test_run`; `check_expects` looks for the expected texts in its answer.

## Sources

`add_source(name, kind, location)` persists a `LocalFolder`, `Archive`, `Git` or `HttpIndex` source.
`refresh(source_id, &dyn Fetcher)` lists what it offers and reports `UpdateNotice`s for installed
packages. Refreshing installs nothing.

- **Local folder**: the folder itself if it is a package or skill, otherwise its immediate
  subdirectories and `.zip` files. **Archive**: one zip. Both work with `LocalFetcher`.
- **Local folders and repository snapshots are walked** breadth first, to depth 4 and at most 5000
  folders. The walk skips dot folders, `node_modules`, `target`, `dist` and `build`, and stops at
  each package or skill it finds. A plain repository of `SKILL.md` folders in the Agent Skills
  layout (`skills/<name>/SKILL.md`) is therefore listed skill by skill.
- **Git** and **HTTP index** go through the application's `Fetcher`. `LocalFetcher` refuses them.
  This crate has no network code. The desktop app's fetcher (`aai-app`, `extensions/skill_fetch.rs`)
  reuses `aai-browser`'s pinned-DNS fetcher. It sends no credentials and allows https only. It only
  contacts the hosts of sources the owner added, plus GitHub's download hosts for GitHub
  repositories. Every redirect is checked again. Git sources are public GitHub repositories,
  downloaded as a zip snapshot (`unpack_repository_archive`).

HTTP index document:

```json
{
  "format": 1,
  "packages": [
    {
      "id": "acme.code-tools",
      "name": "Acme code tools",
      "version": "1.2.0",
      "publisher": "Acme Ltd",
      "description": "Review helpers.",
      "url": "packages/acme.code-tools-1.2.0.zip",
      "sha256": "<64 hex: SHA-256 of the zip file>",
      "category": "coding",
      "publisher_key": "<64 hex ed25519 public key, optional>",
      "permissions": { "tools": ["fs.read"], "network_hosts": ["api.example.com"] },
      "network_hosts": ["api.example.com"],
      "requires_apps": ["github"],
      "updated": "2026-11-02",
      "never": "Never pushes or merges."
    }
  ]
}
```

`url` is `https://...` or a plain path relative to the index. `http://` is refused. `sha256` is
required and checked before the archive is unpacked. The downloaded package must declare the id and
version the listing promised. Index and git sources must themselves be reviewed like any other
package; a listing is a claim, not a credential.

The fields after `sha256` are optional and only describe the package in the marketplace. An entry
with invalid `permissions` is still listed, with its permissions shown as unknown and a problem
reported. What the downloaded package declares is what counts, and review shows it.

## Marketplace

`marketplace()` returns what the desktop Marketplace's Skills tab shows. It lists built-in skills
and the latest version of each package from enabled sources, plus the "AmericanAI Essentials" pack
(all built-ins). Each item has a category, a "Use when..." summary, what it never does, the apps it
needs, permissions and network hosts, version, source, trust state and whether it is available, in
review or added. Skills describe themselves with `metadata` keys in `SKILL.md`: `category`, `never`,
`requires-apps`, `network-hosts` and `display-name`.

- Only built-in skills and official downloads (below) are `official` and shown with the publisher
  "AmericanAI". A third-party package whose publisher, name or skill author claims to be AmericanAI is flagged as impersonation.
  The scan reports it as a high-severity provenance finding.
- Featured items are a fixed list of built-ins (`BUILTIN_FEATURED`). There are no popularity counts
  or ratings.
- Adding a source package stages it into review. Only a person approves it.
- **Network hosts have one source: the package's requested `permissions.network_hosts`.** The
  owner grants a subset of them in review, and FG-13 (`aai_workforce::SkillPreparer`) confines runs
  to exactly that grant. A skill folder without a manifest requests the hosts its
  `metadata.network-hosts` names. In a package with a manifest, a skill naming a host the manifest
  does not request gets a medium scan finding, because no run will reach it. The marketplace shows
  the requested hosts, and an update that requests more counts as widening
  (`PackageDiff::widens_permissions`), so it needs approval again.

## Built-in starter skills

`install_builtin_skills()` installs package `americanai.starter-skills` ("AmericanAI Essentials",
version 1.2.0) from data embedded in the binary (`builtin/`). Its 31 skills cover productivity,
documents, design, research, data and analytics, automation and coding, including "Working in
AmericanAI". Each says what it never does. They are written for AmericanAI, contain instructions
only, request no permissions and are granted none. They go through the same copy,
inventory, scan and hash steps as any package and are then approved as first-party.

Safe to call at every start. Each skill in `BUILTIN_DEFAULT_ON` gets a global "enabled"
assignment the first time it is seen. The others are added from the Marketplace; a skill or package the user disabled stays disabled. If the installed files do not match the
embedded content they are reinstalled from the binary (`builtin_repaired`).

## Official downloads

Skills this project offers for download live in `marketplace/skills/` and are not in the binary. The
binary holds only `marketplace/skills-index.json` (`OfficialIndex`): per skill the version, category,
requested tools and hosts, the commit, the size and SHA-256 of every file and the package's content
hash. `marketplace/README.md` has the format and the folder rules.

- `stage_official(id, fetcher)` gets the files from this repository at that commit through
  `Fetcher::fetch_document`, refuses any file or package that differs from the index, and then uses
  the same staging, scan, review and approval as every other package.
- The package id is `americanai.market.<id>`. The `americanai.` prefix is reserved, so no other source
  can use it. Like built-ins, these packages are not limited to a list of network hosts when an
  employee uses them; the hosts they name are shown for information.
- They are never switched on for everybody. `aai-app` gives one to a company or an employee.
- `MOVED_BUILTINS` lists skills that used to be built in. For somebody who uses one,
  `keep_moved_builtin` takes the copy left by the older built-in pack, checks its hash and keeps it
  installed under the new id, without a download.
- `tests/official_index.rs` proves that the index and the folders match and that every skill passes
  the rules. With `AAI_WRITE_INDEX=1` it writes the index.

## Storage

Migration `crates/aai-storage/migrations/0017_skills.sql`: `skill_packages`,
`skill_package_versions`, `skills`, `skill_assignments`, `skill_usage`, `skill_sources`,
`skill_source_packages`, `skill_trusted_publishers`, `skill_audit`. Migration
`0102_skill_tests.sql`: `skill_tests`, `skill_test_runs`.

Files live under the data directory given to `SkillService::new`:

```text
<data_dir>/packages/<package id>/<version>/   one directory per package version
<data_dir>/staging/<uuid>/                    work in progress; cleared when the service is created
```

Create one `SkillService` per data directory and clone it. Constructing a second one over the same
directory while the first is staging would clear its staging area.

## Events

`aai_core::EventKind` has no skills variants. Until it does, events are published as
`SKILLS_EVENT_KIND` (`EventKind::SettingsChanged`) with `payload.subsystem == "skills"` and
`payload.action` naming what happened (`package_fetched`, `package_pending_review`,
`package_approved`, `package_rejected`, `package_quarantined`, `package_rolled_back`,
`package_uninstalled`, `package_refused`, `package_enabled`, `package_disabled`,
`updates_available`, `skill_assigned`, `skill_unassigned`, `source_added`, `source_removed`,
`publisher_trusted`, `publisher_revoked`, `builtin_repaired`). Each is also appended to the
application event log and to `skill_audit` (`audit_log`).

## Dependencies

| Crate | Why |
|---|---|
| `serde_yaml_ng` | YAML frontmatter. Real skills use block scalars, quoting and nested maps; a hand-written subset parser would reject valid skills |
| `toml` | the package manifest |
| `zip` + `flate2` | reading zip packages; deflate only, pure-Rust backend, no encryption or other codecs |
| `sha2` | file hashes and the content hash (already in the tree) |
| `semver` | version parsing and precedence (already in the tree) |
| `ed25519-dalek` | signature verification |
| `uuid` | source ids and staging directory names (workspace dependency) |

## Tests

```text
cargo test -p aai-skills --target-dir target/agent-skills
```

Tests use temporary directories and an in-memory database. They make no network requests and run
no package scripts. On Windows, junction tests create junctions with `mklink /J`; the symbolic-link
test is skipped with a message when the account cannot create symbolic links.
