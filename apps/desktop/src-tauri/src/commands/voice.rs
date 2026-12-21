//! Talking to the app (aai-voice via `aai_app::voice`). The microphone is
//! opened by the app itself, so the webview needs no microphone permission,
//! and only between `voice_listen_start` and its end. The words come back to
//! the screen as text; the screen sends them with the ordinary chat commands.
//! For reading out, the screen hands over text it already shows, in pieces.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::attachments::{AttachmentId, RecordedVoice, VoiceRecording};
use aai_app::voice::{
    ListenId, Listened, PackId, SpeakId, VoicePage, VoiceProblem, VoiceSettings, VoiceStatus,
    Voices,
};
use aai_core::id::{EmployeeId, MessageId};
use aai_security::Action;
use serde::Serialize;
use tauri::State;

/// An expected refusal ("no microphone was found") is an answer, not a failure.
#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum VoiceAnswer<T> {
    Done { value: T },
    Refused { problem: VoiceProblem },
}

impl<T> From<Result<T, VoiceProblem>> for VoiceAnswer<T> {
    fn from(result: Result<T, VoiceProblem>) -> Self {
        match result {
            Ok(value) => Self::Done { value },
            Err(problem) => Self::Refused { problem },
        }
    }
}

#[tauri::command]
pub async fn voice_status(state: State<'_, AppState>) -> ApiResult<VoiceStatus> {
    Ok(state.signed_in().await?.voice.status())
}

#[tauri::command]
pub async fn voice_settings_get(state: State<'_, AppState>) -> ApiResult<VoiceSettings> {
    Ok(state.signed_in().await?.voice_settings().await?)
}

#[tauri::command]
pub async fn voice_settings_set(
    state: State<'_, AppState>,
    settings: VoiceSettings,
) -> ApiResult<VoiceSettings> {
    let core = state.app_action(Action::SettingsChange).await?;
    Ok(core.set_voice_settings(settings).await?)
}

/// Download a pack, after the owner saw its size, sources and licences.
#[tauri::command]
pub async fn voice_install(state: State<'_, AppState>, pack: PackId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_install(&actor, pack).await?)
}

#[tauri::command]
pub async fn voice_install_cancel(state: State<'_, AppState>) -> ApiResult<()> {
    state.signed_in().await?.voice.cancel_install();
    Ok(())
}

#[tauri::command]
pub async fn voice_remove(state: State<'_, AppState>, pack: PackId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_remove(&actor, pack).await?)
}

/// Opens a fixed page about a pack's source; the webview sends no address.
#[tauri::command]
pub async fn voice_open_page(
    state: State<'_, AppState>,
    pack: PackId,
    source: usize,
    page: VoicePage,
) -> ApiResult<()> {
    Ok(state
        .signed_in()
        .await?
        .voice_open_page(pack, source, page)?)
}

#[tauri::command]
pub async fn voice_listen_start(state: State<'_, AppState>) -> ApiResult<VoiceAnswer<ListenId>> {
    let actor = state.owner.current().await?.actor();
    let id = state.core.voice_listen(&actor).await?;
    open_only_for_the_owner(&state).await?;
    Ok(id.into())
}

/// The app may have been locked while the microphone was opening.
async fn open_only_for_the_owner(state: &AppState) -> ApiResult<()> {
    if let Err(locked) = state.signed_in().await {
        state.core.voice.cancel(None);
        return Err(locked);
    }
    Ok(())
}

/// The owner let go: the microphone closes and the words come back.
#[tauri::command]
pub async fn voice_listen_finish(
    state: State<'_, AppState>,
    id: ListenId,
) -> ApiResult<VoiceAnswer<Listened>> {
    Ok(state.signed_in().await?.voice.finish(id).await.into())
}

/// Close the microphone and forget the sound. Without an id: whatever is
/// open, for a screen that was reloaded.
#[tauri::command]
pub async fn voice_listen_cancel(
    state: State<'_, AppState>,
    id: Option<ListenId>,
) -> ApiResult<()> {
    state.signed_in().await?.voice.cancel(id);
    Ok(())
}

#[tauri::command]
pub async fn voice_voices(state: State<'_, AppState>) -> ApiResult<Voices> {
    Ok(state.signed_in().await?.voices().await)
}

/// Begin to read something out. `language`: the one the app is shown in.
#[tauri::command]
pub async fn voice_speak_start(
    state: State<'_, AppState>,
    language: String,
) -> ApiResult<VoiceAnswer<SpeakId>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_speak(&actor, &language).await?.into())
}

/// The next sentences. `false`: this is no longer being read out.
#[tauri::command]
pub async fn voice_speak_add(
    state: State<'_, AppState>,
    id: SpeakId,
    text: String,
) -> ApiResult<bool> {
    Ok(state.signed_in().await?.voice.speak_more(id, &text))
}

/// There is no more text; what is there is still said.
#[tauri::command]
pub async fn voice_speak_end(state: State<'_, AppState>, id: SpeakId) -> ApiResult<()> {
    state.signed_in().await?.voice.speak_end(id);
    Ok(())
}

/// Silence. Without an id: whatever is being said.
#[tauri::command]
pub async fn voice_speak_stop(state: State<'_, AppState>, id: Option<SpeakId>) -> ApiResult<()> {
    state.signed_in().await?.voice.hush(id);
    Ok(())
}

/// The end of a voice message: its words, and the recording kept for it.
#[tauri::command]
pub async fn voice_message_finish(
    state: State<'_, AppState>,
    id: ListenId,
) -> ApiResult<VoiceAnswer<RecordedVoice>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_message_finish(&actor, id).await?.into())
}

/// Put a recording on the message to an employee that was just sent.
#[tauri::command]
pub async fn voice_message_attach(
    state: State<'_, AppState>,
    message_id: MessageId,
    recording_id: AttachmentId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .voice_message_attach(&actor, message_id, recording_id)
        .await?)
}

/// Delete only the recording of a message.
#[tauri::command]
pub async fn voice_message_remove(state: State<'_, AppState>, id: AttachmentId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_message_remove(&actor, id).await?)
}

/// The recordings in the conversation with an employee.
#[tauri::command]
pub async fn voice_messages(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<VoiceRecording>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.voice_messages(&actor, employee_id).await?)
}

#[tauri::command]
pub async fn voice_message_play(
    state: State<'_, AppState>,
    id: AttachmentId,
    from_ms: u64,
) -> ApiResult<VoiceAnswer<SpeakId>> {
    let actor = state.owner.current().await?.actor();
    let played = state.core.voice_message_play(&actor, id, from_ms).await?;
    Ok(played.into())
}

/// Hands-free: the microphone stays open until `voice_listen_cancel`.
#[tauri::command]
pub async fn voice_hands_free_start(
    state: State<'_, AppState>,
) -> ApiResult<VoiceAnswer<ListenId>> {
    let actor = state.owner.current().await?.actor();
    let id = state.core.voice_hands_free(&actor).await?;
    open_only_for_the_owner(&state).await?;
    Ok(id.into())
}

/// Waits for the owner's next words. `not_listening`: it has ended.
#[tauri::command]
pub async fn voice_hands_free_next(
    state: State<'_, AppState>,
    id: ListenId,
) -> ApiResult<VoiceAnswer<String>> {
    let said = state.signed_in().await?.voice.next_turn(id).await;
    // The app may have been locked meanwhile.
    state.signed_in().await?;
    Ok(said.into())
}

/// Windows Settings, at the microphone switches.
#[tauri::command]
pub async fn voice_open_microphone_settings(state: State<'_, AppState>) -> ApiResult<()> {
    state.signed_in().await?;
    Ok(aai_app::voice::open_microphone_settings()?)
}
