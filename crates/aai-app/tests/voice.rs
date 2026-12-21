//! Voice through AppCore: only the person at this computer opens the
//! microphone, the emergency stop closes it, and downloads are on record.
//! The microphone and the speech model are made for the test.

use aai_app::AppCore;
use aai_app::voice::{
    Heard, PackId, SpeakState, VoiceEvent, VoiceProblem, VoiceService, VoiceSettings,
};
use aai_core::CoreError;
use aai_security::{Actor, AuditQuery};
use aai_voice::audio::{Loudspeaker, Microphone, OpenLoudspeaker, OpenMicrophone};
use aai_voice::mouth::{Family, Line, Mouth, OpenMouth, Sound, WindowsVoice};
use aai_voice::packs::{File, Pack, Source};
use aai_voice::service::Setup;
use aai_voice::worker::{Ears, OpenEars};
use futures::future::BoxFuture;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// One empty file; nothing answers at its address.
static PACK: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&Source {
        name: "Test",
        author: "",
        licence: "MIT",
        licence_url: "",
        page: "",
        files: &[File {
            path: "a",
            url: "https://127.0.0.1:9/a",
            size: 0,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            member: None,
        }],
    }],
};

#[derive(Default)]
struct Room {
    open: Arc<AtomicUsize>,
    opened: AtomicUsize,
}
struct Closes(Arc<AtomicUsize>);
impl Drop for Closes {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}
impl Microphone for Room {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
        let (tx, sound) = tokio::sync::mpsc::unbounded_channel();
        tx.send(vec![0.2; 8000]).unwrap();
        self.open.fetch_add(1, SeqCst);
        self.opened.fetch_add(1, SeqCst);
        Ok(OpenMicrophone {
            rate: 16_000,
            sound,
            device: Box::new((Closes(self.open.clone()), std::sync::Mutex::new(tx))),
        })
    }
}

struct Hears;
impl OpenEars for Hears {
    fn open(&self, _: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>> {
        Box::pin(async { Ok(Box::new(Hears) as Box<dyn Ears>) })
    }
}
impl Ears for Hears {
    fn transcribe(&mut self, _: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async { Ok(Some("Dzień dobry.".into())) })
    }
}

/// Keeps what it was given to say, and says it to nobody.
#[derive(Default, Clone)]
struct Reads(Arc<Mutex<Vec<Line>>>);
impl OpenMouth for Reads {
    fn open(&self, _: Family, _: PathBuf) -> BoxFuture<'_, Result<Box<dyn Mouth>, VoiceProblem>> {
        let me = self.clone();
        Box::pin(async move { Ok(Box::new(me) as Box<dyn Mouth>) })
    }
    fn windows_voices(&self) -> Vec<WindowsVoice> {
        Vec::new()
    }
}
impl Mouth for Reads {
    fn say<'a>(&'a mut self, line: &'a Line) -> BoxFuture<'a, Result<Sound, VoiceProblem>> {
        self.0.lock().unwrap().push(line.clone());
        Box::pin(async {
            Ok(Sound {
                rate: 8000,
                samples: vec![0.1; 8000],
            })
        })
    }
}
struct Hall;
impl Loudspeaker for Hall {
    fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem> {
        Ok(OpenLoudspeaker {
            rate: 8000,
            delay: std::time::Duration::ZERO,
            queue: Arc::default(),
            device: Box::new(()),
        })
    }
}

#[tokio::test]
async fn only_the_owner_speaks_and_the_emergency_stop_wins() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let (room, reads) = (Arc::new(Room::default()), Reads::default());
    let folder = dir.path().join("voice");
    core.voice = VoiceService::with(Setup {
        folder: folder.clone(),
        microphone: room.clone(),
        ears: Arc::new(Hears),
        mouths: Arc::new(reads.clone()),
        loudspeaker: Arc::new(Hall),
        packs: |_| &PACK,
        http: reqwest::Client::new(),
    });
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();

    // Not downloaded: the microphone stays closed. The download is on record.
    assert_eq!(
        core.voice_listen(&owner).await.unwrap(),
        Err(VoiceProblem::NotInstalled)
    );
    assert!(matches!(
        core.voice_install(&Actor::System, PackId::Hearing).await,
        Err(CoreError::PermissionDenied(_))
    ));
    core.voice_install(&owner, PackId::Hearing).await.unwrap();
    let mut seen = Vec::new();
    for _ in 0..500 {
        seen = core
            .security
            .query_audit(&owner, &AuditQuery::default())
            .await
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.action)
            .filter(|a| a.starts_with("package."))
            .collect();
        if seen.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    seen.sort();
    assert_eq!(seen, ["package.install", "package.install.result"]);

    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a"), "").unwrap();
    assert!(matches!(
        core.voice_listen(&Actor::System).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert_eq!(room.opened.load(SeqCst), 0);

    let id = core.voice_listen(&owner).await.unwrap().unwrap();
    assert_eq!(room.open.load(SeqCst), 1);
    let heard = core.voice.finish(id).await.unwrap().heard;
    assert_eq!(
        heard,
        Heard::Text {
            text: "Dzień dobry.".into()
        }
    );
    assert_eq!(room.open.load(SeqCst), 0);

    // Reading out: only for the owner, only with a voice they chose, never with an unknown one.
    assert!(matches!(
        core.voice_speak(&Actor::System, "pl").await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert_eq!(
        core.voice_speak(&owner, "pl").await.unwrap(),
        Err(VoiceProblem::NotInstalled)
    );
    let chosen = |voice: &str, speed| VoiceSettings {
        voice: Some(voice.into()),
        speed,
        ..Default::default()
    };
    for wrong in [chosen("natural:../../x", 100), chosen("natural:M1", 1000)] {
        assert!(core.set_voice_settings(wrong).await.is_err());
    }
    let settings = chosen("natural:M1", 150);
    core.set_voice_settings(settings).await.unwrap();
    let mut events = core.voice.subscribe();
    let id = core.voice_speak(&owner, "pl").await.unwrap().unwrap();
    assert!(core.voice.speak_more(id, "Zostało 15% zadań."));
    let told = async {
        loop {
            if let VoiceEvent::Speaking { state, .. } = events.recv().await.unwrap()
                && state != SpeakState::Preparing
            {
                break state;
            }
        }
    };
    assert_eq!(told.await, SpeakState::Speaking);
    let said = reads.0.lock().unwrap()[0].clone();
    assert_eq!(
        (said.text.as_str(), said.voice.as_str()),
        ("Zostało 15 procent zadań.", "M1")
    );
    assert_eq!((said.language.as_str(), said.speed), ("pl", 1.5));
    core.set_emergency_stop(true).await.unwrap();
    assert_eq!(core.voice.status().speaking, None);
    assert!(!core.voice.speak_more(id, "więcej"));
    assert_eq!(
        core.voice_speak(&owner, "pl").await.unwrap(),
        Err(VoiceProblem::Stopped)
    );
    core.set_emergency_stop(false).await.unwrap();

    // The stop closes an open microphone, keeps it closed, and refuses downloads.
    let id = core.voice_listen(&owner).await.unwrap().unwrap();
    core.set_emergency_stop(true).await.unwrap();
    assert!(core.voice.finish(id).await.is_err());
    for _ in 0..200 {
        if room.open.load(SeqCst) == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(room.open.load(SeqCst), 0);
    let opened = room.opened.load(SeqCst);
    assert_eq!(
        core.voice_listen(&owner).await.unwrap(),
        Err(VoiceProblem::Stopped)
    );
    assert_eq!(room.opened.load(SeqCst), opened);
    assert!(matches!(
        core.voice_install(&owner, PackId::Hearing).await,
        Err(CoreError::Conflict(_))
    ));

    assert!(!core.voice_settings().await.unwrap().check_before_sending);
    let settings = VoiceSettings {
        check_before_sending: true,
        ..Default::default()
    };
    core.set_voice_settings(settings.clone()).await.unwrap();
    assert_eq!(core.voice_settings().await.unwrap(), settings);
}
