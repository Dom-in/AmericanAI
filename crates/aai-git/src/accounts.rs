//! Persisted provider accounts and connected repositories.
//!
//! Several accounts can be connected (personal + organisation, github.com +
//! an Enterprise server) and a project can have several repositories. Tokens
//! are never stored here: a row only records the reference under which the
//! token lives in the [`crate::TokenStore`].

use crate::ids::{GitAccountId, RepositoryId, enum_parse, enum_str, parse_id, parse_opt_id};
use crate::policy::RepoPolicy;
use crate::pr::{PrMode, Templates};
use crate::provider::{MergeStrategy, ProviderKind, RepoRef};
use crate::service::AccountAccess;
use aai_core::id::{CompanyId, ProjectId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::path::PathBuf;

/// How an account authenticates.
///
/// Only token authentication exists today. GitHub App installations and the
/// OAuth device flow are planned: both end in a bearer token, so they will be
/// added as further variants here (with their own refresh metadata) plus a
/// flow that obtains the token - the provider client and every caller stay as
/// they are. They are intentionally not listed until they work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    /// Classic or fine-grained personal access token.
    PersonalAccessToken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitAccount {
    pub id: GitAccountId,
    pub provider: ProviderKind,
    pub display_name: String,
    pub auth_kind: AuthKind,
    /// API base URL; `None` = the provider's hosted service.
    pub base_url: Option<String>,
    /// Login reported by the provider when the token was verified.
    pub login: Option<String>,
    /// Whether a token is stored. The token itself never leaves the token store.
    pub has_token: bool,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl GitAccount {
    pub fn token_ref(&self) -> String {
        crate::token::token_ref(self.id)
    }
}

/// A repository connected to a project, with its automation settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectedRepo {
    pub id: RepositoryId,
    /// `None` for a local-only repository (no provider features).
    pub account_id: Option<GitAccountId>,
    /// The company that works in it. A repository in a project belongs to the
    /// project's company, and the only company gets every repository (the
    /// database keeps both rules); `None` means the owner has not chosen.
    pub company_id: Option<CompanyId>,
    pub project_id: Option<ProjectId>,
    pub owner: String,
    pub name: String,
    pub default_branch: String,
    /// Local clone that agents' worktrees are created from.
    pub local_path: Option<PathBuf>,
    pub pr_mode: PrMode,
    pub merge_strategy: MergeStrategy,
    pub policy: RepoPolicy,
    pub templates: Templates,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ConnectedRepo {
    pub fn repo_ref(&self) -> RepoRef {
        RepoRef::new(&self.owner, &self.name)
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

#[derive(Clone)]
pub struct AccountStore {
    pool: SqlitePool,
}

const ACCOUNT_COLS: &str = "id, provider, display_name, auth_kind, base_url, login, token_ref, enabled, created_at, updated_at";

impl AccountStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, a: &GitAccount) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO git_accounts ({ACCOUNT_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(a.id.to_string())
        .bind(enum_str(&a.provider)?)
        .bind(&a.display_name)
        .bind(enum_str(&a.auth_kind)?)
        .bind(&a.base_url)
        .bind(&a.login)
        .bind(a.has_token.then(|| a.token_ref()))
        .bind(a.enabled)
        .bind(ts(a.created_at))
        .bind(ts(a.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update(&self, a: &GitAccount) -> Result<(), StorageError> {
        sqlx::query("UPDATE git_accounts SET display_name=?, base_url=?, login=?, token_ref=?, enabled=?, updated_at=? WHERE id=?")
            .bind(&a.display_name)
            .bind(&a.base_url)
            .bind(&a.login)
            .bind(a.has_token.then(|| a.token_ref()))
            .bind(a.enabled)
            .bind(ts(aai_core::now()))
            .bind(a.id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get(&self, id: GitAccountId) -> Result<Option<GitAccount>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ACCOUNT_COLS} FROM git_accounts WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| account_from_row(&r)).transpose()
    }

    pub async fn list(&self) -> Result<Vec<GitAccount>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ACCOUNT_COLS} FROM git_accounts ORDER BY created_at"
        )))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(account_from_row).collect()
    }

    /// Keep the last check of what the account's token can do; `None` forgets it.
    pub async fn save_access(
        &self,
        id: GitAccountId,
        access: Option<&AccountAccess>,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE git_accounts SET access_json=? WHERE id=?")
            .bind(access.map(serde_json::to_string).transpose()?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn saved_access(
        &self,
        id: GitAccountId,
    ) -> Result<Option<AccountAccess>, StorageError> {
        let json: Option<Option<String>> =
            sqlx::query_scalar("SELECT access_json FROM git_accounts WHERE id=?")
                .bind(id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        Ok(json
            .flatten()
            .map(|j| serde_json::from_str(&j))
            .transpose()?)
    }

    /// Deletes the account and (by cascade) its repositories, watches and claims.
    pub async fn delete(&self, id: GitAccountId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM git_accounts WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

fn account_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<GitAccount, StorageError> {
    let id: String = r.get("id");
    Ok(GitAccount {
        id: parse_id(&id, "git account")?,
        provider: enum_parse(r.get("provider"))?,
        display_name: r.get("display_name"),
        auth_kind: enum_parse(r.get("auth_kind"))?,
        base_url: r.get("base_url"),
        login: r.get("login"),
        has_token: r.get::<Option<String>, _>("token_ref").is_some(),
        enabled: r.get("enabled"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

#[derive(Clone)]
pub struct RepoStore {
    pool: SqlitePool,
}

const REPO_COLS: &str = "id, account_id, company_id, project_id, owner, name, default_branch, local_path, pr_mode, merge_strategy, policy, templates, created_at, updated_at";

impl RepoStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, r: &ConnectedRepo) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO git_repositories ({REPO_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(r.id.to_string())
        .bind(r.account_id.map(|a| a.to_string()))
        .bind(r.company_id.map(|c| c.to_string()))
        .bind(r.project_id.map(|p| p.to_string()))
        .bind(&r.owner)
        .bind(&r.name)
        .bind(&r.default_branch)
        .bind(
            r.local_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        )
        .bind(enum_str(&r.pr_mode)?)
        .bind(enum_str(&r.merge_strategy)?)
        .bind(serde_json::to_string(&r.policy)?)
        .bind(serde_json::to_string(&r.templates)?)
        .bind(ts(r.created_at))
        .bind(ts(r.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Update the mutable settings of a connected repository. Whose it is
    /// changes only through [`RepoStore::assign`]: a caller may hold a record
    /// read before the owner chose (a download takes minutes).
    pub async fn update(&self, r: &ConnectedRepo) -> Result<bool, StorageError> {
        let res = sqlx::query(
            "UPDATE git_repositories SET default_branch=?, local_path=?, pr_mode=?, merge_strategy=?, policy=?, templates=?, updated_at=? WHERE id=?",
        )
        .bind(&r.default_branch)
        .bind(r.local_path.as_ref().map(|p| p.to_string_lossy().into_owned()))
        .bind(enum_str(&r.pr_mode)?)
        .bind(enum_str(&r.merge_strategy)?)
        .bind(serde_json::to_string(&r.policy)?)
        .bind(serde_json::to_string(&r.templates)?)
        .bind(ts(aai_core::now()))
        .bind(r.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn get(&self, id: RepositoryId) -> Result<Option<ConnectedRepo>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {REPO_COLS} FROM git_repositories WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| repo_from_row(&r)).transpose()
    }

    pub async fn list(&self) -> Result<Vec<ConnectedRepo>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {REPO_COLS} FROM git_repositories ORDER BY created_at"
        )))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(repo_from_row).collect()
    }

    pub async fn list_for_project(
        &self,
        project: ProjectId,
    ) -> Result<Vec<ConnectedRepo>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {REPO_COLS} FROM git_repositories WHERE project_id=? ORDER BY created_at"
        )))
        .bind(project.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(repo_from_row).collect()
    }

    pub async fn list_for_company(
        &self,
        company: CompanyId,
    ) -> Result<Vec<ConnectedRepo>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {REPO_COLS} FROM git_repositories WHERE company_id=? ORDER BY created_at"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(repo_from_row).collect()
    }

    /// Give a repository to a company and, within it, a project.
    pub async fn assign(
        &self,
        id: RepositoryId,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE git_repositories SET company_id=?, project_id=?, updated_at=? WHERE id=?",
        )
        .bind(company.to_string())
        .bind(project.map(|p| p.to_string()))
        .bind(ts(aai_core::now()))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Connected repositories named `owner/name` (case-insensitive, as on GitHub),
    /// across accounts. Used to route webhook deliveries.
    pub async fn find_by_full_name(
        &self,
        owner: &str,
        name: &str,
    ) -> Result<Vec<ConnectedRepo>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {REPO_COLS} FROM git_repositories WHERE lower(owner)=lower(?) AND lower(name)=lower(?) ORDER BY created_at"
        )))
        .bind(owner)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(repo_from_row).collect()
    }

    pub async fn delete(&self, id: RepositoryId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM git_repositories WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

fn repo_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ConnectedRepo, StorageError> {
    let id: String = r.get("id");
    Ok(ConnectedRepo {
        id: parse_id(&id, "repository")?,
        account_id: parse_opt_id(r.get("account_id"), "git account")?,
        company_id: parse_opt_id(r.get("company_id"), "company")?,
        project_id: parse_opt_id(r.get("project_id"), "project")?,
        owner: r.get("owner"),
        name: r.get("name"),
        default_branch: r.get("default_branch"),
        local_path: r.get::<Option<String>, _>("local_path").map(PathBuf::from),
        pr_mode: enum_parse(r.get("pr_mode"))?,
        merge_strategy: enum_parse(r.get("merge_strategy"))?,
        policy: serde_json::from_str(r.get("policy"))?,
        templates: serde_json::from_str(r.get("templates"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
