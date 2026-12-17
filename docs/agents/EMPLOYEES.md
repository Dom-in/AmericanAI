# AI employees

An employee is a record in `aai-org`: a name, a title, a place in the
hierarchy and a profile describing what it is for, what it may use and which
models suit it. When work is dispatched, part of that record becomes the
identity of an agent run.

**Status: Built and tested as a data model
([crates/aai-org/tests/org_service.rs](../../crates/aai-org/tests/org_service.rs));
only partly connected to execution.** `OrgStaff`
([crates/aai-workforce/src/org.rs](../../crates/aai-workforce/src/org.rs))
carries a few profile fields into a run, and `RegistryTools` turns stored
tool permissions into a per-run grant. The desktop's Employees screen is a
placeholder; employees cannot be created or seen in the application.

## The record

Source: [crates/aai-org/src/](../../crates/aai-org/src/).

| Field | Meaning |
|-------|---------|
| `name`, `title`, `description` | Free text |
| `role_kind` | `Ceo`, `Director`, `Manager`, `Specialist` |
| `department_id`, `manager_id` | Position in the organisation |
| `status` | `EmploymentStatus` (10 values) |
| `profile.personality` | Free text |
| `profile.skills` | Strings matched against a task's `required_skills` by the scheduler |
| `profile.responsibilities` | Free text list |
| `profile.tool_permissions` | Tool ids from the organisation's vocabulary |
| `profile.model_policy` | `ModelPolicy`; see [MODEL_POLICY.md](MODEL_POLICY.md) |
| `profile.decision_authority` | What the employee may decide alone |
| `profile.dotted_line_departments` | Secondary departments |
| `profile.avatar` | Display only |

`OrgService::effective_tools(employee)` returns the employee's permissions
intersected with the company's `allowed_tools`.

## What reaches an agent run

| Profile field | Used at run time? |
|---------------|-------------------|
| `name`, `title` | Yes. They become `agent_name` and `agent_role` on the run and appear in the system prompt and handover report |
| `skills` | Yes, by the scheduler through `WorkforceView` |
| `tool_permissions` | Yes when the engine is built with `RegistryTools`: intersected with the company's allowed tools, translated to gatekeeper permissions, rebuilt before every activation. Also decides whether the run needs a tool-capable model. Ten of the eighteen standard ids translate to nothing; see [TOOLS.md](TOOLS.md) |
| `model_policy.allow_local_only`, `requires_tools` | Yes |
| Rest of `model_policy` | No |
| `personality`, `responsibilities`, `decision_authority`, `description` | No. They are not placed in the prompt |
| `status` | No. Runs do not read or change it |
| Company `max_concurrent_working` | No. The adapter reports a capacity of one task per employee |

## Three status vocabularies

| Type | Crate | Values | Describes |
|------|-------|--------|-----------|
| `EmploymentStatus` | aai-org | 10 | The employee as a member of staff |
| `AgentStatus` | aai-runtime | 16 | One run |
| `TaskStatus` | aai-tasks | 12 (13 in the working tree) | One task |

Nothing keeps them consistent. The dispatcher maps run status to task status;
employee status is untouched. A UI showing "what is this employee doing" must
read the employee's open run, not `EmploymentStatus`.

## Hiring

`OrgService::hire_employee` is the direct path. `Recruiter` is the governed
path for requests that originate from an employee: it checks policy limits,
the requester's authority, the tool ceiling, and whether an existing idle
employee already covers the need. See
[../architecture/ORGANISATION.md](../architecture/ORGANISATION.md). No agent
can call the recruiter today, because no tool exposes it. The company's
`approval_policy` is used for the employee's tool calls.

## Known gaps

- No UI.
- An employee's personality and responsibilities do not influence its work.
- Tool permission ids are a different vocabulary from the tool system's and
  only partly mapped ([TOOLS.md](TOOLS.md)).
- There is no per-employee memory wiring ([../architecture/MEMORY.md](../architecture/MEMORY.md)).
- Employees have no cost or usage view of their own, although
  `model_request_completed` carries `employee_id` when the caller supplies it.
