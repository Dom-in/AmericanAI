# Hire from a job profile

Three screens on top of `crates/aai-jobs` (job profiles) and `crates/aai-staffing`
(model tiers):

1. **Hire dialog** (`HireDialog`): pick a job from a searchable gallery, read its
   full profile and working instructions, choose name, department, manager and
   model, confirm.
2. **Suggested hires** (`SuggestedHiresPanel`): hires proposed by the CEO, a
   manager, the assistant or the planner, each with who asked, why and the task
   it is for. Accept / Edit / Reject.
3. **Job profiles** (`JobProfilesManager`): list, create, edit, clone and delete
   custom profiles. Built-ins are read-only (clone to change).

The hire dialog opens from "Describe the job" and the Marketplace; "Manage jobs" on its first
step opens the job profiles (`JobProfilesDialog`). Nothing calls Tauri directly: everything goes through the
`HireApi` prop, and only loading or error states show until the adapter answers.
There is no sample data.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Mirrors of the aai-jobs types (`JobSpec`, `JobProfile`, `HireProposal`, `PolicyFlag`, `MinTier`, `AnalysisPurpose`, tool id lists, limits), plus the app shapes (`HireOrg`, `EligibleModel`, `HireRequest`, `HireOutcome`, `SuggestedHire`) and the `HireApi` adapter interface |
| `logic.ts` | Pure logic: profile ordering and search, model choice (tier and vision checks), managers per department, stated-purpose checks (refused aims), hire readiness and request, outcome wording, and the editor's validation mirroring `aai_jobs::validate_spec` |
| `ProfileViews.tsx` | Tier badge, profile card and preview, Reverse Engineer rules box, stated-purpose form |
| `HireDialog.tsx` | `HireDialog` (loads profiles) and `HireFlow` (the three steps) |
| `SuggestedHires.tsx` | `SuggestedHiresPanel` (loads proposals) and `SuggestedHiresList` |
| `JobProfilesManager.tsx` | `JobProfilesManager` (loads profiles), `ProfilesList`, `ProfileEditor` |
| `hire-from-profile.css` | Styles, tokens only |
| `logic.test.ts`, `components.test.ts`, `fixtures.test-data.ts` | Tests and fixtures (fixtures are never imported by the screens) |

## Behaviour

- **Gallery**: Researcher and Reverse Engineer first, then the other built-ins, then custom profiles by title. Search matches the start of words in title, summary, skills, tool ids and keywords; every word must match. Each card shows title, summary, key skills, tool count and minimum model; the preview shows duties, skills, tools it gets, minimum model, approval stance, report format and the full working instructions.
- **Models**: from `listEligibleModels(profile, company, department)`, asked again when the department changes. A model is selectable only if the backend says eligible **and** it meets the profile's minimum tier (unrated never does) **and** accepts images when the job needs them. Others are greyed out with the reason. One exception, for a person only: when the missing rating is the only thing against a model (`unrated_choice`), it can be chosen, with "Not rated yet, so we can't say how good it is for this job" under it and on the confirmation step. The request then carries `accept_unrated`; Rust refuses the hire without it and audits the choice as `job.hire.unrated_model`. When a provider does not say whether a model can use tools (`can_check_tools`), the option has "Check it now": one small real request (`checkTools`), sent only on that click, with its cost said first (`check_cost`: at most so many dollars at the listed price, one request of the owner's plan, free, or not known). Only the owner may check, or chat, on their own plan; anyone else is told why. A pass is recorded with its date and the model is chosen; a failure says so and what to connect instead; a request that told us nothing records nothing. Pre-chosen: a suggested hire's preferred model, or the only connected model, when selectable.
- **Reverse Engineer** (the built-in, a clone of it, or any profile listing the `re.analyze` grant): its rules are shown above everything else in the preview, the details step and the confirmation: only files you have the right to analyse, static analysis only, no DRM or licence-check bypass.
- **Stated purpose**: for every profile with `requires_authorisation` (Reverse Engineer, Security Auditor), confirming asks for a purpose (interoperability, security research, debugging, compatibility), a 15 to 2000 character statement and the "I have the right to analyse the files" tick. Statements asking for a refused aim (cracking, keygens, DRM, bypass, licence checks, credential extraction, piracy) are refused with the same wording as `AnalysisAuthorisation::record`. It is sent as `HireRequest.stated_purpose`.
- **Suggested hires**: only `pending` ones, newest first. **Accept** opens the Hire dialog at its confirmation step, **Edit** at the details step; both are prefilled from the proposal, and confirming calls `decideHireProposal(id, { decision: "accept", hire })`. **Reject** asks for an optional reason and calls `decideHireProposal(id, { decision: "reject", reason })`. Nothing is applied without the owner's click.
- **Profile editor**: duties one per line, skills as `Name: level`, tools as checkboxes (built-in and the static RE set) plus a free "Add a tool id" field. Unknown ids are shown in red and rejected with the list of known ids, as aai-jobs does. Titles must be unique (compared like `title_key`). Clone starts with "Copy of X". Updates and deletes send the version shown, so the backend can answer a conflict.

## Wiring steps

1. **Check the types.** Compare `types.ts` with `crates/aai-jobs/src/{profile,hire,tier,tools,authorisation}.rs` and `aai_org::RecruitmentRequest`. Keep `STANDARD_TOOLS` / `RE_TOOLS` in step with `aai_org::tools::STANDARD` and `aai_jobs::tools::retools::ALL` (today only the grant `re.analyze`), and the display-only `RE_TOOL_IDS` with `aai_retools::TOOL_IDS` (or load them from a `job_known_tools` command).
2. **Add Tauri commands** in `apps/desktop/src-tauri/src/commands/jobs.rs` (register in `lib.rs`, list in `commands.list`, allow in `capabilities/default.json`), as `crates/aai-jobs/WIRING.md` section 1 suggests:

   | Adapter method | Command | Rust |
   |---|---|---|
   | `listProfiles` | `job_profiles_list` | `JobLibrary::list()` |
   | `getProfile` | `job_profile_get` | `JobLibrary::get(id)` |
   | `createProfile(spec, clonedFrom)` | `job_profile_create` / `job_profile_clone` | `JobLibrary::create` / `clone` with the session's `Actor` |
   | `updateProfile(id, version, spec)` | `job_profile_update` | `JobLibrary::update` (version conflict -> error) |
   | `deleteProfile(id, version)` | `job_profile_delete` | `JobLibrary::delete` |
   | `listEligibleModels(profileId, companyId, departmentId)` | `job_hire_models` (new) | for each model in the registry: aai-staffing eligibility for a Specialist with requirement `max(position rule, profile.min_tier)`, `needs_vision` and tools; map to `EligibleModel`, one per model per account (`account_id` = the pool connection id; `reason` = the `IneligibleReason` messages joined). The chosen `ModelRef` carries the same `account_id` |
   | `hire(request)` | `job_hire_confirm` | `hire_proposal(&profile, &company, department).named(name)`, set the manager and `model_policy.preferred_models = [model]`, then `Recruiter::evaluate` and, on `Approved`/`NeedsApproval`, `Recruiter::execute(.., Some(Approver::Owner))`. When `stated_purpose` is set, keep it for the first task's `AnalysisAuthorisation::record` (files are named on the task). Then record the per-employee minimum tier in aai-staffing (WIRING.md section 3). Map `RecruitmentDecision` to `HireOutcome` |
   | `listHireProposals(companyId)` | `job_hire_proposals_list` (new) | stored proposals from the planner (`StaffingGap::suggested_profile`) and the assistant (`StaffAction::HireEmployee` with `profile_id`), each a `HireProposal` with requester name, reason, task and status |
   | `decideHireProposal(id, decision)` | `job_hire_proposal_decide` (new) | accept: run `job_hire_confirm` with the owner's request and mark the proposal accepted; reject: mark it rejected with the reason and tell the requester. Requires a human session |

   Only call `Approver::Owner` from these commands, which run on a real click.
3. **Write the adapter** in a new `lib/api-jobs.ts` with the typed `call<T>(command, args)` pattern of the other `api-*.ts` files, exporting `hireApi: HireApi`. Create it once at module level so its identity is stable (the screens reload when `api` changes).
4. **Build `HireOrg`** where it is mounted, from the queries the page already has: `company_id`, `company_name`, departments, and managers (`role_kind` CEO with `department_id: null`; directors and managers with their department).
5. **Mount**:
   - Employees / Org page (`features/organisation/OrgPage.tsx`): a **Hire from a job** button that opens `<HireDialog api={hireApi} org={org} open={open} onClose={...} onHired={() => queryClient.invalidateQueries({ queryKey: ["team", companyId] })} />`, and `<SuggestedHiresPanel api={hireApi} org={org} onDecided={...} />` above the team list.
   - Job profiles: as a tab of the company page or a Settings section, `<JobProfilesManager api={hireApi} />`. If it gets its own route, add it to `app/routes.tsx` and `app/nav.ts` (Company hub, "Job profiles").
   - Plan review (optional): a **Hire a Reverse Engineer** button on a staffing gap opens `HireDialog` with `initial={{ profileId, departmentId, step: "details" }}`.
6. **Invalidate** team and employee queries after a hire or an accepted suggestion, and the profile list after editor changes (the manager reloads itself).

## Tests

`pnpm exec vitest run src/features/hire-from-profile`: logic (ordering, search, tier and vision checks, managers, refused aims and purpose checks, hire readiness and request, outcomes, editor validation including unknown tools, keywords, duplicate skills, clone titles) and static renders (loading-only before data, gallery order and preview, Reverse Engineer rules placement, greyed-out models with reasons, purpose form on confirmation for analysis jobs only, suggested-hire rows and buttons, manager actions per origin, unknown-tool rejection).
