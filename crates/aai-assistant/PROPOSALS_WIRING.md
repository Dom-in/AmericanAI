# Wiring: delegation reasons, clarifications and chief-of-staff proposals

Everything here is additive to the existing `aai-assistant` API; nothing that
exists changed shape. Migration `0040_assistant_proposals.sql` adds three
tables (`assistant_routes`, `assistant_clarifications`,
`assistant_staff_proposals`).

## 1. Delegation reasons ("Sent to X because ...")

Nothing to call: every delegation now records a `DelegationRoute`
(company, employee who got it, reason, `reason_source`, `confidence`,
`decided_by`). The confirmation message gets a last line
`Why there: <reason>` when the model gave one.

| Call | Returns | UI |
|---|---|---|
| `delegation_history(company: Option<CompanyId>, limit: u32)` | `Vec<DelegationRecord>` newest first | Assistant screen "History": company, `employee_name`, `route.reason`, a "not sure" badge when `route.confidence == low`, "you chose" when `route.decided_by == owner` |

`DelegationRecord` serialises flat (the `Delegation` fields at top level)
plus `company_name`, `employee_id`, `employee_name`, `route` (may be `null`
for delegations made before 0040).

`reason_source == "model"` means untrusted text: render it as plain text
(never HTML/markdown links), label it "the assistant's reasoning". When
showing it to a model, use `DelegationRoute::reason_for_model()` /
`fence_reason()`.

## 2. Clarifications (ask instead of guessing)

A clarification is recorded whenever the assistant asks the owner something
(`TurnAction::Clarified`): the model called `clarify`, named an unknown or
ambiguous company, or said `confidence: "low"`. In the last two cases the
request is kept (`pending_action`) and nothing is sent.

| Call | Notes |
|---|---|
| `clarifications(awaiting_only: bool)` | all conversations, oldest first; badge count = `awaiting_only = true` length |
| `conversation_clarifications(conversation, awaiting_only)` | for the chat view |
| `clarification(id)` | |
| `choose_company(id, company) -> Vec<AssistantMessage>` | only when `can_pick_company()`; show `candidates` as buttons. Sends the kept request to that company (owner decided: pause switch and hourly cap do not apply, owner-only rule re-checked). Push the returned messages into the chat. `Conflict` if already answered/dismissed, `Invalid` if there is no kept request |
| `dismiss_clarification(id)` | `Conflict` if not awaiting |

The owner writing again in the same conversation marks its awaiting
clarifications `answered` automatically (`answer_message_id`). Clarify
messages are linked by `Clarification::message_id`, so the chat can render
the company buttons under the matching message.

Suggested Tauri commands: `assistant_clarifications`,
`assistant_choose_company`, `assistant_dismiss_clarification`,
`assistant_delegation_history`. Only the human UI may call
`choose_company` (treat it like `confirm_proposal`).

## 3. Chief-of-staff proposals

Kinds: `hire_employee`, `change_instructions`, `add_automation`,
`raise_budget`. Status: `pending -> accepted | rejected | expired`.
**They never apply themselves.**

| Call | Notes |
|---|---|
| `review_company(company) -> StaffReview` | one model call, drafts at most `max_per_review`; `Conflict` past `max_reviews_per_company_per_day` (in-memory count), `Provider` when no model answered. Schedule it (e.g. daily per company, from the automation scheduler or a timer) or offer a "Review this company" button. `skipped` lists what was not drafted and why: show it, don't hide it |
| `draft_staff_proposal(StaffDraft)` | for owner/system drafts; validated, rate-limited (`Conflict`), deduplicated |
| `staff_proposals(StaffFilter { status, company, limit })` | newest first; expires stale ones first |
| `staff_proposal(id)` | |
| `accept_staff_proposal(id, &aai_security::Actor, note) -> AcceptedStaffProposal` | requires `Actor::Human` with role owner/admin/manager and the company in scope (`PermissionDenied` otherwise). Re-checks the draft against the records; if they changed it stays pending and `Conflict` is returned |
| `reject_staff_proposal(id, &Actor, note)` | same actor rule |
| `record_staff_outcome(id, Result<String, String>)` | after the app executed the action: `Ok(note)` applied / `Err(why)` failed. Once only |
| `expire_staff_proposals()` | optional periodic sweep |

### Executing an accepted proposal (in `aai-app`, through the normal paths)

Run each through the same permission check + audit the UI's own command
would use, as the accepting human, then call `record_staff_outcome` with the
result (also on failure: no fake success).

| `StaffAction` | App call |
|---|---|
| `HireEmployee { company_id, name, title, role_kind, description, manager_id }` | `OrgService::hire_employee(NewEmployee { .., description, manager_id })` |
| `ChangeInstructions { employee_id, current_description, new_description, .. }` | refuse if the employee's description no longer equals `current_description`; else `update_employee(id, EmployeePatch { description: Some(new_description), .. })` |
| `AddAutomation { company_id, employee_id, name, schedule, task_title, task_description }` | parse `schedule` with the automation engine (it is free text from a model: if it does not parse, record `Err`), create the workflow **paused or enabled per the owner's choice in the accept dialog** |
| `RaiseBudget { company_id, current_monthly_usd, new_monthly_usd }` | refuse if the cap changed; else `update_company(id, CompanyPatch { monthly_budget_usd: Some(Some(new)), .. })` |

### UI

A "Proposals" list (assistant screen or Home "Needs you"): `summary`,
`reason` (labelled as the assistant's reasoning when
`reason_source == model`), kind-specific detail (diff of
`current_description` -> `new_description`; old -> new budget), Accept /
Reject with optional note, `expires_at`. After accept show "Applying..." and
then the recorded `apply_result`/`apply_note`.

### Limits (`AssistantBuilder::staff_limits(StaffLimits)`)

Defaults: 3 pending per company, 6 drafts per company per rolling day,
7-day expiry, 2 drafts per review, 2 reviews per company per day,
1 500 output tokens per review. The same change (same hire title,
same employee's instructions, same automation name, the budget) cannot be
pending twice.
