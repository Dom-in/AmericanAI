//! Every SQL statement the notebook store runs. Nothing is built at run time.

pub(super) const UPSERT_NOTEBOOK: &str = "INSERT INTO research_notebooks \
    (id, company_id, task_id, run_id, employee_id, created_at, updated_at) \
    VALUES (?, ?, ?, ?, ?, ?, ?) \
    ON CONFLICT (id) DO UPDATE SET updated_at = excluded.updated_at";

pub(super) const NEXT_QUESTION: &str =
    "SELECT COUNT(*), COALESCE(MAX(seq), 0) + 1 FROM research_questions WHERE notebook_id = ?";
pub(super) const NEXT_SOURCE: &str =
    "SELECT COUNT(*), COALESCE(MAX(seq), 0) + 1 FROM research_sources WHERE notebook_id = ?";
pub(super) const NEXT_QUOTE: &str =
    "SELECT COUNT(*), COALESCE(MAX(seq), 0) + 1 FROM research_quotes WHERE notebook_id = ?";
pub(super) const NEXT_CLAIM: &str =
    "SELECT COUNT(*), COALESCE(MAX(seq), 0) + 1 FROM research_claims WHERE notebook_id = ?";

pub(super) const INSERT_QUESTION: &str = "INSERT INTO research_questions \
    (notebook_id, seq, text, status, resolution, created_at, updated_at) \
    VALUES (?, ?, ?, 'open', NULL, ?, ?)";
pub(super) const UPDATE_QUESTION: &str = "UPDATE research_questions \
    SET status = ?, resolution = ?, updated_at = ? WHERE notebook_id = ? AND seq = ?";
pub(super) const SELECT_QUESTION: &str = "SELECT seq, text, status, resolution \
    FROM research_questions WHERE notebook_id = ? AND seq = ?";
pub(super) const SELECT_QUESTIONS: &str = "SELECT seq, text, status, resolution \
    FROM research_questions WHERE notebook_id = ? ORDER BY seq";

macro_rules! source_columns {
    () => {
        "seq, url, normalized_url, title, publisher, source_type, \
         reliability_note, published_at, accessed_at, content_hash, status, duplicate_of"
    };
}

pub(super) const SELECT_SOURCE_BY_URL: &str = concat!(
    "SELECT ",
    source_columns!(),
    " FROM research_sources WHERE notebook_id = ? AND normalized_url = ?"
);
pub(super) const SELECT_SOURCE: &str = concat!(
    "SELECT ",
    source_columns!(),
    " FROM research_sources WHERE notebook_id = ? AND seq = ?"
);
pub(super) const SELECT_SOURCES: &str = concat!(
    "SELECT ",
    source_columns!(),
    " FROM research_sources WHERE notebook_id = ? ORDER BY seq"
);
pub(super) const SELECT_FIRST_WITH_HASH: &str = "SELECT seq FROM research_sources \
    WHERE notebook_id = ? AND content_hash = ? AND seq <> ? ORDER BY seq LIMIT 1";
pub(super) const INSERT_SOURCE: &str = "INSERT INTO research_sources \
    (notebook_id, seq, url, normalized_url, title, publisher, source_type, reliability_note, \
     published_at, accessed_at, content_hash, status, duplicate_of, created_at, updated_at) \
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
/// Re-recording a URL refreshes what can change: access time, reachability,
/// content hash (and so the duplicate link). Bibliographic fields given again
/// replace the old ones; absent ones are kept.
pub(super) const REFRESH_SOURCE: &str = "UPDATE research_sources SET \
    accessed_at = ?, status = ?, content_hash = COALESCE(?, content_hash), \
    publisher = COALESCE(?, publisher), reliability_note = COALESCE(?, reliability_note), \
    published_at = COALESCE(?, published_at), updated_at = ? \
    WHERE notebook_id = ? AND seq = ?";
pub(super) const SET_DUPLICATE_OF: &str =
    "UPDATE research_sources SET duplicate_of = ? WHERE notebook_id = ? AND seq = ?";

pub(super) const INSERT_QUOTE: &str = "INSERT INTO research_quotes \
    (notebook_id, seq, source_seq, excerpt, location, trust, created_at) \
    VALUES (?, ?, ?, ?, ?, 'untrusted', ?)";
pub(super) const SELECT_QUOTE_SOURCE: &str =
    "SELECT source_seq FROM research_quotes WHERE notebook_id = ? AND seq = ?";
pub(super) const SELECT_QUOTES: &str = "SELECT seq, source_seq, excerpt, location \
    FROM research_quotes WHERE notebook_id = ? ORDER BY seq";

pub(super) const INSERT_CLAIM: &str = "INSERT INTO research_claims \
    (notebook_id, seq, text, kind, question_seq, created_at) VALUES (?, ?, ?, ?, ?, ?)";
pub(super) const INSERT_CLAIM_QUOTE: &str =
    "INSERT INTO research_claim_quotes (notebook_id, claim_seq, quote_seq) VALUES (?, ?, ?)";
pub(super) const SELECT_CLAIMS: &str = "SELECT seq, text, kind, question_seq \
    FROM research_claims WHERE notebook_id = ? ORDER BY seq";
pub(super) const SELECT_CLAIM_QUOTES: &str = "SELECT claim_seq, quote_seq \
    FROM research_claim_quotes WHERE notebook_id = ? ORDER BY claim_seq, quote_seq";
