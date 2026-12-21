//! Shared fixtures for the integration tests. Everything lives in a
//! temporary directory; nothing touches real application data.
#![allow(dead_code)]

pub mod deflate;

use aai_backup::{BackupConfig, BackupService, Clock, DataLayout, DataRoot};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct Env {
    pub dir: tempfile::TempDir,
    pub layout: DataLayout,
    pub backups: PathBuf,
}

impl Env {
    /// `<tmp>/data/americanai.db`, roots `workspaces` (excluding `target` and
    /// `*.tmp`) and `skills`, and a separate `<tmp>/backups` destination.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = std::path::absolute(dir.path()).unwrap();
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let layout = DataLayout::new(data.join("americanai.db"))
            .with_root(
                DataRoot::new("workspaces", data.join("workspaces")).exclude(["target", "*.tmp"]),
            )
            .with_root(DataRoot::new("skills", data.join("skills")));
        Self {
            backups: base.join("backups"),
            dir,
            layout,
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.layout.db_path
    }

    pub fn data_dir(&self) -> PathBuf {
        self.layout.db_path.parent().unwrap().to_path_buf()
    }

    pub fn workspaces(&self) -> PathBuf {
        self.layout.root("workspaces").unwrap().path.clone()
    }

    pub fn skills(&self) -> PathBuf {
        self.layout.root("skills").unwrap().path.clone()
    }

    pub async fn open_db(&self) -> Db {
        Db::open(self.db_path()).await.unwrap()
    }

    pub fn config(&self) -> BackupConfig {
        BackupConfig::new(self.layout.clone(), marker_key()).unwrap()
    }

    pub fn service(&self, db: &Db) -> BackupService {
        BackupService::new(db.clone(), self.config()).unwrap()
    }

    /// A small tree of workspace and skill files, including content the
    /// exclusion patterns remove, an empty directory, a non-ASCII name and a
    /// file larger than the writer's small-file threshold.
    pub fn write_files(&self) {
        let ws = self.workspaces();
        std::fs::create_dir_all(ws.join("acme/src")).unwrap();
        std::fs::create_dir_all(ws.join("acme/target/debug")).unwrap();
        std::fs::create_dir_all(ws.join("acme/empty-dir")).unwrap();
        std::fs::write(
            ws.join("acme/src/main.rs"),
            b"fn main() { println!(\"hello\"); }\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("acme/README.md"),
            "# Acme\n\nNotatki: zażółć gęślą jaźń\n",
        )
        .unwrap();
        std::fs::write(ws.join("acme/target/debug/acme.exe"), vec![0xAB; 4096]).unwrap();
        std::fs::write(ws.join("acme/scratch.tmp"), b"temporary").unwrap();
        std::fs::write(ws.join("acme/zażółć.txt"), "unicode name").unwrap();
        std::fs::write(ws.join("acme/large.bin"), patterned(3 * 1024 * 1024 + 17)).unwrap();
        let skills = self.skills();
        std::fs::create_dir_all(skills.join("review")).unwrap();
        std::fs::write(skills.join("review/SKILL.md"), b"# Review skill\n").unwrap();
    }
}

/// Deterministic, poorly compressible bytes.
pub fn patterned(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// All regular files under `dir` as `relative/path -> bytes`.
pub fn read_tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(listing) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in listing {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

pub const T: &str = "2026-01-01T00:00:00.000000Z";

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Ids of a seeded company.
pub struct Company {
    pub id: String,
    pub departments: Vec<String>,
    pub employees: Vec<String>,
    pub project: String,
    pub tasks: Vec<String>,
    pub channel: String,
}

/// Insert a company with departments, a small hierarchy of employees, a
/// project, tasks (parent, dependency, assignee), memories in several scopes
/// and a channel with messages that mention ids in free text and JSON.
pub async fn seed_company(pool: &SqlitePool, name: &str) -> Company {
    let id = new_id();
    sqlx::query("INSERT INTO companies (id, name, description, mission, monthly_budget_usd, policy, created_at, updated_at) VALUES (?, ?, 'desc', 'mission', 12.5, '{}', ?, ?)")
        .bind(&id).bind(name).bind(T).bind(T).execute(pool).await.unwrap();

    let departments = vec![new_id(), new_id()];
    for (i, d) in departments.iter().enumerate() {
        sqlx::query("INSERT INTO departments (id, company_id, name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
            .bind(d).bind(&id).bind(format!("Dept {i}")).bind(T).bind(T).execute(pool).await.unwrap();
    }
    let employees = vec![new_id(), new_id(), new_id()];
    for (i, e) in employees.iter().enumerate() {
        sqlx::query(
            "INSERT INTO employees (id, company_id, department_id, manager_id, name, title, role_kind, profile, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 'Title', ?, ?, 'active', ?, ?)",
        )
        .bind(e).bind(&id).bind(&departments[i % 2])
        .bind(if i == 0 { None } else { Some(employees[0].clone()) })
        .bind(format!("Employee {i}"))
        .bind(if i == 0 { "ceo" } else { "specialist" })
        .bind(format!(r#"{{"reports_to":"{}","skills":["rust"]}}"#, employees[0]))
        .bind(T).bind(T).execute(pool).await.unwrap();
    }
    sqlx::query("UPDATE departments SET head_id = ? WHERE id = ?")
        .bind(&employees[0])
        .bind(&departments[0])
        .execute(pool)
        .await
        .unwrap();

    let project = new_id();
    sqlx::query("INSERT INTO projects (id, company_id, name, status, created_at, updated_at) VALUES (?, ?, 'Launch', 'active', ?, ?)")
        .bind(&project).bind(&id).bind(T).bind(T).execute(pool).await.unwrap();

    let tasks = vec![new_id(), new_id(), new_id()];
    for (i, t) in tasks.iter().enumerate() {
        sqlx::query(
            "INSERT INTO tasks (id, company_id, project_id, parent_id, department_id, assignee_id, title, description, priority, status, spec, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'high', 'todo', '{}', ?, ?)",
        )
        .bind(t).bind(&id).bind(&project)
        .bind(if i == 2 { Some(tasks[0].clone()) } else { None })
        .bind(&departments[0]).bind(&employees[i])
        .bind(format!("Task {i}"))
        .bind(format!("see task {} for context", tasks[0]))
        .bind(T).bind(T).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause) VALUES (?, ?, NULL, 'todo', ?, ?, 'created')")
            .bind(t).bind(&id).bind(T).bind(format!(r#"{{"kind":"employee","id":"{}"}}"#, employees[0])).execute(pool).await.unwrap();
    }
    sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
        .bind(&tasks[1])
        .bind(&tasks[0])
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_links (id, task_id, kind, reference, added_by, created_at) VALUES (?, ?, 'url', 'https://example.com', 'owner', ?)")
        .bind(new_id()).bind(&tasks[0]).bind(T).execute(pool).await.unwrap();

    for (level, scope) in [
        ("company", &id),
        ("employee", &employees[1]),
        ("task", &tasks[0]),
        ("department", &departments[1]),
    ] {
        sqlx::query(
            "INSERT INTO memories (id, scope_level, scope_id, kind, title, content, importance, confidence, source, content_hash, created_at, updated_at)
             VALUES (?, ?, ?, 'fact', ?, ?, 0.75, 0.5, '{}', 'hash', ?, ?)",
        )
        .bind(new_id()).bind(level).bind(scope).bind(format!("{level} memory")).bind(format!("remembered about {scope}"))
        .bind(T).bind(T).execute(pool).await.unwrap();
    }

    let channel = new_id();
    sqlx::query("INSERT INTO comms_channels (id, company_id, kind, scope_id, name, created_by, created_at) VALUES (?, ?, 'project', ?, 'launch', 'owner', ?)")
        .bind(&channel).bind(&id).bind(&project).bind(T).execute(pool).await.unwrap();
    for participant in [
        "owner".to_string(),
        format!("employee:{}", employees[0]),
        format!("employee:{}", employees[1]),
    ] {
        sqlx::query(
            "INSERT INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)",
        )
        .bind(&channel)
        .bind(participant)
        .bind(T)
        .execute(pool)
        .await
        .unwrap();
    }
    for i in 0..3 {
        sqlx::query("INSERT INTO comms_messages (id, channel_id, author, kind, body, refs, created_at) VALUES (?, ?, ?, 'text', ?, ?, ?)")
            .bind(new_id()).bind(&channel).bind(format!("employee:{}", employees[i % 2]))
            .bind(format!("message {i} about the launch"))
            .bind(format!(r#"{{"tasks":["{}"],"mentions":["employee:{}"]}}"#, tasks[0], employees[1]))
            .bind(T).execute(pool).await.unwrap();
    }
    Company {
        id,
        departments,
        employees,
        project,
        tasks,
        channel,
    }
}

/// Canonical text dump of every ordinary table except the ones named in
/// `skip`: table -> sorted rows, every value rendered with SQLite's `quote()`
/// (exact for text, numbers, blobs and NULL).
pub async fn dump(pool: &SqlitePool, skip: &[&str]) -> BTreeMap<String, Vec<String>> {
    let tables: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").fetch_all(pool).await.unwrap();
    let virtual_tables: Vec<String> = tables
        .iter()
        .filter(|(_, sql)| {
            sql.as_deref()
                .is_some_and(|s| s.to_uppercase().starts_with("CREATE VIRTUAL"))
        })
        .map(|(n, _)| n.clone())
        .collect();
    let mut out = BTreeMap::new();
    for (table, _) in &tables {
        if skip.contains(&table.as_str())
            || virtual_tables
                .iter()
                .any(|v| table == v || table.starts_with(&format!("{v}_")))
        {
            continue;
        }
        let columns: Vec<(String,)> =
            sqlx::query_as("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
                .bind(table)
                .fetch_all(pool)
                .await
                .unwrap();
        let expr = columns
            .iter()
            .map(|(c,)| format!("quote(\"{c}\")"))
            .collect::<Vec<_>>()
            .join(" || '|' || ");
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {expr} FROM \"{table}\""
        )))
        .fetch_all(pool)
        .await
        .unwrap();
        let mut lines: Vec<String> = rows.iter().map(|r| r.get::<String, _>(0)).collect();
        lines.sort();
        out.insert(table.clone(), lines);
    }
    out
}

/// Tables written by the backup service itself (they legitimately differ
/// between "the moment of the snapshot" and "after the backup finished").
pub const BACKUP_TABLES: &[&str] = &["backup_history", "backup_log"];

pub async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(sql.to_string()))
        .fetch_one(pool)
        .await
        .unwrap();
    n
}

/// A clock tests can move.
pub struct FakeClock(Mutex<DateTime<Utc>>);

impl FakeClock {
    pub fn at(s: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(s.parse().unwrap())))
    }

    pub fn set(&self, s: &str) {
        *self.0.lock().unwrap() = s.parse().unwrap();
    }

    pub fn advance(&self, d: chrono::Duration) {
        let mut now = self.0.lock().unwrap();
        *now += d;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

// ---- Working with archives using only standard tar/gzip, as an outside tool would ----

pub const GZIP_HEADER: [u8; 10] = [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];

#[derive(Clone)]
pub struct RawEntry {
    pub name: Vec<u8>,
    pub kind: tar::EntryType,
    pub data: Vec<u8>,
    pub link: Option<Vec<u8>>,
}

impl RawEntry {
    pub fn file(name: &str, data: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.as_bytes().to_vec(),
            kind: tar::EntryType::Regular,
            data: data.into(),
            link: None,
        }
    }

    pub fn name_str(&self) -> String {
        String::from_utf8_lossy(&self.name).into_owned()
    }
}

/// The decompressed tar stream of an unencrypted archive.
pub fn gunzip(archive: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(archive).unwrap())
        .read_to_end(&mut out)
        .unwrap();
    out
}

/// Entries of an unencrypted archive, read with the plain `tar` crate.
pub fn unpack(archive: &Path) -> Vec<RawEntry> {
    let bytes = gunzip(archive);
    let mut tar = tar::Archive::new(bytes.as_slice());
    tar.entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let mut data = Vec::new();
            e.read_to_end(&mut data).unwrap();
            RawEntry {
                name: e.path_bytes().into_owned(),
                kind: e.header().entry_type(),
                data,
                link: None,
            }
        })
        .collect()
}

/// Write entries as an archive in this crate's container format. Names are
/// written into the header verbatim (no validation), so hostile archives can
/// be built.
pub fn pack(dest: &Path, entries: &[RawEntry]) {
    let file = std::fs::File::create(dest).unwrap();
    let gz = flate2::GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(file, flate2::Compression::new(3));
    let mut builder = tar::Builder::new(gz);
    for entry in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(entry.kind);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_size(entry.data.len() as u64);
        {
            let raw = header.as_old_mut();
            assert!(
                entry.name.len() <= raw.name.len(),
                "test entry name too long for a plain header"
            );
            raw.name[..entry.name.len()].copy_from_slice(&entry.name);
            if let Some(link) = &entry.link {
                raw.linkname[..link.len()].copy_from_slice(link);
            }
        }
        header.set_cksum();
        builder.append(&header, entry.data.as_slice()).unwrap();
    }
    let gz = builder.into_inner().unwrap();
    let mut file = gz.finish().unwrap();
    file.flush().unwrap();
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Replace the manifest (and its digest) in a list of entries after `edit`.
pub fn edit_manifest(entries: &mut [RawEntry], edit: impl FnOnce(&mut serde_json::Value)) {
    let position = entries
        .iter()
        .position(|e| e.name == b"manifest.json")
        .unwrap();
    let mut manifest: serde_json::Value = serde_json::from_slice(&entries[position].data).unwrap();
    edit(&mut manifest);
    entries[position].data = serde_json::to_vec_pretty(&manifest).unwrap();
    let digest = format!("{}\n", sha256_hex(&entries[position].data));
    let digest_position = entries
        .iter()
        .position(|e| e.name == b"manifest.sha256")
        .unwrap();
    entries[digest_position].data = digest.into_bytes();
}

/// The restore-marker key every test environment uses (as the application
/// would derive it from its key provider).
pub fn marker_key() -> aai_backup::MarkerKey {
    aai_backup::MarkerKey::derive(b"test restore marker secret").unwrap()
}

/// Apply the staged restore as the application does for the one it staged
/// last: the expected id is the pending marker's own.
pub async fn apply_pending(db_path: &Path) -> aai_backup::BackupResult<aai_backup::ApplyOutcome> {
    let key = marker_key();
    let expected = aai_backup::read_pending(db_path, &key)
        .ok()
        .flatten()
        .map(|m| m.restore_id);
    aai_backup::apply_staged_at_startup(db_path, &key, expected.as_deref()).await
}
