-- The owner changed the outgoing text of a held tool call (a pull request
-- description, a comment, a message) while approving it (aai-tools
-- src/approval/edits.rs). `tool_approvals` holds the edited call, which is
-- the one that runs; this row keeps what the employee had written, so the
-- text before and after can always be compared. Written in the same
-- transaction as the approval, and never updated.
CREATE TABLE tool_approval_edits (
    approval_id         TEXT PRIMARY KEY NOT NULL REFERENCES tool_approvals(id) ON DELETE CASCADE,
    original_arguments  TEXT NOT NULL,      -- exact JSON arguments the employee asked for
    original_digest     TEXT NOT NULL,      -- sha256 of the canonical original arguments
    original_summary    TEXT NOT NULL,
    original_risk       TEXT NOT NULL,
    edited_digest       TEXT NOT NULL,      -- equals tool_approvals.args_digest
    fields              TEXT NOT NULL,      -- JSON array of the argument names that changed
    edited_by           TEXT NOT NULL,      -- user:<id>, from the security check
    edited_at           TEXT NOT NULL
);
