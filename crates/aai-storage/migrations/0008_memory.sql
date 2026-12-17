-- Long-term memory and knowledge (crate aai-memory).
--
-- A memory belongs to exactly one scope (scope_level + scope_id). Scope ids are
-- typed ids owned by other subsystems; they are deliberately NOT foreign keys so
-- the memory system stays independent of the organisation/task schemas and a
-- memory can outlive (or be exported without) the entity it describes.

CREATE TABLE memories (
    seq               INTEGER PRIMARY KEY AUTOINCREMENT,   -- stable rowid for the FTS index
    id                TEXT NOT NULL UNIQUE,
    scope_level       TEXT NOT NULL,     -- employee | department | company | project | task | shared
    scope_id          TEXT NOT NULL,
    kind              TEXT NOT NULL,
    title             TEXT NOT NULL,
    content           TEXT NOT NULL,
    tags              TEXT NOT NULL DEFAULT '[]',          -- JSON array of lowercase strings
    importance        REAL NOT NULL,
    confidence        REAL NOT NULL,
    source            TEXT NOT NULL,                       -- Source JSON (primary provenance)
    extra_sources     TEXT NOT NULL DEFAULT '[]',          -- Source JSON array gathered by dedupe/merge
    content_hash      TEXT NOT NULL,                       -- hash of the normalised content (exact dedupe)
    created_by        TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    last_accessed_at  TEXT,
    access_count      INTEGER NOT NULL DEFAULT 0,
    expires_at        TEXT,
    superseded_by     TEXT REFERENCES memories(id) ON DELETE SET NULL,
    decayed_at        TEXT,                                -- last time importance decay was applied
    version           INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX idx_memories_scope ON memories(scope_level, scope_id, kind);
CREATE INDEX idx_memories_hash ON memories(scope_level, scope_id, content_hash);
CREATE INDEX idx_memories_expires ON memories(expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX idx_memories_superseded ON memories(superseded_by) WHERE superseded_by IS NOT NULL;

-- Prior versions of edited memories. The current version lives in `memories`.
CREATE TABLE memory_versions (
    memory_id   TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    version     INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    title       TEXT NOT NULL,
    content     TEXT NOT NULL,
    tags        TEXT NOT NULL,
    importance  REAL NOT NULL,
    confidence  REAL NOT NULL,
    valid_from  TEXT NOT NULL,     -- when this version became current
    replaced_at TEXT NOT NULL,     -- when it stopped being current
    PRIMARY KEY (memory_id, version)
);

-- Embedding vectors: f32 little-endian BLOBs, keyed by the embedder that
-- produced them. Vectors from different embedders are never compared.
CREATE TABLE memory_vectors (
    memory_id     TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    embedder_id   TEXT NOT NULL,
    dimensions    INTEGER NOT NULL,
    vector        BLOB NOT NULL,
    content_hash  TEXT NOT NULL,   -- content the vector was computed from (staleness check)
    created_at    TEXT NOT NULL,
    PRIMARY KEY (memory_id, embedder_id)
);
CREATE INDEX idx_memory_vectors_embedder ON memory_vectors(embedder_id);

-- Keyword index. A self-contained FTS5 table (it stores its own copy of the
-- text) addressed by memories.seq and kept in sync by the triggers below.
CREATE VIRTUAL TABLE memories_fts USING fts5(
    title,
    content,
    tags,
    tokenize = 'porter unicode61 remove_diacritics 2'
);
-- Deleting a memory must physically remove its text from the index, not just
-- mark it deleted: users must be able to erase stored information.
INSERT INTO memories_fts(memories_fts, rank) VALUES ('secure-delete', 1);

CREATE TRIGGER memories_fts_insert AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, title, content, tags) VALUES (new.seq, new.title, new.content, new.tags);
END;

CREATE TRIGGER memories_fts_delete AFTER DELETE ON memories BEGIN
    DELETE FROM memories_fts WHERE rowid = old.seq;
END;

CREATE TRIGGER memories_fts_update AFTER UPDATE OF title, content, tags ON memories BEGIN
    UPDATE memories_fts SET title = new.title, content = new.content, tags = new.tags WHERE rowid = old.seq;
END;
