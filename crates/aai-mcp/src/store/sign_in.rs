//! Sign-ins to remote servers. Tokens and client secrets are never here.

use super::*;
use crate::oauth::ClientAuth;

/// What is remembered about one server's sign-in besides its secrets.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SignInRecord {
    /// The address the tokens were issued for; they are sent nowhere else.
    pub server_url: String,
    pub issuer: String,
    pub resource: String,
    pub client_id: String,
    pub client_auth: ClientAuth,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub scopes: Vec<String>,
    /// Scopes the server asked for since.
    pub missing_scopes: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
    /// The service no longer renews it: the owner has to sign in again.
    pub ended: bool,
    pub signed_in_by: String,
    pub signed_in_at: DateTime<Utc>,
}

impl McpStore {
    pub(crate) async fn sign_in(&self, id: McpServerId) -> McpResult<Option<SignInRecord>> {
        let row = sqlx::query(
            "SELECT server_url, issuer, resource, client_id, client_auth, token_endpoint, revocation_endpoint,
                    scopes, missing_scopes, expires_at, ended, signed_in_by, signed_in_at
             FROM mcp_sign_ins WHERE server_id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let list = |column: &str| -> McpResult<Vec<String>> {
            let text: String = row.try_get(column)?;
            Ok(serde_json::from_str(&text).map_err(StorageError::from)?)
        };
        Ok(Some(SignInRecord {
            server_url: row.try_get("server_url")?,
            issuer: row.try_get("issuer")?,
            resource: row.try_get("resource")?,
            client_id: row.try_get("client_id")?,
            client_auth: enum_parse(row.try_get("client_auth")?)?,
            token_endpoint: row.try_get("token_endpoint")?,
            revocation_endpoint: row.try_get("revocation_endpoint")?,
            scopes: list("scopes")?,
            missing_scopes: list("missing_scopes")?,
            expires_at: opt_ts(row.try_get("expires_at")?)?,
            ended: row.try_get("ended")?,
            signed_in_by: row.try_get("signed_in_by")?,
            signed_in_at: parse_ts(&row.try_get::<String, _>("signed_in_at")?)?,
        }))
    }

    pub(crate) async fn save_sign_in(&self, id: McpServerId, r: &SignInRecord) -> McpResult<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO mcp_sign_ins
                (server_id, server_url, issuer, resource, client_id, client_auth, token_endpoint, revocation_endpoint,
                 scopes, missing_scopes, expires_at, ended, signed_in_by, signed_in_at)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(id.to_string())
        .bind(&r.server_url)
        .bind(&r.issuer)
        .bind(&r.resource)
        .bind(&r.client_id)
        .bind(enum_str(&r.client_auth)?)
        .bind(&r.token_endpoint)
        .bind(&r.revocation_endpoint)
        .bind(serde_json::to_string(&r.scopes).map_err(StorageError::from)?)
        .bind(serde_json::to_string(&r.missing_scopes).map_err(StorageError::from)?)
        .bind(r.expires_at.map(ts))
        .bind(r.ended)
        .bind(&r.signed_in_by)
        .bind(ts(r.signed_in_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn delete_sign_in(&self, id: McpServerId) -> McpResult<()> {
        sqlx::query("DELETE FROM mcp_sign_ins WHERE server_id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
