//! Updating, superseding, restoring and forgetting memories.

use super::*;

impl MemoryService {
    /// Edit a memory. Any change to kind, title, content, tags, importance or
    /// confidence saves the previous state to the version history and bumps
    /// `version`; changing only the expiry does not.
    pub async fn update(&self, id: MemoryId, patch: MemoryPatch) -> MemoryResult<Memory> {
        let now = now();
        let mut m = self.require(id).await?;
        let before = m.clone();
        let mut patched_text = false;
        if let Some(kind) = patch.kind {
            if kind != m.kind && (kind.is_reserved() || m.kind.is_reserved()) {
                return Err(MemoryError::Invalid(format!(
                    "a memory cannot be changed to or from the reserved kind {}",
                    if kind.is_reserved() { kind } else { m.kind }
                )));
            }
            m.kind = kind;
        }
        if let Some(content) = patch.content {
            m.content = content.trim().to_string();
            patched_text = true;
        }
        if let Some(title) = patch.title {
            m.title = self.resolve_title(&title, &m.content);
            patched_text = true;
        }
        if let Some(tags) = patch.tags {
            check_tags(&tags)?;
            m.tags = normalise_tags(tags);
        }
        if let Some(importance) = patch.importance {
            check_unit("importance", importance)?;
            m.importance = importance;
        }
        if let Some(confidence) = patch.confidence {
            check_unit("confidence", confidence)?;
            m.confidence = confidence;
        }
        if let Some(expires_at) = patch.expires_at {
            m.expires_at = expires_at;
        }
        if m == before {
            return Ok(m);
        }
        self.check_policy(&m.title, &m.content)?;
        if patched_text {
            m.title = redact_probable(&m.title);
            m.content = redact_probable(&m.content);
        }
        let versioned = m.kind != before.kind
            || m.title != before.title
            || m.content != before.content
            || m.tags != before.tags
            || m.importance != before.importance
            || m.confidence != before.confidence;
        if versioned {
            m.version = before.version + 1;
            m.updated_at = now;
            self.store
                .update(&m, Some(&version_of(&before, now)))
                .await?;
        } else {
            self.store.update(&m, None).await?;
        }
        if m.title != before.title || m.content != before.content {
            self.refresh_vector(&m, now).await?;
        }
        Ok(m)
    }

    /// Mark `old` as replaced by `new`. `old` is kept (with its history) but is
    /// excluded from retrieval unless a query asks for superseded memories.
    /// Returns the updated `old`.
    pub async fn supersede(&self, old: MemoryId, new: MemoryId) -> MemoryResult<Memory> {
        if old == new {
            return Err(MemoryError::Invalid(
                "a memory cannot supersede itself".into(),
            ));
        }
        let mut old_memory = self.require(old).await?;
        let new_memory = self.require(new).await?;
        // Refuse cycles: following the chain from `new` must not lead back to `old`.
        let mut cursor = new_memory.superseded_by;
        let mut steps = 0;
        while let Some(next) = cursor {
            if next == old {
                return Err(MemoryError::Conflict(format!(
                    "{new} is already superseded (transitively) by {old}"
                )));
            }
            steps += 1;
            if steps > 1000 {
                return Err(MemoryError::Conflict(
                    "supersede chain is too long or cyclic".into(),
                ));
            }
            cursor = self.store.get(next).await?.and_then(|m| m.superseded_by);
        }
        self.store.set_superseded(old, Some(new)).await?;
        old_memory.superseded_by = Some(new);
        Ok(old_memory)
    }

    /// Undo [`MemoryService::supersede`]: the memory takes part in retrieval again.
    pub async fn restore(&self, id: MemoryId) -> MemoryResult<Memory> {
        let mut m = self.require(id).await?;
        self.store.set_superseded(id, None).await?;
        m.superseded_by = None;
        Ok(m)
    }

    /// Permanently delete a memory: its row, version history, vectors and
    /// keyword index entry. Returns whether it existed. Memories it had
    /// superseded become live again (their link to it is cleared).
    pub async fn forget(&self, id: MemoryId) -> MemoryResult<bool> {
        Ok(self.store.delete(id).await?)
    }

    /// Permanently delete every memory of a scope (for example when an
    /// employee, project or company is deleted). Returns how many were removed.
    pub async fn forget_scope(&self, scope: Scope) -> MemoryResult<u64> {
        Ok(self.store.delete_scope(scope).await?)
    }
}
