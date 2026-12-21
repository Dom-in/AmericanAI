//! The Knowledge Base: a company's documents and who may read them. Who may
//! see and change what is decided and audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::knowledge::{
    Document, DocumentId, KnowledgeOverview, KnowledgeSave, OpenedFile, PassageHit, SaveOutcome,
};
use aai_core::id::CompanyId;
use tauri::State;

#[tauri::command]
pub async fn knowledge_overview(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<KnowledgeOverview> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.knowledge_overview(&actor, company_id).await?)
}

#[tauri::command]
pub async fn knowledge_document(
    state: State<'_, AppState>,
    company_id: CompanyId,
    document_id: DocumentId,
) -> ApiResult<Document> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .knowledge_document(&actor, company_id, document_id)
        .await?)
}

#[tauri::command]
pub async fn knowledge_search(
    state: State<'_, AppState>,
    company_id: CompanyId,
    query: String,
) -> ApiResult<Vec<PassageHit>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .knowledge_search(&actor, company_id, &query)
        .await?)
}

#[tauri::command]
pub async fn knowledge_save(
    state: State<'_, AppState>,
    company_id: CompanyId,
    save: KnowledgeSave,
) -> ApiResult<SaveOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.knowledge_save(&actor, company_id, save).await?)
}

#[tauri::command]
pub async fn knowledge_delete(
    state: State<'_, AppState>,
    company_id: CompanyId,
    document_id: DocumentId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .knowledge_delete(&actor, company_id, document_id)
        .await?)
}

/// The text of a picked file (`data` is base64). Stores nothing.
#[tauri::command]
pub async fn knowledge_open_file(
    state: State<'_, AppState>,
    name: String,
    data: String,
) -> ApiResult<OpenedFile> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.knowledge_open_file(&actor, &name, &data)?)
}
