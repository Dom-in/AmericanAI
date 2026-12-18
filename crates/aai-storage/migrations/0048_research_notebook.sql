-- Research notebook (owned by the aai-researchkit crate).
--
-- One notebook per task (or per run when a run has no task). A Researcher
-- records the questions it is answering, the sources it read, exact quotes
-- from those sources, and the claims it makes from the quotes. Rows are
-- numbered per notebook (Q1, S1, E1, C1) so the model can refer to them.
-- Quote excerpts are untrusted text copied from web pages: they are stored
-- as written and only ever shown to a model inside a fence.

CREATE TABLE research_notebooks (
    -- 'task:<task uuid>' or 'run:<run uuid>'.
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT,
    task_id     TEXT,
    run_id      TEXT NOT NULL,
    employee_id TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE INDEX research_notebooks_company ON research_notebooks (company_id, updated_at);

CREATE TABLE research_questions (
    notebook_id TEXT NOT NULL REFERENCES research_notebooks(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL CHECK (seq > 0),
    text        TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 1000),
    status      TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'answered', 'unresolvable')),
    -- Why it is answered or unresolvable.
    resolution  TEXT CHECK (resolution IS NULL OR length(resolution) <= 1000),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (notebook_id, seq)
);

CREATE TABLE research_sources (
    notebook_id      TEXT NOT NULL REFERENCES research_notebooks(id) ON DELETE CASCADE,
    seq              INTEGER NOT NULL CHECK (seq > 0),
    -- As given by the researcher, and the deduplication key.
    url              TEXT NOT NULL CHECK (length(url) BETWEEN 1 AND 4096),
    normalized_url   TEXT NOT NULL CHECK (length(normalized_url) BETWEEN 1 AND 4096),
    title            TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 500),
    publisher        TEXT CHECK (publisher IS NULL OR length(publisher) <= 500),
    source_type      TEXT NOT NULL CHECK (source_type IN ('primary', 'official_docs', 'secondary', 'forum')),
    reliability_note TEXT CHECK (reliability_note IS NULL OR length(reliability_note) <= 500),
    -- 'YYYY', 'YYYY-MM' or 'YYYY-MM-DD' when known.
    published_at     TEXT,
    accessed_at      TEXT NOT NULL,
    -- SHA-256 hex of the whitespace-normalised page text, when known.
    content_hash     TEXT CHECK (content_hash IS NULL OR length(content_hash) = 64),
    status           TEXT NOT NULL DEFAULT 'ok' CHECK (status IN ('ok', 'dead')),
    -- The earlier source in this notebook with the same content hash.
    duplicate_of     INTEGER,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    PRIMARY KEY (notebook_id, seq),
    UNIQUE (notebook_id, normalized_url)
);

CREATE INDEX research_sources_hash ON research_sources (notebook_id, content_hash)
    WHERE content_hash IS NOT NULL;

CREATE TABLE research_quotes (
    notebook_id TEXT NOT NULL,
    seq         INTEGER NOT NULL CHECK (seq > 0),
    source_seq  INTEGER NOT NULL,
    -- Exact words from the source. Untrusted.
    excerpt     TEXT NOT NULL CHECK (length(excerpt) BETWEEN 1 AND 1500),
    -- Where in the source: section, page, paragraph, timestamp.
    location    TEXT CHECK (location IS NULL OR length(location) <= 500),
    trust       TEXT NOT NULL DEFAULT 'untrusted' CHECK (trust = 'untrusted'),
    created_at  TEXT NOT NULL,
    PRIMARY KEY (notebook_id, seq),
    FOREIGN KEY (notebook_id, source_seq) REFERENCES research_sources (notebook_id, seq) ON DELETE CASCADE
);

CREATE INDEX research_quotes_source ON research_quotes (notebook_id, source_seq);

CREATE TABLE research_claims (
    notebook_id  TEXT NOT NULL REFERENCES research_notebooks(id) ON DELETE CASCADE,
    seq          INTEGER NOT NULL CHECK (seq > 0),
    text         TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 1000),
    kind         TEXT NOT NULL CHECK (kind IN ('fact', 'inference', 'uncertain')),
    -- The question the claim helps answer, if any.
    question_seq INTEGER,
    created_at   TEXT NOT NULL,
    PRIMARY KEY (notebook_id, seq),
    FOREIGN KEY (notebook_id, question_seq) REFERENCES research_questions (notebook_id, seq)
);

CREATE TABLE research_claim_quotes (
    notebook_id TEXT NOT NULL,
    claim_seq   INTEGER NOT NULL,
    quote_seq   INTEGER NOT NULL,
    PRIMARY KEY (notebook_id, claim_seq, quote_seq),
    FOREIGN KEY (notebook_id, claim_seq) REFERENCES research_claims (notebook_id, seq) ON DELETE CASCADE,
    FOREIGN KEY (notebook_id, quote_seq) REFERENCES research_quotes (notebook_id, seq) ON DELETE CASCADE
);

CREATE INDEX research_claim_quotes_quote ON research_claim_quotes (notebook_id, quote_seq);
