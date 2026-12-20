# Wiring aai-jobs

`aai-jobs` is data and pure logic plus two tables (`job_profiles` and
`analysis_authorisations`, migration 0043). It never calls a model and never hires anyone. This note says how the
app, the planner, the assistant and aai-staffing use it. None of this wiring is
done yet; each section names the code that should change.

## 0. aai-app implements `OrgDirectory`

aai-jobs is a domain crate and must not depend on aai-org
(`python tools/check-deps.py`). It reads the organisation through
`aai_jobs::OrgDirectory`, which aai-app implements over `OrgService`:

```rust
struct OrgJobs(aai_org::OrgService);

impl aai_jobs::OrgDirectory for OrgJobs {
    async fn company(&self, id: CompanyId) -> JobsResult<Option<CompanyFacts>> {
        // OrgService::company(id): NotFound -> Ok(None); other errors ->
        // JobsError::Storage(e.to_string()) (never swallowed).
        // CompanyFacts { id, name, allowed_tools: policy.allowed_tools,
        //                approval_policy: policy.approval_policy }
    }
    async fn department_company(&self, id: DepartmentId) -> JobsResult<Option<CompanyId>> {
        // OrgService::department(id).map(|d| d.company_id), NotFound -> Ok(None)
    }
}
```

`HireProposal::request` is an `aai_jobs::HireRequest`, which serialises to the
same JSON as `aai_org::RecruitmentRequest`; convert with
`serde_json::from_value::<RecruitmentRequest>(serde_json::to_value(&proposal.request)?)?`
(a test in aai-jobs checks this conversion and that the recruitment engine
accepts the result). `JobSkill` has the JSON shape of `aai_org::Skill`.

## Concepts

- **Job profile** (`JobProfile` / `JobSpec`): title, summary, duties, skills
  with levels, tool ids, default approval stance (`aai_core::ApprovalPolicy`),
  minimum model tier (`MinTier`: frontier / strong / standard / light, the
  same strings as `aai_staffing::Tier`), `needs_vision`, working instructions
  (a system-prompt section), deliverable format, matching keywords, and
  `requires_authorisation`.
- **Built-in profiles** (`builtin_profiles()`): Researcher, Reverse Engineer,
  Security Auditor, Data Analyst, QA Tester, Technical Writer, Software
  Engineer, Code Reviewer, Product Manager, DevOps Engineer. Ids are
  `builtin:<slug>`. They are read-only; the owner clones one to change it.
- **Custom profiles** (`JobLibrary`): ids `custom:<uuid>`. Only a signed-in
  owner or admin (`aai_security::Actor::Human`) may create, edit, clone or
  delete one. Edits and deletes take the version the editor showed; a newer
  version is a `Conflict`.
- **Tool ids**: only `aai_jobs::tools::builtin::ALL` (a mirror of
  `aai_org::tools::STANDARD`, kept equal by a test), plus `aai_jobs::tools::retools::ALL`
  = `re.analyze`, **provided by aai-retools, in progress**: the one grant
  (`aai_retools::perm::RE_ANALYZE`) behind all eight static tools
  (`retools::TOOLS`: `re.identify`, `re.headers`, `re.strings`, `re.hexdump`,
  `re.entropy`, `re.diff`, `re.archive_list`, `re.tools_detect`). The string
  is mirrored, not imported, while aai-retools is in progress; once it lands,
  a test asserting `retools::ANALYZE == aai_retools::perm::RE_ANALYZE` (dev
  dependency) keeps them in step. Unknown ids are rejected with the list of
  valid ones. Tools the company's `allowed_tools` does not include are flagged
  (`PolicyFlag`), not rejected.

## Marketplace Agents tab (`market`)

`builtin_meta(id)` gives each built-in profile a category, a fixed featured
flag, recommended Essentials skills and a "never" line. `parse_package_agent`
reads an agent profile file from a marketplace package (`contents.role_templates`,
`"kind": "americanai.agent"`, format 1): unknown fields are refused, any model,
provider or price key is refused, the spec is validated and hardened (`harden`),
and `withhold_for_package` drops tools the package was not granted and the network
tools. aai-app (`jobs::market`) stores a company's hiring options (migration 0074)
and switches on the recommended skills when someone is hired from one.

## 1. Hire from a profile (Employees screen)

Tauri commands (new, in `apps/desktop/src-tauri/src/commands/`, e.g. `jobs.rs`):

| Command | Calls | Notes |
|---|---|---|
| `job_profiles_list` | `JobLibrary::list()` | built-in first, then custom by title |
| `job_profile_get` | `JobLibrary::get(id)` | |
| `job_profile_check` | `validate_spec(spec)` + `policy_flags(&spec, &company_facts)` | live validation in the editor |
| `job_profile_create` / `_update` / `_clone` / `_delete` | `JobLibrary::*` with the session's `Actor` | update/delete send `version` |
| `job_hire_preview` | `propose_hire(&org_directory, &profile, company_id, department)`, convert `proposal.request` (see below), then `Recruiter::evaluate(request)` | shows the decision without hiring |
| `job_hire_confirm` | `Recruiter::execute(&recruitment_proposal, Some(Approver::Owner))` | only from the owner's click |

UI on the Employees screen:

1. A **Hire from a job** button opens a picker of profiles (title, summary,
   min tier badge, "needs vision", "needs authorisation"). Researcher and
   Reverse Engineer are listed first.
2. Choosing one shows the preview: duties, skills, tools granted, **tools
   withheld** with each `PolicyFlag::reason()` (e.g. `re.analyze` until
   aai-retools is registered and the owner adds it to the company's
   `allowed_tools`; aai-workforce must also map the `re.analyze` grant, see
   aai-retools/WIRING.md), the approval stance (and a flag if it is looser than the
   company's: the company's applies), and the department picker.
3. The preview also shows the `RecruitmentDecision` from `evaluate`:
   `UseExisting` ("Rhea already covers these skills - assign the work
   instead?"), `Denied` (reason), or `Approved`/`NeedsApproval`.
4. **Hire** calls `Recruiter::execute(.., Some(Approver::Owner))`. `Approver::Owner`
   is passed only here, for a real click by a signed-in human. Then, if
   aai-staffing is wired, store the minimum tier for the new employee (see 3).
5. A **Job profiles** tab (or Settings section) lists profiles with Edit
   (custom only), Clone and Delete, and an editor whose tool picker shows only
   `tools::known_tools()`; tools above the selected company's policy are
   marked.

Deleting a custom profile never changes employees hired from it: a hire copies
the content into the employee's profile and description.

### Reverse Engineer and Security Auditor tasks

Profiles with `requires_authorisation` need the owner's recorded purpose
before work starts. When the owner creates or approves such a task, the task
form asks for a purpose (`AnalysisPurpose`: interoperability, security
research, debugging, compatibility), a statement, the workspace files, and a
"I have the right to analyse these files" checkbox (files may be folders,
written with a trailing `/`), then calls
`AuthorisationGate::record(&actor, company, task, purpose, statement, files, confirmed)`.
It needs a signed-in owner, admin or manager with the company in scope; an
employee, the system or a device is refused, so an agent cannot authorise its
own work. Attach `task_note()` to the task as well, so the employee sees it.
`AuthorisationGate::revoke` withdraws it (a "Withdraw authorisation" button
on the task).

**Code enforcement (required, not done yet):** every `re.*` tool call must
pass `AuthorisationGate::check_target(company, task, workspace_relative_path)`
before reading the file. It refuses when the run has no task, the task has no
active record, the record belongs to another company, or the path is not one
of the authorised files or folders (`..`, absolute paths and drive letters are
always refused). The place for it is the aai-retools guard
(`crates/aai-retools/src/guard.rs`, `Guard::target`, which already
resolves the path inside the run's workspace): give `Guard` an
`Arc<AuthorisationGate>` (or a small async trait object the app implements
with it) and call it with `ctx`'s company and task and the workspace-relative
path, mapping `JobsError::PermissionDenied` to a `ToolError` the model sees.
If aai-retools should not depend on aai-jobs, do the same check in the
workforce tool executor for any tool id starting with `re.` before
dispatching it. The prompt rule ("stop without the authorisation") stays as
a second line. Until a sandbox exists, the Reverse Engineer gets no
`shell.run`, `build.run`, `tests.run`, `web.fetch` or `browser`, so it cannot
execute a file under analysis.

## 2. Planner and assistant propose hires

Nothing here hires: they put a proposal in front of the owner.

**Planner** (`crates/aai-planner/src/resolve.rs`, where `StaffingGap`s are
built): for each gap, call
`matching_profiles_in(&profiles, &task_titles_and_descriptions, &[gap.skill])`
(profiles from `JobLibrary::list()`, loaded by the planner service and passed
into the pure step). If the top match `worth_proposing()` (score >=
`PROPOSE_MIN_SCORE`), extend the gap's `suggestion` text with
"Hire a {title} (job profile {id}): {reasons}". A field such as
`StaffingGap::suggested_profile: Option<String>` would let the plan review UI
show a **Hire a Reverse Engineer** button that opens the hire preview of
section 1 with the profile, company and department pre-filled.

**Assistant** (`crates/aai-assistant/src/staff/`): when drafting a
`StaffAction::HireEmployee`, the assistant (or the CEO through it) names the
work; the app calls `matching_profiles` and `propose_hire(..)
.requested_by(ceo_id, reason)`, and fills the `HireEmployee` action from
`proposal.request` (title, role kind, description = instructions, name). A
`profile_id` field on `HireEmployee` would let acceptance go through
`job_hire_preview` so tools, withheld tools and the minimum tier are shown.
Accepting is still a human decision (`decider` requires a human session), and
the hire itself still runs through `Recruiter::evaluate` / `execute` with
`Approver::Owner`.

Agents may *propose* specialist jobs only; the CEO or a manager proposing is
recorded in `request.requested_by` with a justification. aai-org's own rules
still apply (requester authority, department, capacity, tool ceiling).

## 3. aai-staffing uses the minimum tier

`HireProposal::min_tier` (and `JobSpec::min_tier`) is the least capable model
tier the job may run on. `aai_staffing::Tier::parse(min_tier.as_str())`
converts it. After a hire from a profile, aai-staffing should record a
per-employee requirement of `max(position rule for the role kind, job
min_tier)`, so a Reverse Engineer (Frontier) never falls back to a Light
model even though it is only a specialist position. When building the
fallback chain for that employee, models below the tier (and, when
`needs_vision`, models without vision) are not eligible. The hire also sets
`ModelPolicy::preferred_tier = min_tier.preferred_tier()` and
`requires_vision`, so the router has the same information without
aai-staffing.

## Checks

- `cargo test -p aai-jobs` covers: every built-in validates unchanged, only
  existing tool ids are used, the Reverse Engineer has no execution or network
  tools, matching ranks Researcher / Reverse Engineer for typical texts,
  custom profile CRUD with version conflicts and permission checks, every
  built-in accepted by the hire screen (nothing withheld once the company
  allows the known tools), a hire proposal accepted by aai-org's recruitment
  engine, and the authorisation gate (no task / no record / other company /
  unlisted or escaping path / revoked are refused; only a human records).
