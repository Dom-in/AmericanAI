//! SQL of the Knowledge Base.

use super::{
    Audience, Checked, Document, DocumentId, DocumentInfo, DocumentParts, HandedOver,
    MAX_DOCUMENTS, MAX_READ_CHARS, PassageHit, Reader, SaveRefusal, Shown, Source, SourceState,
    Sources, passages,
};
use aai_core::id::CompanyId;
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::str::FromStr;
use uuid::Uuid;

type Result<T> = std::result::Result<T, StorageError>;

/// Rows a search looks at before the per-document limit is applied.
const CANDIDATES: u32 = 100;

/// THE read rule: employee `?2` of company `?1` may read document `d`. They
/// work there now, and the document is for everyone, for the department they
/// are in now, or for them by name.
macro_rules! may_read {
    () => {
        "d.company_id = ?1 AND EXISTS (
            SELECT 1 FROM employees e
            WHERE e.id = ?2 AND e.company_id = d.company_id
              AND e.status NOT IN ('retired', 'suspended')
              AND (d.audience = 'company'
                OR (d.audience = 'department' AND e.department_id = d.department_id)
                OR (d.audience = 'employees' AND EXISTS (
                    SELECT 1 FROM knowledge_readers r
                    WHERE r.document_seq = d.seq AND r.employee_id = e.id))))"
    };
}

/// What a person is shown: `?2` is 1 for every document of company `?1`.
macro_rules! shown {
    () => {
        "d.company_id = ?1 AND (?2 = 1 OR d.audience = 'company')"
    };
}

macro_rules! info_columns {
    () => {
        "d.seq, d.id, d.title, d.file_name, d.audience, d.department_id, d.chars, d.version,
         d.author, d.created_at, d.updated_at,
         (SELECT group_concat(r.employee_id) FROM knowledge_readers r
           WHERE r.document_seq = d.seq) AS readers"
    };
}

macro_rules! search_sql {
    ($($rule:tt)*) => {
        concat!(
            "SELECT d.id, d.title, d.version, d.updated_at, p.part, f.text,
                (SELECT COUNT(*) FROM knowledge_passages c WHERE c.document_seq = d.seq) AS parts
             FROM knowledge_fts f
             JOIN knowledge_passages p ON p.seq = f.rowid
             JOIN knowledge_documents d ON d.seq = p.document_seq
             WHERE knowledge_fts MATCH ?3 AND ",
            $($rule)*,
            " ORDER BY bm25(knowledge_fts, 3.0, 1.0), d.seq DESC, p.part LIMIT ?4"
        )
    };
}

fn stored<T: FromStr>(raw: &str, what: &str) -> Result<T> {
    raw.parse()
        .map_err(|_| StorageError::Corrupt(format!("{what} {raw:?} of a knowledge document")))
}

fn info(r: &SqliteRow) -> Result<DocumentInfo> {
    let audience = match r.get::<&str, _>("audience") {
        "company" => Audience::Company,
        "department" => Audience::Department {
            department: r
                .get::<Option<&str>, _>("department_id")
                .map(|d| stored(d, "department"))
                .transpose()?,
        },
        "employees" => Audience::Employees {
            employees: r
                .get::<Option<&str>, _>("readers")
                .unwrap_or_default()
                .split(',')
                .filter(|e| !e.is_empty())
                .map(|e| stored(e, "reader"))
                .collect::<Result<_>>()?,
        },
        other => return Err(StorageError::Corrupt(format!("audience {other:?}"))),
    };
    Ok(DocumentInfo {
        id: stored(r.get("id"), "id")?,
        title: r.get("title"),
        file_name: r.get("file_name"),
        audience,
        chars: r.get::<i64, _>("chars").unsigned_abs(),
        version: r.get("version"),
        author: r.get("author"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

fn all(shown: Shown) -> i64 {
    i64::from(shown == Shown::All)
}

/// Write a checked draft in one transaction: all of it, or nothing (a
/// refusal drops the transaction).
pub(super) async fn write(
    pool: &SqlitePool,
    company: CompanyId,
    replacing: Option<(DocumentId, u32)>,
    draft: &Checked,
) -> Result<std::result::Result<DocumentInfo, SaveRefusal>> {
    let company = company.to_string();
    let now = ts(aai_core::now());
    let chars = draft.body.chars().count() as i64;
    let (audience, department) = match &draft.audience {
        Audience::Company => ("company", None),
        Audience::Department { department } => ("department", department.map(|d| d.to_string())),
        Audience::Employees { .. } => ("employees", None),
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(d) = &department {
        let here = sqlx::query("SELECT 1 FROM departments WHERE id = ? AND company_id = ?")
            .bind(d)
            .bind(&company)
            .fetch_optional(&mut *tx)
            .await?;
        if here.is_none() {
            return Ok(Err(SaveRefusal::ReaderNotFound));
        }
    }
    let seq: i64 = if let Some((id, version)) = replacing {
        let row = sqlx::query(
            "UPDATE knowledge_documents SET title = ?, body = ?, file_name = ?, chars = ?,
                audience = ?, department_id = ?, author = ?, updated_at = ?,
                version = version + 1
             WHERE id = ? AND company_id = ? AND version = ? RETURNING seq",
        )
        .bind(&draft.title)
        .bind(&draft.body)
        .bind(&draft.file_name)
        .bind(chars)
        .bind(audience)
        .bind(&department)
        .bind(&draft.author)
        .bind(&now)
        .bind(id.to_string())
        .bind(&company)
        .bind(version)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(Err(SaveRefusal::ChangedMeanwhile));
        };
        let seq: i64 = row.get("seq");
        for old in [
            "DELETE FROM knowledge_passages WHERE document_seq = ?",
            "DELETE FROM knowledge_readers WHERE document_seq = ?",
        ] {
            sqlx::query(old).bind(seq).execute(&mut *tx).await?;
        }
        seq
    } else {
        let have: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_documents WHERE company_id = ?")
                .bind(&company)
                .fetch_one(&mut *tx)
                .await?;
        if have >= MAX_DOCUMENTS as i64 {
            return Ok(Err(SaveRefusal::TooMany {
                limit: MAX_DOCUMENTS,
            }));
        }
        sqlx::query(
            "INSERT INTO knowledge_documents (id, company_id, title, body, file_name, chars,
                audience, department_id, author, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7().to_string())
        .bind(&company)
        .bind(&draft.title)
        .bind(&draft.body)
        .bind(&draft.file_name)
        .bind(chars)
        .bind(audience)
        .bind(&department)
        .bind(&draft.author)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid()
    };
    if let Audience::Employees { employees } = &draft.audience {
        for (i, e) in employees.iter().enumerate() {
            if employees[..i].contains(e) {
                continue;
            }
            let added = sqlx::query(
                "INSERT INTO knowledge_readers (document_seq, employee_id)
                 SELECT ?, id FROM employees WHERE id = ? AND company_id = ?",
            )
            .bind(seq)
            .bind(e.to_string())
            .bind(&company)
            .execute(&mut *tx)
            .await?;
            if added.rows_affected() == 0 {
                return Ok(Err(SaveRefusal::ReaderNotFound));
            }
        }
    }
    index(&mut tx, seq, draft).await?;
    let row = sqlx::query(concat!(
        "SELECT ",
        info_columns!(),
        " FROM knowledge_documents d WHERE d.seq = ?"
    ))
    .bind(seq)
    .fetch_one(&mut *tx)
    .await?;
    let saved = info(&row)?;
    tx.commit().await?;
    Ok(Ok(saved))
}

async fn index(tx: &mut SqliteConnection, document: i64, draft: &Checked) -> Result<()> {
    for (i, text) in passages::split(&draft.body).iter().enumerate() {
        let passage =
            sqlx::query("INSERT INTO knowledge_passages (document_seq, part) VALUES (?, ?)")
                .bind(document)
                .bind(i as i64 + 1)
                .execute(&mut *tx)
                .await?
                .last_insert_rowid();
        sqlx::query("INSERT INTO knowledge_fts (rowid, title, text) VALUES (?, ?, ?)")
            .bind(passage)
            .bind(&draft.title)
            .bind(text)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

pub(super) async fn delete(pool: &SqlitePool, company: CompanyId, id: DocumentId) -> Result<bool> {
    // Passages and readers go by cascade, the index by its trigger.
    let done = sqlx::query("DELETE FROM knowledge_documents WHERE id = ? AND company_id = ?")
        .bind(id.to_string())
        .bind(company.to_string())
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub(super) async fn list(
    pool: &SqlitePool,
    company: CompanyId,
    shown: Shown,
) -> Result<Vec<DocumentInfo>> {
    sqlx::query(concat!(
        "SELECT ",
        info_columns!(),
        " FROM knowledge_documents d WHERE ",
        shown!(),
        " ORDER BY d.updated_at DESC, d.seq DESC"
    ))
    .bind(company.to_string())
    .bind(all(shown))
    .fetch_all(pool)
    .await?
    .iter()
    .map(info)
    .collect()
}

pub(super) async fn get(
    pool: &SqlitePool,
    company: CompanyId,
    id: DocumentId,
    shown: Shown,
) -> Result<Option<Document>> {
    let row = sqlx::query(concat!(
        "SELECT d.body, ",
        info_columns!(),
        " FROM knowledge_documents d WHERE ",
        shown!(),
        " AND d.id = ?3"
    ))
    .bind(company.to_string())
    .bind(all(shown))
    .bind(id.to_string())
    .fetch_optional(pool)
    .await?;
    row.map(|r| {
        let body: String = r.get("body");
        Ok(Document {
            info: info(&r)?,
            part_chars: passages::split(&body)
                .iter()
                .map(|p| p.chars().count())
                .collect(),
            body,
        })
    })
    .transpose()
}

fn hit(r: &SqliteRow) -> Result<PassageHit> {
    Ok(PassageHit {
        document: stored(r.get("id"), "id")?,
        title: r.get("title"),
        part: r.get("part"),
        parts: r.get("parts"),
        version: r.get("version"),
        text: r.get("text"),
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

pub(super) async fn search(
    pool: &SqlitePool,
    company: CompanyId,
    expression: &str,
    shown: Shown,
) -> Result<Vec<PassageHit>> {
    sqlx::query(search_sql!(shown!()))
        .bind(company.to_string())
        .bind(all(shown))
        .bind(expression)
        .bind(CANDIDATES)
        .fetch_all(pool)
        .await?
        .iter()
        .map(hit)
        .collect()
}

pub(super) async fn search_as(
    pool: &SqlitePool,
    reader: Reader,
    expression: &str,
) -> Result<Vec<PassageHit>> {
    sqlx::query(search_sql!(may_read!()))
        .bind(reader.company.to_string())
        .bind(reader.employee.to_string())
        .bind(expression)
        .bind(CANDIDATES)
        .fetch_all(pool)
        .await?
        .iter()
        .map(hit)
        .collect()
}

pub(super) async fn read_as(
    pool: &SqlitePool,
    reader: Reader,
    id: DocumentId,
    from: u32,
) -> Result<Option<DocumentParts>> {
    // One statement, so the rule and the text are of the same moment.
    let rows = sqlx::query(concat!(
        "SELECT d.title, d.version, d.updated_at, p.part, f.text,
            (SELECT COUNT(*) FROM knowledge_passages c WHERE c.document_seq = d.seq) AS parts
         FROM knowledge_documents d
         JOIN knowledge_passages p ON p.document_seq = d.seq
         JOIN knowledge_fts f ON f.rowid = p.seq
         WHERE d.id = ?3 AND p.part >= ?4 AND ",
        may_read!(),
        " ORDER BY p.part"
    ))
    .bind(reader.company.to_string())
    .bind(reader.employee.to_string())
    .bind(id.to_string())
    .bind(from)
    .fetch_all(pool)
    .await?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let mut out = DocumentParts {
        title: first.get("title"),
        first: first.get("part"),
        last: first.get("part"),
        parts: first.get("parts"),
        version: first.get("version"),
        text: String::new(),
        updated_at: parse_ts(first.get("updated_at"))?,
    };
    let mut room = MAX_READ_CHARS;
    for r in &rows {
        let text: &str = r.get("text");
        let len = text.chars().count();
        if len > room {
            break;
        }
        room -= len;
        out.text.push_str(text);
        out.last = r.get("part");
    }
    Ok(Some(out))
}

pub(super) async fn record_handed_over(
    pool: &SqlitePool,
    company: CompanyId,
    work: &str,
    pieces: &[HandedOver],
) -> Result<()> {
    let now = ts(aai_core::now());
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for p in pieces {
        sqlx::query(
            "INSERT INTO knowledge_handed_over
                (company_id, work, document_id, title, version, first_part, last_part, at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (work, document_id, version, first_part, last_part) DO NOTHING",
        )
        .bind(company.to_string())
        .bind(work)
        .bind(p.document.to_string())
        .bind(&p.title)
        .bind(p.version)
        .bind(p.first)
        .bind(p.last)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn sources(
    pool: &SqlitePool,
    company: CompanyId,
    work: &str,
    shown: Shown,
) -> Result<Sources> {
    let rows = sqlx::query(
        "SELECT h.document_id, h.title, h.version, h.first_part, h.last_part,
            d.version AS now_version, d.updated_at, d.title AS now_title,
            (?2 = 1 OR d.audience IS 'company') AS visible,
            EXISTS (SELECT 1 FROM knowledge_documents o
                WHERE o.company_id = h.company_id AND o.id <> h.document_id
                  AND (?2 = 1 OR o.audience = 'company')
                  AND o.title = CASE WHEN ?2 = 1 THEN h.title ELSE d.title END COLLATE NOCASE
            ) AS same_name
         FROM knowledge_handed_over h
         LEFT JOIN knowledge_documents d ON d.id = h.document_id AND d.company_id = h.company_id
         WHERE h.company_id = ?1 AND h.work = ?3
         ORDER BY h.seq",
    )
    .bind(company.to_string())
    .bind(all(shown))
    .bind(work)
    .fetch_all(pool)
    .await?;
    let mut out = Sources::default();
    let mut hidden: Vec<String> = Vec::new();
    for r in &rows {
        let id: String = r.get("document_id");
        if !r.get::<bool, _>("visible") {
            if !hidden.contains(&id) {
                hidden.push(id);
            }
            continue;
        }
        let document: DocumentId = stored(&id, "id")?;
        let version: u32 = r.get("version");
        let piece = (r.get("first_part"), r.get("last_part"));
        // Another version is another entry: its parts are not these parts.
        if let Some(known) = out
            .documents
            .iter_mut()
            .find(|s| s.document == document && s.version == version)
        {
            known.parts.push(piece);
            continue;
        }
        let now: Option<u32> = r.get("now_version");
        out.documents.push(Source {
            document,
            // An earlier name may be from when the document was not for them.
            title: match r.get::<Option<String>, _>("now_title") {
                Some(now_title) if shown != Shown::All => now_title,
                _ => r.get("title"),
            },
            version,
            parts: vec![piece],
            state: match now {
                None => SourceState::Deleted,
                Some(now) if now == version => SourceState::Unchanged,
                Some(_) => SourceState::Changed,
            },
            saved_at: r
                .get::<Option<&str>, _>("updated_at")
                .map(parse_ts)
                .transpose()?,
            same_name: r.get("same_name"),
        });
    }
    out.hidden = hidden.len();
    Ok(out)
}
