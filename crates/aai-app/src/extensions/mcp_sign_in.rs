//! Signing in to a remote MCP server with the browser.
//!
//! A person's audited decision like every other change in `mcp`. The owner is
//! first shown which service signs them in and what it will be asked for
//! ([`AppCore::mcp_sign_in_plan`]); the sign-in names that service and is
//! refused if the server names another one by then. A sign-in opens nothing
//! to employees: tools still need review, approval and grants.

use crate::AppCore;
use crate::extensions::mcp::decided_by;
use aai_core::{CoreError, CoreResult};
use aai_mcp::SignInRequest;
pub use aai_mcp::{McpServerId, OwnClient, SignInPlan, SignInStatus, SignOutReport};
pub use aai_oauth::{AnswerPage, OAuthError, open_in_browser};
use aai_security::Actor;
use serde_json::json;

const MAX_FIELD: usize = 1024;

fn clean(client: OwnClient) -> CoreResult<OwnClient> {
    let field = |value: &str| {
        let value = value.trim();
        let fits = value.len() <= MAX_FIELD && value.chars().all(|c| matches!(c, ' '..='~'));
        fits.then(|| value.to_string()).ok_or_else(|| {
            CoreError::Invalid("the app id or app secret has characters it cannot have".into())
        })
    };
    let id = field(&client.id)?;
    if id.is_empty() {
        return Err(CoreError::Invalid("enter the app id".into()));
    }
    let secret = field(client.secret.as_deref().unwrap_or_default())?;
    Ok(OwnClient {
        id,
        secret: Some(secret).filter(|s| !s.is_empty()),
    })
}

impl AppCore {
    /// Ask a server who signs people in to it and what it will ask for.
    pub async fn mcp_sign_in_plan(&self, actor: &Actor, id: McpServerId) -> CoreResult<SignInPlan> {
        self.authorise_mcp(
            actor,
            "sign_in_check",
            json!({ "server_id": id.to_string() }),
        )
        .await?;
        let r = self.mcp.sign_in_plan(id).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "sign_in_check", &r).await;
        r
    }

    /// Sign in at `issuer`, on the page at `page_host`, as the owner was shown
    /// in the plan. Returns when the
    /// owner finished in the browser, cancelled or took too long. `open`
    /// opens the page ([`open_in_browser`] in the app).
    #[allow(clippy::too_many_arguments)]
    pub async fn mcp_sign_in(
        &self,
        actor: &Actor,
        id: McpServerId,
        issuer: String,
        page_host: String,
        own_client: Option<OwnClient>,
        page: AnswerPage,
        open: &(dyn Fn(&str) -> Result<(), OAuthError> + Send + Sync),
    ) -> CoreResult<SignInStatus> {
        let own_client = own_client.map(clean).transpose()?;
        self.authorise_mcp(
            actor,
            "sign_in",
            json!({
                "server_id": id.to_string(),
                "issuer": issuer,
                "page_host": page_host,
                "own_client": own_client.as_ref().map(|c| &c.id),
            }),
        )
        .await?;
        let request = SignInRequest {
            issuer,
            page_host,
            own_client,
            page,
            by: decided_by(actor),
        };
        let r = self
            .mcp
            .sign_in(id, request, open)
            .await
            .map_err(CoreError::from);
        self.audit_mcp_failure(actor, "sign_in", &r).await;
        r
    }

    /// Stop waiting for the browser.
    pub async fn mcp_sign_in_cancel(&self, actor: &Actor, id: McpServerId) -> CoreResult<()> {
        self.authorise_mcp(
            actor,
            "sign_in_cancel",
            json!({ "server_id": id.to_string() }),
        )
        .await?;
        self.mcp.cancel_sign_in(id);
        Ok(())
    }

    /// Sign out: the tokens are withdrawn at the service if it offers that,
    /// and deleted here in any case. `None` when there was no sign-in.
    pub async fn mcp_sign_out(
        &self,
        actor: &Actor,
        id: McpServerId,
    ) -> CoreResult<Option<SignOutReport>> {
        self.authorise_mcp(actor, "sign_out", json!({ "server_id": id.to_string() }))
            .await?;
        let r = self.mcp.sign_out(id).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "sign_out", &r).await;
        r
    }
}
