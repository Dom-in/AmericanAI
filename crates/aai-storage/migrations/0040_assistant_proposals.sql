-- The main assistant (crate aai-assistant), part two:
--
-- * assistant_routes: why each handoff went where it went. One row per
--   delegation (or per delegation inside a proposal the owner has not
--   confirmed yet): the company, the employee who got it, a short reason,
--   who gave the reason and how sure the assistant was. A reason written by
--   a model is untrusted text (reason_source = 'model') and is fenced
--   whenever it is shown back to a model.
-- * assistant_clarifications: questions the assistant asked the owner
--   instead of guessing (which company, or what is wanted), until the owner
--   answers, picks a company, or dismisses them.
-- * assistant_staff_proposals: "chief of staff" proposals: hire an employee,
--   change an employee's instructions, add an automation, raise a budget.
--   They never apply themselves: accepting one needs a human and hands the
--   app a typed action to carry out through its own permissioned paths.

CREATE TABLE assistant_routes (
    id                 TEXT PRIMARY KEY,
    conversation_id    TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
    request_message_id TEXT,
    delegation_id      TEXT REFERENCES assistant_delegations(id) ON DELETE CASCADE,
    proposal_id        TEXT REFERENCES assistant_proposals(id) ON DELETE CASCADE,
    -- Position of the delegation inside its proposal (0 for delegations).
    position           INTEGER NOT NULL DEFAULT 0,
    company_id         TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id        TEXT REFERENCES employees(id) ON DELETE SET NULL,
    reason             TEXT NOT NULL,
    reason_source      TEXT NOT NULL CHECK (reason_source IN ('model', 'owner', 'system')),
    confidence         TEXT NOT NULL CHECK (confidence IN ('high', 'low', 'unstated')),
    -- Who made the final call: the assistant on its own, or the owner
    -- (confirmed a proposal, picked a company for a clarification).
    decided_by         TEXT NOT NULL CHECK (decided_by IN ('assistant', 'owner')),
    created_at         TEXT NOT NULL,
    CHECK ((delegation_id IS NULL) <> (proposal_id IS NULL))
);
CREATE UNIQUE INDEX idx_assistant_routes_delegation ON assistant_routes(delegation_id)
    WHERE delegation_id IS NOT NULL;
CREATE UNIQUE INDEX idx_assistant_routes_proposal ON assistant_routes(proposal_id, position)
    WHERE proposal_id IS NOT NULL;

CREATE TABLE assistant_clarifications (
    id                   TEXT PRIMARY KEY,
    conversation_id      TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
    request_message_id   TEXT,
    -- The clarify message shown to the owner.
    message_id           TEXT,
    topic                TEXT NOT NULL CHECK (topic IN ('which_company', 'what_is_wanted')),
    question             TEXT NOT NULL,
    -- JSON array of {id, name}: the companies the owner may pick from.
    candidates           TEXT NOT NULL DEFAULT '[]',
    suggested_company_id TEXT REFERENCES companies(id) ON DELETE SET NULL,
    -- The model's reason for its suggestion: untrusted text.
    reason               TEXT,
    -- JSON delegation (aai-assistant `Delegate`) sent when the owner picks a company.
    pending_action       TEXT,
    status               TEXT NOT NULL CHECK (status IN ('awaiting', 'answered', 'resolved', 'dismissed')),
    -- The owner's next message, when that answered it.
    answer_message_id    TEXT,
    -- The delegation made when the owner picked a company.
    delegation_id        TEXT,
    created_at           TEXT NOT NULL,
    resolved_at          TEXT
);
CREATE INDEX idx_assistant_clarifications_status ON assistant_clarifications(status, created_at);
CREATE INDEX idx_assistant_clarifications_conversation ON assistant_clarifications(conversation_id, status);

CREATE TABLE assistant_staff_proposals (
    id               TEXT PRIMARY KEY,
    company_id       TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('hire_employee', 'change_instructions', 'add_automation', 'raise_budget')),
    -- One line written by code from the validated action.
    summary          TEXT NOT NULL,
    -- JSON of the typed action (aai-assistant `StaffAction`).
    action           TEXT NOT NULL,
    -- Same target and change: at most one pending proposal (index below).
    dedupe_key       TEXT NOT NULL,
    -- Why: untrusted text when reason_source = 'model'.
    reason           TEXT NOT NULL,
    reason_source    TEXT NOT NULL CHECK (reason_source IN ('model', 'owner', 'system')),
    drafted_by       TEXT NOT NULL CHECK (drafted_by IN ('assistant', 'owner', 'system')),
    status           TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'rejected', 'expired')),
    created_at       TEXT NOT NULL,
    expires_at       TEXT NOT NULL,
    decided_at       TEXT,
    -- The human user who accepted or rejected it.
    decided_by_user  TEXT,
    decision_note    TEXT,
    -- What happened when the app carried out an accepted proposal.
    applied_at       TEXT,
    apply_result     TEXT CHECK (apply_result IN ('applied', 'failed')),
    apply_note       TEXT
);
CREATE UNIQUE INDEX idx_assistant_staff_proposals_pending ON assistant_staff_proposals(company_id, dedupe_key)
    WHERE status = 'pending';
CREATE INDEX idx_assistant_staff_proposals_status ON assistant_staff_proposals(status, created_at);
CREATE INDEX idx_assistant_staff_proposals_company ON assistant_staff_proposals(company_id, status, created_at);
