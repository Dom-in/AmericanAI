//! Talking to the app, and hearing its answers, through `aai_voice`.
//!
//! Only the signed-in person at this computer opens the microphone or
//! downloads something, and never under the emergency stop. What they said
//! comes back as text; sending it goes through the same command as typed
//! text, so it has the same rights and approves nothing. The words are
//! neither logged nor audited here. Reading out makes sound from text the
//! owner can already see and does nothing else.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::project_setup::install::open_in_browser;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub use aai_voice::mouth::{Choice, WindowsVoice};
pub use aai_voice::packs::PackId;
pub use aai_voice::service::{EndReason, PackStatus};
pub use aai_voice::worker::run_if_asked;
pub use aai_voice::{
    Heard, ListenId, Listened, SpeakId, SpeakState, SpeakWith, TurnState, VoiceEvent, VoiceProblem,
    VoiceService, VoiceStatus,
};

const KEY: &str = "voice";

/// Half to double the voice's own speed, in percent.
const SPEEDS: std::ops::RangeInclusive<u16> = 50..=200;

/// How the owner wants to talk to the app, and to hear it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// Put the words in the message box instead of sending them at once.
    pub check_before_sending: bool,
    /// Read new answers aloud without being asked each time.
    pub speak_answers: bool,
    /// "natural:F1" or "windows:<id>"; `None`: not chosen yet.
    pub voice: Option<String>,
    /// In percent; 100 is the voice's own speed.
    pub speed: u16,
    /// Headphones are worn: hands-free listens while the voice speaks, so
    /// that speaking interrupts it.
    pub headphones: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            check_before_sending: false,
            speak_answers: false,
            voice: None,
            speed: 100,
            headphones: false,
        }
    }
}

/// The voices the owner can choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Voices {
    /// Need the download. Each speaks every language of the app.
    pub natural: Vec<&'static str>,
    pub windows: Vec<WindowsVoice>,
}

/// A page about a download, by name: the webview never sends an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePage {
    Source,
    Licence,
}

fn person(actor: &Actor) -> CoreResult<()> {
    if actor.human().is_some() {
        return Ok(());
    }
    Err(CoreError::PermissionDenied(
        "only the person at this computer can use voice".into(),
    ))
}

impl AppCore {
    pub async fn voice_settings(&self) -> CoreResult<VoiceSettings> {
        Ok(self.db.settings().get(KEY).await?.unwrap_or_default())
    }

    pub async fn set_voice_settings(&self, settings: VoiceSettings) -> CoreResult<VoiceSettings> {
        if let Some(voice) = &settings.voice
            && Choice::parse(voice).is_none()
        {
            return Err(CoreError::Invalid("there is no such voice".into()));
        }
        if !SPEEDS.contains(&settings.speed) {
            return Err(CoreError::Invalid("the speed must be 50 to 200".into()));
        }
        self.db.settings().set(KEY, &settings).await?;
        self.voice.set_speed(f32::from(settings.speed) / 100.0);
        self.voice.set_headphones(settings.headphones);
        self.bus.publish(Event::new(
            EventKind::SettingsChanged,
            "Voice settings updated",
            json!({ "key": KEY }),
        ));
        Ok(settings)
    }

    /// Download what speech needs. The owner has seen its name, size, source and licence.
    pub async fn voice_install(&self, actor: &Actor, id: PackId) -> CoreResult<()> {
        person(actor)?;
        if self.is_stopped() {
            return Err(CoreError::Conflict(
                "the emergency stop is on; release it before downloading anything".into(),
            ));
        }
        let pack = id.pack();
        let sources: Vec<_> = pack
            .sources
            .iter()
            .map(|s| json!({ "name": s.name, "licence": s.licence, "page": s.page }))
            .collect();
        self.security
            .require_and_record(
                actor,
                Action::PackageInstall,
                &Resource::Package {
                    name: format!("voice/{}", name(id)),
                },
                json!({ "bytes": pack.download_bytes(), "sources": sources }),
            )
            .await?;
        let Some(job) = self.voice.install(id) else {
            return Err(CoreError::Conflict("a download is already running".into()));
        };
        // The stop may have been engaged while the click was being checked.
        if self.is_stopped() {
            self.voice.stop_all();
        }
        let (core, actor) = (self.clone(), actor.clone());
        tokio::spawn(async move {
            let problem = job.await.unwrap_or(None);
            core.record_change(
                &actor,
                ChangeRecord::new("package.install.result", "package")
                    .id(format!("voice/{}", name(id)))
                    .details(json!({ "problem": problem })),
            )
            .await;
        });
        Ok(())
    }

    /// Delete the downloaded files again.
    pub async fn voice_remove(&self, actor: &Actor, id: PackId) -> CoreResult<()> {
        person(actor)?;
        self.voice.remove(id).await.map_err(|e| {
            CoreError::Internal(format!("the speech files could not be deleted: {e}"))
        })?;
        self.record_change(
            actor,
            ChangeRecord::new("package.remove", "package").id(format!("voice/{}", name(id))),
        )
        .await;
        Ok(())
    }

    /// Open the microphone. Only for a press by the person at this computer.
    pub async fn voice_listen(&self, actor: &Actor) -> CoreResult<Result<ListenId, VoiceProblem>> {
        person(actor)?;
        if self.is_stopped() {
            return Ok(Err(VoiceProblem::Stopped));
        }
        let id = self.voice.listen().await;
        // The stop may have come while the microphone was opening.
        if self.is_stopped() {
            self.voice.stop_all();
            return Ok(Err(VoiceProblem::Stopped));
        }
        Ok(id)
    }

    pub async fn voices(&self) -> Voices {
        Voices {
            natural: aai_voice::worker::VOICES.to_vec(),
            windows: self.voice.windows_voices().await,
        }
    }

    /// Begin to read something out with the chosen voice; the text follows with
    /// `voice.speak_more`. `likely`: the language the owner uses the app in.
    pub async fn voice_speak(
        &self,
        actor: &Actor,
        likely: &str,
    ) -> CoreResult<Result<SpeakId, VoiceProblem>> {
        person(actor)?;
        let settings = self.voice_settings().await?;
        if self.is_stopped() {
            return Ok(Err(VoiceProblem::Stopped));
        }
        let Some(voice) = settings.voice.as_deref().and_then(Choice::parse) else {
            return Ok(Err(VoiceProblem::NotInstalled));
        };
        let id = self.voice.speak(SpeakWith {
            voice,
            speed: f32::from(settings.speed.clamp(*SPEEDS.start(), *SPEEDS.end())) / 100.0,
            likely: likely.chars().take(16).collect(),
        });
        // The stop may have come in between.
        if self.is_stopped() {
            self.voice.stop_all();
            return Ok(Err(VoiceProblem::Stopped));
        }
        Ok(id)
    }

    /// Keep the microphone open and talk back and forth. Only for a press by
    /// the person at this computer. Each turn is fetched with `voice.next_turn`.
    pub async fn voice_hands_free(
        &self,
        actor: &Actor,
    ) -> CoreResult<Result<ListenId, VoiceProblem>> {
        person(actor)?;
        if self.is_stopped() {
            return Ok(Err(VoiceProblem::Stopped));
        }
        let settings = self.voice_settings().await?;
        self.voice.set_headphones(settings.headphones);
        let id = self.voice.hands_free().await;
        // The stop may have come while the microphone was opening.
        if self.is_stopped() {
            self.voice.stop_all();
            return Ok(Err(VoiceProblem::Stopped));
        }
        Ok(id)
    }

    /// Show where a download comes from, or its licence, in the browser.
    pub fn voice_open_page(&self, id: PackId, source: usize, page: VoicePage) -> CoreResult<()> {
        let source = id
            .pack()
            .sources
            .get(source)
            .ok_or_else(|| CoreError::Invalid("there is no such download".into()))?;
        open_in_browser(match page {
            VoicePage::Source => source.page,
            VoicePage::Licence => source.licence_url,
        })
    }
}

fn name(id: PackId) -> &'static str {
    match id {
        PackId::Hearing => "hearing",
        PackId::Speaking => "speaking",
    }
}

/// Windows' own page with the microphone switches.
#[cfg(windows)]
pub fn open_microphone_settings() -> CoreResult<()> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| CoreError::Internal("SystemRoot is not set".into()))?;
    // As with pages, explorer.exe's exit code means nothing.
    std::process::Command::new(std::path::Path::new(&root).join("explorer.exe"))
        .arg("ms-settings:privacy-microphone")
        .status()
        .map_err(|e| CoreError::Internal(format!("Windows Settings could not be opened: {e}")))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn open_microphone_settings() -> CoreResult<()> {
    Err(CoreError::Invalid(
        "only Windows has this settings page".into(),
    ))
}
