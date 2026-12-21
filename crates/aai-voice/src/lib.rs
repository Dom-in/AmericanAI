//! Talking to the app, and the app talking back.
//!
//! Speech is turned into text on this computer: the microphone's sound is
//! kept in memory, handed to a worker process, and forgotten. It is never
//! written to disk, logged or sent anywhere. What the owner said becomes
//! text, and from there on it has exactly the rights of typed text.
//!
//! - [`packs`]: what has to be downloaded, from where, under which licence,
//!   with a pinned SHA-256 for every file.
//! - [`store`]: downloads and deletes it, only when asked.
//! - [`worker`]: the process that runs the models. A crash or a full memory
//!   ends that process and not the app.
//! - [`audio`]: the microphone, open only between start and finish.
//! - [`service`]: the one object the app uses.
//!
//! Answers are read out by a voice on this computer ([`speaker`]). Before
//! that, [`spoken`] turns signs and numbers into words.
//! - [`mouth`]: the voices: natural ones (downloaded) and those of Windows.
//! - [`language`]: which language a text is in.
//!
//! Hands-free, both work at once: `turns` decides when the owner has finished
//! speaking and tells their voice from the app's own.

pub mod audio;
pub mod language;
pub mod mouth;
pub mod packs;
pub mod service;
pub mod speaker;
pub mod spoken;
pub mod store;
mod turns;
pub mod worker;

pub use service::{Heard, ListenId, Listened, TurnState, VoiceEvent, VoiceService, VoiceStatus};
pub use speaker::{SpeakId, SpeakState, SpeakWith};

/// Why something about voice did not work. The screens have words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum VoiceProblem {
    #[error("the speech files are not downloaded")]
    NotInstalled,
    #[error("no microphone was found")]
    NoMicrophone,
    #[error("Windows does not let the app use the microphone")]
    MicrophoneRefused,
    #[error("another program is using the microphone")]
    MicrophoneBusy,
    #[error("the microphone stopped")]
    MicrophoneLost,
    #[error("the app is already listening")]
    AlreadyListening,
    #[error("listening has already ended")]
    NotListening,
    #[error("everything is stopped")]
    Stopped,
    #[error("the speech program did not work")]
    EngineFailed,
    #[error("no loudspeaker or headphones were found")]
    NoLoudspeaker,
    #[error("there is no voice for this language")]
    NoVoiceForLanguage,
}

fn failed(e: String) -> VoiceProblem {
    tracing::warn!(error = %e, "the speech program did not work");
    VoiceProblem::EngineFailed
}

/// A panic elsewhere does not make voice unusable.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
