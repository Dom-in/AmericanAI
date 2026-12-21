//! Files the owner attaches to a message.
//!
//! A file is added first ("staged": recognised by its content, size-checked
//! and written to `<data folder>/attachments/<id>`) and belongs to nothing
//! until the message it was picked for is sent. It is deleted with that
//! message or conversation.
//!
//! What leaves this computer: a file goes to the one account the person
//! picked for the message ([`AppCore::attachments_check`] says which, before
//! sending). Files already in the conversation go again with every message;
//! an account that never had them gets them only after the person was told
//! ([`crate::TurnRequest::older_files_ok`]). While a conversation holds files the router may not fall back
//! to another account, because nobody agreed to that provider.
//!
//! File contents are untrusted: text is fenced as material, pictures are
//! data, nothing is ever opened or run. Employees' tools cannot delete or
//! overwrite the folder (hard-refused), and the workspace fence and approvals
//! hold back reading it, as for the database.

mod content;
mod parts;
mod store;
mod voice;

pub use content::{
    AttachmentKind, MAX_IMAGE_BYTES, MAX_PER_TARGET, MAX_TEXT_BYTES, MAX_WAITING_BYTES,
    MAX_WAITING_FILES, Refusal, clean_name, recognise,
};
pub use store::{ATTACHMENTS_DIR_NAME, AttachmentStore};
pub use voice::{RecordedVoice, VoiceRecording};

use crate::AppCore;
use crate::conversations::ConversationId;
use aai_core::id::{AccountId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::{ProviderAccount, Support};
use aai_security::{Actor, Confidence, UserId, find_secrets};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttachmentId(pub Uuid);

impl AttachmentId {
    fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl fmt::Display for AttachmentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for AttachmentId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attachment {
    pub id: AttachmentId,
    /// For showing only.
    pub name: String,
    pub kind: AttachmentKind,
    pub media_type: String,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
}

/// What a sent file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachmentTarget {
    ConversationMessage(MessageId),
    /// Only voice recordings; employees read their text in the message.
    EmployeeMessage(MessageId),
}

impl AttachmentTarget {
    fn columns(&self) -> (&'static str, String) {
        match self {
            Self::ConversationMessage(id) => ("conversation_message", id.to_string()),
            Self::EmployeeMessage(id) => ("employee_message", id.to_string()),
        }
    }
    fn from_columns(kind: &str, id: &str) -> Option<Self> {
        match kind {
            "conversation_message" => id.parse().ok().map(Self::ConversationMessage),
            "employee_message" => id.parse().ok().map(Self::EmployeeMessage),
            _ => None,
        }
    }
}

/// Outcome of adding a file. A refusal is an answer to show, not an error.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AddedAttachment {
    Added { attachment: Attachment },
    Refused { refusal: Refusal },
}

/// A file with its bytes, for showing it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AttachmentContent {
    pub attachment: Attachment,
    /// Base64. `None` when the file is no longer on the disk.
    pub data: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageAttachment {
    pub message_id: MessageId,
    pub attachment: Attachment,
}

/// What happens if these files are sent now. Shown before sending.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AttachmentCheck {
    /// Who receives the files, e.g. "Anthropic".
    pub provider: String,
    pub account_name: String,
    pub model_id: String,
    /// The model runs on this computer, so nothing leaves it.
    pub on_this_computer: bool,
    /// Whether the model can see pictures, as far as its provider says.
    pub sees_pictures: Support,
    /// There are pictures and the model cannot see them: sending is refused.
    pub blocked: bool,
    /// Text files that look like they hold a password or an access key.
    pub may_hold_secrets: Vec<AttachmentId>,
    /// Files already in the conversation, which go along again.
    pub earlier_files: usize,
    /// How many of those this account was never sent. Zero when the model
    /// runs on this computer.
    pub earlier_files_new_here: usize,
}

fn person(actor: &Actor) -> CoreResult<UserId> {
    actor.human().map(|h| h.user_id()).ok_or_else(|| {
        CoreError::PermissionDenied("only a signed-in person can attach files".into())
    })
}

impl AppCore {
    /// Take a file picked, pasted or dropped by `actor`. `data` is base64.
    pub async fn attachment_add(
        &self,
        actor: &Actor,
        name: &str,
        data: &str,
    ) -> CoreResult<AddedAttachment> {
        let by = person(actor)?;
        let largest = MAX_IMAGE_BYTES.max(MAX_TEXT_BYTES);
        if data.len() > largest.div_ceil(3) * 4 {
            return Ok(AddedAttachment::Refused {
                refusal: Refusal::TooLarge {
                    limit_bytes: largest,
                },
            });
        }
        let bytes = BASE64
            .decode(data)
            .map_err(|e| CoreError::Invalid(format!("the file did not arrive intact: {e}")))?;
        let (kind, media_type) = match recognise(&bytes) {
            Ok(found) => found,
            Err(refusal) => return Ok(AddedAttachment::Refused { refusal }),
        };
        let attachment = Attachment {
            id: AttachmentId::new(),
            name: content::clean_name(name),
            kind,
            media_type: media_type.into(),
            size_bytes: bytes.len() as u64,
            created_at: aai_core::now(),
        };
        if let Some(refusal) = self.attachments.add(&attachment, &bytes, by).await? {
            return Ok(AddedAttachment::Refused { refusal });
        }
        Ok(AddedAttachment::Added { attachment })
    }

    /// Take back a file that was not sent yet.
    pub async fn attachment_remove(&self, actor: &Actor, id: AttachmentId) -> CoreResult<()> {
        if self.attachments.remove_staged(id, person(actor)?).await? {
            Ok(())
        } else {
            Err(CoreError::not_found("attachment", id))
        }
    }

    /// A file with its content. An unsent one can only be read by the
    /// person who added it; a sent one by whoever can read the message.
    pub async fn attachment_open(
        &self,
        actor: &Actor,
        id: AttachmentId,
    ) -> CoreResult<AttachmentContent> {
        let by = person(actor)?;
        let stored = self.attachments.get(id).await?;
        match stored.target {
            None if stored.added_by != by.to_string() => {
                return Err(CoreError::not_found("attachment", id));
            }
            // Conversations are open to every signed-in person.
            None | Some(AttachmentTarget::ConversationMessage(_)) => {}
            // Played inside the app (see `voice_message_play`), never handed out.
            Some(AttachmentTarget::EmployeeMessage(_)) => {
                return Err(CoreError::not_found("attachment", id));
            }
        }
        Ok(AttachmentContent {
            data: self.attachments.bytes(id).await?.map(|b| BASE64.encode(b)),
            attachment: stored.attachment,
        })
    }

    /// The files on a conversation's messages, in order.
    pub async fn conversation_attachments(
        &self,
        actor: &Actor,
        conversation: ConversationId,
    ) -> CoreResult<Vec<MessageAttachment>> {
        person(actor)?;
        let stored = self
            .attachments
            .all_of_conversation(&conversation.to_string())
            .await?;
        Ok(stored
            .into_iter()
            .filter_map(|s| {
                let Some(AttachmentTarget::ConversationMessage(message_id)) = s.target else {
                    return None;
                };
                Some(MessageAttachment {
                    message_id,
                    attachment: s.attachment,
                })
            })
            .collect())
    }

    /// Say where `ids` would go and whether they can, without sending.
    pub async fn attachments_check(
        &self,
        actor: &Actor,
        ids: &[AttachmentId],
        account: AccountId,
        model_id: &str,
        conversation: Option<ConversationId>,
    ) -> CoreResult<AttachmentCheck> {
        let files = self.staged_by(person(actor)?, ids).await?;
        let account = self.gateway.account(account).await?;
        let sees_pictures = self.sees_pictures(&account, model_id).await?;
        let mut may_hold_secrets = Vec::new();
        for file in files.iter().filter(|f| f.kind == AttachmentKind::Text) {
            let bytes = self.attachments.bytes(file.id).await?.unwrap_or_default();
            let findings = find_secrets(&String::from_utf8_lossy(&bytes));
            if findings.iter().any(|f| f.confidence != Confidence::Low) {
                may_hold_secrets.push(file.id);
            }
        }
        let earlier = match conversation {
            Some(c) => self.attachments.of_conversation(&c.to_string()).await?,
            None => Vec::new(),
        };
        let earlier_files = earlier.len();
        let earlier_files_new_here = self.files_new_to(earlier, &account, model_id).await?;
        Ok(AttachmentCheck {
            provider: account.provider.descriptor().name.to_string(),
            account_name: account.display_name.clone(),
            model_id: model_id.to_string(),
            on_this_computer: on_this_computer(&account, model_id),
            sees_pictures,
            blocked: blocked(&files, sees_pictures),
            may_hold_secrets,
            earlier_files,
            earlier_files_new_here,
        })
    }

    /// The files behind `ids`, all of them picked by `by` and not sent yet.
    async fn staged_by(&self, by: UserId, ids: &[AttachmentId]) -> CoreResult<Vec<Attachment>> {
        let too_many =
            || CoreError::Invalid(format!("at most {MAX_PER_TARGET} files fit on one message"));
        // One voice recording may come on top.
        if ids.len() > MAX_PER_TARGET + 1 {
            return Err(too_many());
        }
        let mut files = Vec::with_capacity(ids.len());
        for (i, id) in ids.iter().enumerate() {
            let stored = self.attachments.get(*id).await?;
            if ids[..i].contains(id) || stored.target.is_some() {
                return Err(CoreError::Conflict(format!(
                    "\"{}\" was already sent; add it again",
                    stored.attachment.name
                )));
            }
            if stored.added_by != by.to_string() {
                return Err(CoreError::not_found("attachment", id));
            }
            files.push(stored.attachment);
        }
        let voices = files
            .iter()
            .filter(|f| f.kind == AttachmentKind::Voice)
            .count();
        if voices > 1 || files.len() - voices > MAX_PER_TARGET {
            return Err(too_many());
        }
        Ok(files)
    }

    /// The files of a message about to be sent. Refuses what
    /// [`Self::attachments_check`] reports as blocked.
    pub(crate) async fn files_to_send(
        &self,
        by: Option<UserId>,
        ids: &[AttachmentId],
        account: &ProviderAccount,
        model_id: &str,
    ) -> CoreResult<Vec<Attachment>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let by = by.ok_or_else(|| {
            CoreError::PermissionDenied("only a signed-in person can send files".into())
        })?;
        let files = self.staged_by(by, ids).await?;
        if blocked(&files, self.sees_pictures(account, model_id).await?) {
            return Err(CoreError::Invalid(format!(
                "{model_id} cannot see pictures. Pick another model or remove the picture."
            )));
        }
        Ok(files)
    }

    pub(crate) async fn sees_pictures(
        &self,
        account: &ProviderAccount,
        model_id: &str,
    ) -> CoreResult<Support> {
        if !account.provider.descriptor().chat.images {
            return Ok(Support::No);
        }
        let models = self.gateway.models(Some(account.id)).await?;
        Ok(models
            .into_iter()
            .find(|m| m.info.model_id == model_id)
            .map_or(Support::Unknown, |m| m.info.capabilities.vision))
    }

    /// The files of a conversation that is about to be deleted.
    pub(crate) async fn files_of(&self, id: ConversationId) -> CoreResult<Vec<AttachmentId>> {
        let stored = self
            .attachments
            .all_of_conversation(&id.to_string())
            .await?;
        Ok(stored.into_iter().map(|s| s.attachment.id).collect())
    }

    /// Delete files whose message was just deleted. That is committed, so a
    /// failure here is logged and the clean-up at the next start retries.
    pub(crate) async fn delete_attachment_files(&self, ids: Vec<AttachmentId>) {
        if let Err(e) = self.attachments.delete_files(ids).await {
            tracing::warn!(error = %e, "a deleted attachment's file could not be removed yet");
        }
    }

    /// Drop files picked more than a day ago and never sent. Runs every hour
    /// while the app is open (and before each new file), not only at start.
    pub async fn clean_unsent_attachments(&self) -> CoreResult<usize> {
        self.attachments.clean_unsent().await
    }

    pub(crate) fn spawn_attachment_cleaner(&self) {
        let core = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(store::CLEAN_UNSENT_EVERY).await;
                match core.clean_unsent_attachments().await {
                    Ok(0) => {}
                    Ok(removed) => tracing::info!(removed, "dropped files that were never sent"),
                    Err(e) => {
                        tracing::warn!(error = %e, "files that were never sent could not be dropped yet")
                    }
                }
            }
        });
    }

    /// Clean up at start. `keep_unknown`: the data folder still holds what a
    /// restore replaced. A backup made before attachments existed leaves the
    /// folder alone, so its files have no rows in the restored database, but
    /// the replaced one still needs them.
    pub(crate) async fn sweep_attachments(&self, keep_unknown: bool) {
        if let Err(e) = self.attachments.prepare().await {
            tracing::warn!(error = %e, "the attachments folder could not be prepared");
        }
        if keep_unknown {
            return;
        }
        match self.attachments.sweep().await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "deleted attachments without a message"),
            Err(e) => tracing::warn!(error = %e, "deleted attachments could not be cleaned up yet"),
        }
    }
}

fn blocked(files: &[Attachment], sees_pictures: Support) -> bool {
    sees_pictures == Support::No && files.iter().any(|f| f.kind == AttachmentKind::Image)
}

/// Only true when the server's address is this computer, whatever kind the
/// account is. Ollama passes models named `...-cloud` on to its own servers.
fn on_this_computer(account: &ProviderAccount, model_id: &str) -> bool {
    !model_id.ends_with("cloud")
        && account
            .effective_base_url()
            .and_then(|u| reqwest::Url::parse(&u).ok())
            .is_some_and(|u| aai_gateway::error::is_loopback(&u))
}
