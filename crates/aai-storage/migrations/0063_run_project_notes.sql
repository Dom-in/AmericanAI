-- Which of the repository's agent instruction files (AGENTS.md, CLAUDE.md,
-- Copilot instructions, Cursor rules, .agents/skills) went into a run's
-- instructions as untrusted project notes, so the owner can see them on the
-- run (aai-workforce/src/project_notes.rs). Rewritten at every activation.
CREATE TABLE run_project_notes (
    run_id        TEXT PRIMARY KEY REFERENCES agent_runs(id) ON DELETE CASCADE,
    -- The checkout the files were read from.
    checkout      TEXT NOT NULL,
    -- JSON array of aai_projectkit::AgentFileUse.
    files         TEXT NOT NULL,
    -- JSON array of aai_projectkit::RepoSkill.
    skills        TEXT NOT NULL,
    -- JSON array of plain-language warnings (refused, cut or left out).
    warnings      TEXT NOT NULL,
    truncated     INTEGER NOT NULL,
    updated_at    TEXT NOT NULL
);
