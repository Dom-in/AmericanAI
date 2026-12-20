//! Tasks from pull request review comments (aai-ciwatch `comments`): the
//! owner's settings, audited, and the per-PR state. The checks themselves
//! run in the CI watch tick.

use super::{ci_err, parse_repo};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_ciwatch::{CommentSettings, PrCommentStatus};
use aai_core::CoreResult;
use aai_security::Actor;
use serde_json::json;

impl AppCore {
    pub async fn pr_comments_settings(&self, repo: &str) -> CoreResult<CommentSettings> {
        let id = parse_repo(repo)?;
        let store = self.repos.ci.store();
        store.comment_settings(id).await.map_err(ci_err)
    }

    pub async fn pr_comments_status(&self, repo: &str) -> CoreResult<Vec<PrCommentStatus>> {
        let id = parse_repo(repo)?;
        self.repos.ci.comment_status(id).await.map_err(ci_err)
    }

    /// Owner only; audited. Returns the settings as saved.
    pub async fn pr_comments_settings_set(
        &self,
        actor: &Actor,
        repo: &str,
        settings: CommentSettings,
    ) -> CoreResult<CommentSettings> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let before = self.pr_comments_settings(repo).await?;
        self.repos
            .ci
            .set_comment_settings(id, settings, aai_core::now())
            .await
            .map_err(ci_err)?;
        let after = self.pr_comments_settings(repo).await?;
        self.record_change(
            actor,
            ChangeRecord::new("pr_comments.settings.set", "repository")
                .id(id)
                .details(json!({ "before": before, "after": after })),
        )
        .await;
        Ok(after)
    }
}
