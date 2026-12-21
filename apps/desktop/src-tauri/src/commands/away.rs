//! The "while you were away" recap on Home: only the signed-in person's own
//! "last looked" time is kept here. What happened since is read with the
//! person's existing scoped reads.

use crate::error::ApiResult;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use tauri::State;

/// Record that the signed-in person looks at Home now and return when they
/// looked before (`None` the first time).
#[tauri::command]
pub async fn home_mark_looked(state: State<'_, AppState>) -> ApiResult<Option<DateTime<Utc>>> {
    let actor = state.owner.current().await?.actor();
    // A signed-in session is always a person; anything else has no Home to look at.
    let Some(person) = actor.human() else {
        return Ok(None);
    };
    Ok(state.core.mark_looked(person.user_id(), Utc::now()).await?)
}
