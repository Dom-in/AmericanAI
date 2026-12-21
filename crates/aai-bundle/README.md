# aai-bundle

Share a company setup safely: export a company as a versioned JSON bundle,
import one with a review step in between.

Status: import and export are wired into the desktop application (`commands/bundle.rs`).

## What travels

| Exported | Never exported |
|---|---|
| Company name, description, mission, budget, policy | What employees remember, lessons, transcripts |
| Departments (names, nesting, head) | Task history, reviews, audit records |
| Employee definitions: name, title, role, instructions, personality, proficiencies, responsibilities, tool permissions, decision authority, model ids as **hints** | Account ids, API keys, subscriptions |
| Skill assignments (package id, skill, scope, version, content hash) | Skill package files (installed separately through review) |
| Automations (definitions, scrubbed) | Secret values and secret references |
| Knowledge Base documents with their readers, as written | |
| MCP servers: command or URL and argument shape | Header, environment and bearer values; working folders |
| | Bridge devices, employee status and timestamps, retired employees |
| | Anything of other companies |

The exporter reads only through `OrgService`, `SkillService`,
`AutomationService`, `McpManager` and `KnowledgeBase` (documents only). It never
opens the tables of what employees remember, nor the task, audit,
account or Bridge tables, so the "never" column is guaranteed by what is read,
and checked again by scrubbing what is written.

Scrubbing (`src/scrub.rs`, detectors from `aai_security::find_secrets`):

* Free text (descriptions, instructions, mission): secret-looking spans become
  `[secret removed]`, local paths `[local path removed]`. The export's
  `notes` say where.
* Automation parameters: ids of exported records become `<<aai-ref:KEY>>`;
  any other UUID, secret-looking value, value of a secret-named field or local
  path becomes `<<aai-fill:KEY>>`. The company id is cleared, the workflow is
  disabled, the webhook token and signing-secret reference are removed.
* MCP servers: local-path commands, path arguments, secret arguments
  (`--token=...`, the value after `--api-key`, secret template parts), every
  environment and header value, bearer tokens, URLs with credentials, query
  or fragment, and working folders become placeholders. Inherited
  environment variables are dropped.
* Positional arguments and `--flag=value` values are also checked strictly
  (any detector finding, including low-confidence entropy, or an opaque
  16+ character letters-and-digits token), and so is every host and path
  segment of a URL (`https://host/mcp/<token>/sse` becomes a placeholder).
  False positives only cost the importer a value to fill in.
* Preferred model entries that contain a UUID (an account) are dropped.

Knowledge Base documents (`src/export/documents.rs`) are the content itself, so
they travel as written, local paths included; only credentials are taken out.
`export_company` holds the documents for the whole company,
`export_company_shown` those the exporting person may open. What is left out
(not shown to them, too large together, not importable) is in
`ExportOutcome::documents` and the notes. Readers are never widened: a reader
who is retired is dropped, and a document with nobody left stays closed.

On import every document passes the same policy as one added by hand
(`KnowledgeBase::judge_import`, then `import`): one with a credential, without
text or too long is listed as skipped with the reason, and the owner can leave
out any other.

Each placeholder has a kind (`local_path`, `secret_reference`,
`sensitive_value`, `value`, `url`, `external_id`), a description that never
repeats the removed value, and a `required` flag.

## Format

```json
{
  "format": "americanai.company-bundle",
  "schema_version": 1,
  "exported_at": "...",
  "generator": "AmericanAI aai-bundle 0.1.0",
  "integrity": { "algorithm": "sha256", "payload_sha256": "...", "note": "..." },
  "payload": {
    "company": {...}, "departments": [...], "employees": [...],
    "skills": [...], "automations": [...], "mcp_servers": [...],
    "placeholders": [...]
  }
}
```

Records refer to each other by bundle keys (`d1`, `e1`, `a1`, `m1`,
placeholder `m1.p2`), never by source ids. Every struct is closed
(`deny_unknown_fields`). A future format change bumps `schema_version`; this
build rejects any other version with a clear message.

**Integrity**: `payload_sha256` is the SHA-256 of the canonical payload JSON
(keys sorted, no whitespace). It is verified on import when present and a
missing digest is a plan warning. It detects corruption and editing after
export. **It does not prove who made the bundle**: anyone can edit the
payload and recompute it. Authorship would need a signature with a trusted
key (see `aai-skills` publisher signatures for a model), not done here.

## Import: preview, then apply

```rust
let services = BundleServices::new(org)
    .with_skills(skills).with_automation(automation).with_mcp(mcp);
let mut plan = services.preview_text(&text).await?;   // writes nothing
// show plan.items, plan.warnings, plan.inputs(); collect values
plan.set_value("m1.p1", r"C:\Tools\files-mcp.exe")?;
plan.exclude("a2")?;                     // automations and MCP servers only
plan.set_company_name("Acme (copy)")?;
let report = services.apply(&plan, &human_actor).await?;
```

Untrusted-input checks (`Limits`, all configurable): file size (32 MiB, of which 28 for documents),
counts per section, list lengths, short-string (200) and text (20 000)
character limits, control characters, key syntax, unique keys, every
reference and placeholder resolves, no department or reporting cycles,
automation size (256 KiB) and nesting depth (32), non-negative money.
Values the owner supplies are checked against the same text limits.

`apply` requires an `aai_security::HumanActor` whose role is owner or admin
(a model or device cannot obtain one), re-validates, refuses while a
required value is missing, and then creates, in this state:

| Item | State after import |
|---|---|
| Company, departments | Created (heads set after employees) |
| Employees | Hired, then set **offline**; no AI account, no file roots |
| Skills | Assigned with `enabled = false` (an explicit "off" for that scope) if the package is installed here; otherwise skipped with "install and approve it first" |
| Automations | Created **disabled** (paused); webhook gets a fresh token, no signing secret |
| MCP servers | Created **disabled**, `Untrusted`, scoped to the new company (or its imported employees), **no launch approval** |

### Permission changes

A bundle is untrusted, so every security-relevant setting looser than this
installation's defaults is listed in `plan.permission_changes` (shown on the
review screen) and is **not applied unless the owner accepts that item**
with `plan.accept_permission(id)`; there is deliberately no "accept all".
Otherwise the default is kept. Settings as strict as the default or
stricter are imported unchanged.

| Setting | Change id | Kept unless accepted |
|---|---|---|
| Company approval policy looser than `ask_for_high_risk` | `company.approval_policy` | `ask_for_high_risk` |
| Recruitment without approval | `company.recruitment_requires_approval` | approval required |
| Each company tool outside the standard set | `company.allowed_tools.<tool>` | not allowed |
| Each employee tool permission | `<employee key>.tool.<tool>` | not granted |
| Employee decision authority above `low` | `<employee key>.decision_authority` | `low` |

If a write fails part-way, everything created so far is removed again (MCP
servers, workflows, skill assignments, then the company with its
departments and employees). If the undo itself fails for some items, the
error is `PartiallyApplied` and lists each one.

## Wiring into the application (not done)

1. `aai-app`: build one `BundleServices` from the app's existing
   `OrgService`, `SkillService`, `AutomationService` and `McpManager`.
2. Commands: `bundle_export(company_id) -> { json, notes }` (save with a
   file dialog), `bundle_preview(json) -> plan_id + plan` (keep the
   `ImportPlan` server-side in a map keyed by plan id; it is deliberately
   not `Deserialize`), `bundle_set_value / bundle_exclude /
   bundle_rename(plan_id, ...)`, `bundle_apply(plan_id)` with the current
   session's `HumanActor`.
3. Companies screen: "Export setup" and "Import setup"; the review screen
   shows items with their planned state, warnings, the integrity status and
   one input per placeholder (secret references as a picker over the
   credential store, local paths as a folder picker).
4. After apply, link to: Accounts (assign models to the offline
   employees), Skills (switch on), Automations (enable), MCP (approve launch,
   enable tools).
5. Record `bundle_imported` / `bundle_exported` in the security audit log
   (this crate does not write audit rows; the subsystems it calls record
   their own events).

## Notes for the owning crates (not changed here)

* `aai-skills`: a public `is_installed_skill(&SkillRef)` would replace the
  `list_packages` + `version` + `skills_in_version` walk in preview. A
  bulk `assignments_for_scopes` would avoid listing every assignment.
* `aai-org`: a transactional `import_structure(NewCompany, departments,
  employees)` would make the organisation part all-or-nothing instead of
  relying on undo. An initial status on `NewEmployee` would avoid the
  hire-then-offline second write (and its `EmployeeStatusChanged` event).
* `aai-mcp`: `NewMcpServer` could carry "requires review" explicitly; today
  "disabled + untrusted + no launch approval" is the import contract.
* `aai-automation`: workflow parameters have no secret-reference type, so a
  `sensitive_value` placeholder in an automation is stored as given. A
  `{{ secret.name }}` template resolved through `SecretLookup` would let the
  importer supply a reference instead.

## Tests

`cargo test -p aai-bundle`. Integration tests use file-backed databases in a
temp folder: `Db::open_in_memory` has a single connection, and a code path
that holds one connection while asking for another would hang there.

* `tests/roundtrip.rs`: export from one installation, import into another;
  structure, remapped ids, offline employees, inactive skills, paused
  automations, disabled unapproved MCP servers; missing inputs refused with
  nothing written; exclusions; a refused automation undoes the whole
  import; integrity mismatch and missing digest; export without optional
  subsystems.
* `tests/permissions.rs`: every looser setting is listed and serialized for
  the review screen; nothing is applied without acceptance; accepted items
  apply one by one; stricter settings import unchanged.
* `tests/secrets.rs`: the serialized bundle is searched for every secret,
  secret reference, local path, source id, webhook token, unformatted
  positional secret, URL-path token and other-company item, and walked for forbidden or guarded field names and any
  medium/high-confidence secret finding.
* `tests/documents.rs`: documents arrive searchable with the same readers;
  hidden, oversized, unsafe and excluded ones do not, and it is said.
* `tests/malformed.rs`: invalid JSON, wrong format, unknown schema
  versions, unknown fields, size/count/length/control-character limits,
  broken references, cycles, unresolved and malformed placeholders,
  excessive nesting, and re-validation of bundles built in code.
