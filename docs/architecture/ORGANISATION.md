# Organisation

`aai-org` models a company of AI employees: departments, a reporting
hierarchy, employee profiles, company policy limits, templates that create a
whole organisation at once, and a recruitment procedure that decides whether a
hiring request is allowed.

**Status: Built and tested; not wired.** Tests:
[crates/aai-org/tests/org_service.rs](../../crates/aai-org/tests/org_service.rs)
(19), [recruitment.rs](../../crates/aai-org/tests/recruitment.rs) (14),
[templates.rs](../../crates/aai-org/tests/templates.rs) (6). The desktop's
Companies, Departments and Employees screens are placeholders. The only code
outside this crate that reads it is in `aai-workforce` (`OrgStaff`,
`RegistryTools`). For the employee profile itself see
[../agents/EMPLOYEES.md](../agents/EMPLOYEES.md).

## Model

| Type | Notes |
|------|-------|
| `Company` | Name, description, `CompanyPolicy` |
| `CompanyPolicy` | Defaults: `max_employees` 50, `max_employees_per_department` 12, `recruitment_requires_approval` true, `max_concurrent_working` 4, `allowed_tools` (the standard set), `approval_policy` |
| `Department` | Belongs to a company; optional parent; optional head |
| `Employee` | `company_id`, `department_id`, `manager_id`, `name`, `title`, `role_kind`, `description`, `status`, `profile`, timestamps |
| `RoleKind` | `Ceo`, `Director`, `Manager`, `Specialist` |
| `EmploymentStatus` | `Available`, `Working`, `Planning`, `Waiting`, `Blocked`, `Reviewing`, `OnBreak`, `Suspended`, `Offline`, `Retired`; transitions are table-driven |

## Public API

`OrgService` ([crates/aai-org/src/](../../crates/aai-org/src/)):

| Area | Methods |
|------|---------|
| Companies | `create_company`, `update_company`, `delete_company`, `create_company_from_template`, `company_stats` |
| Departments | create, rename, delete, `set_department_head` |
| Employees | `hire_employee`, `update_employee`, `update_profile`, `change_manager`, `move_department`, `change_status`, `reinstate_employee`, `retire_employee`, `comeback_preview`, `bring_back_employee` |
| Queries | `org_chart`, `chain_of_command`, `effective_tools`, listings |

`delete_company` only removes the rows. The owner's "Delete company" is
`AppCore::company_delete` (aai-app `company_delete`): it stops and waits for
running work, erases the company in one transaction (migration 0126 lists what
does not cascade and what stays), keeps its name and recorded AI use in
`deleted_companies`, and then removes credentials only it used.

`Recruiter::evaluate(request)` returns a decision (approved, needs approval
from management or the owner, reuse an existing employee, or denied with a
`DenialCode`); `Recruiter::execute` carries out an approved proposal;
`evaluate_and_hire` does both when no approval is needed.

Templates: `software_studio`, `game_studio`, `research_lab`, `solo_founder`,
`online_shop`, `content_creator`, `freelance_dev`, `study_helper`,
`local_business`, `research_team`, `americasm_dev`. Each has an `icon` word
(drawn by `features/companies/TemplateIcon.tsx`) and `starter_tasks`.
Creation from a template is one transaction.

## Invariants and tests

| Invariant | Test |
|-----------|------|
| A company has at most one active CEO, and the CEO has no manager | `org_service.rs`: `a_company_has_at_most_one_ceo_and_the_ceo_has_no_manager` |
| The database refuses a second active CEO even if the service is bypassed | `the_database_itself_refuses_a_second_active_ceo` (unique index in migration `0002`) |
| The reporting hierarchy has no cycles and stays inside one company | `manager_changes_reject_cycles_and_foreign_managers` |
| Policy limits hold under concurrent hiring | `concurrent_hires_never_exceed_the_limit` |
| The concurrent-working limit is enforced on status change | `concurrent_working_limit_is_enforced` |
| Retiring reassigns reports and keeps the record | `retiring_reassigns_reports_and_keeps_the_record` |
| An employee cannot grant a recruit permissions it does not hold | `recruitment.rs`: `agents_cannot_grant_permissions_beyond_their_own` |
| Changing an approved proposal does not bypass the rules | `recruitment.rs`: `tampering_with_an_approved_proposal_does_not_bypass_the_rules` |
| Proposals are re-checked against current state at execution | `recruitment.rs`: `proposals_are_rechecked_against_the_current_state` |
| An idle employee who covers the skills is reused instead of hiring | `recruitment.rs`: `an_idle_employee_who_covers_the_skills_is_used_instead_of_hiring` |
| A template that fails midway creates nothing | `templates.rs`: `a_failure_midway_rolls_the_whole_company_back` |

## Known gaps

- Not reachable from the desktop.
- **`EmploymentStatus` is not driven by anything.** A run starting or
  finishing in `aai-runtime` does not change the employee's status, and the
  dispatcher does not call `change_status`. The `max_concurrent_working`
  limit therefore constrains only callers who set statuses themselves.
- **Tool ids here do not match `aai-tools`.** The standard set in
  [src/tools.rs](../../crates/aai-org/src/tools.rs) is `fs.read`, `fs.write`,
  `code.search`, `shell.run`, `git`, `build.run`, `tests.run`, `web.search`,
  `web.fetch`, `browser`, `docs.write`, `data.analyze`, `image.generate`,
  `security.scan`, `db.query`, `deploy`, `task.manage`, `message.send`. The
  tool gatekeeper checks different permission strings. A translation table
  (`permissions_for` in `aai-workforce`) maps eight of these ids; the other
  ten, including `git` and `web.search`, grant nothing. See
  [../agents/TOOLS.md](../agents/TOOLS.md).
- Most of `ModelPolicy` is not honoured when an employee runs; see
  [../agents/MODEL_POLICY.md](../agents/MODEL_POLICY.md).
- `manager_reassigned` is never published; manager changes arrive as
  `employee_updated` with `change: "manager"`.
- Approvers are identified by the caller's statement (`Approver::Owner` or
  `Approver::Employee(id)`); nothing authenticates the owner at this layer.
