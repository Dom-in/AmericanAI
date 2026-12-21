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

/// Needs this long to write something down.
#[derive(Clone, Copy, Default)]
struct Hears(std::time::Duration);
impl OpenEars for Hears {
    fn open(&self, _: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>> {
        let ears = *self;
        Box::pin(async move { Ok(Box::new(ears) as Box<dyn Ears>) })
    }
}
impl Ears for Hears {
    fn transcribe(&mut self, _: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>> {
        let work = self.0;
        Box::pin(async move {
            tokio::time::sleep(work).await;
            Ok(Some("Dzień dobry.".into()))
        })
    }
    fn watch(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Vec<f32>, String>> {
        Box::pin(async move { Ok(vec![0.9; sound.len().div_ceil(512)]) })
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
        ears: Arc::new(Hears::default()),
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

    // Hands-free is for the owner too, and the stop ends it.
    assert!(matches!(
        core.voice_hands_free(&Actor::System).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let id = core.voice_hands_free(&owner).await.unwrap().unwrap();
    core.set_emergency_stop(true).await.unwrap();
    assert_eq!(
        core.voice.next_turn(id).await,
        Err(VoiceProblem::NotListening)
    );
    assert_eq!(
        core.voice_hands_free(&owner).await.unwrap(),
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

/// Speak for half a second and end it as a voice message.
async fn recorded(core: &AppCore, owner: &Actor) -> aai_app::attachments::RecordedVoice {
    let id = core.voice_listen(owner).await.unwrap().unwrap();
    core.voice_message_finish(owner, id).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_voice_message_stays_here_and_the_model_gets_its_words() {
    use aai_app::{NewConversation, TurnRequest};
    use aai_gateway::{ContentPart, MockProvider, ModelInfo, NewAccount, ProviderKind};

    let dir = tempfile::tempdir().unwrap();
    let mut core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let folder = dir.path().join("voice");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a"), "").unwrap();
    core.voice = VoiceService::with(Setup {
        folder,
        microphone: Arc::new(Room::default()),
        ears: Arc::new(Hears::default()),
        mouths: Arc::new(Reads::default()),
        loudspeaker: Arc::new(Hall),
        packs: |_| &PACK,
        http: reqwest::Client::new(),
    });
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(aai_org::NewCompany::named("Studio"))
        .await
        .unwrap();
    let ada = aai_org::NewEmployee::new(
        company.id,
        "Ada",
        "Developer",
        aai_org::RoleKind::Specialist,
    );
    let ada = core.org.hire_employee(ada).await.unwrap().id;

    // To an employee: the message is the words; the recording is put on it afterwards.
    let done = recorded(&core, &owner).await;
    assert_eq!(
        done.listened.heard,
        Heard::Text {
            text: "Dzień dobry.".into()
        }
    );
    let recording = done.recording.unwrap();
    assert_eq!(recording.size_bytes, 44 + 16_000);
    assert!(core.voice_messages(&owner, ada).await.unwrap().is_empty());
    let sent = core
        .team_chat_post(&owner, ada, "Dzień dobry.")
        .await
        .unwrap();
    core.voice_message_attach(&owner, sent.id, recording.id)
        .await
        .unwrap();
    let kept = core.voice_messages(&owner, ada).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].message_id, kept[0].attachment.id),
        (sent.id, recording.id)
    );
    // One recording for one message, only on one's own, and only what was recorded.
    let second = recorded(&core, &owner).await.recording.unwrap();
    assert!(
        core.voice_message_attach(&owner, sent.id, second.id)
            .await
            .is_err()
    );
    assert!(
        core.voice_message_attach(&Actor::System, sent.id, second.id)
            .await
            .is_err()
    );
    // It is played here and its bytes are not handed out; another file is not played.
    let mut events = core.voice.subscribe();
    let played = core.voice_message_play(&owner, recording.id, 100).await;
    let id = played.unwrap().unwrap();
    loop {
        if let VoiceEvent::Speaking { id: of, state } = events.recv().await.unwrap()
            && state == SpeakState::Speaking
        {
            assert_eq!(of, id);
            break;
        }
    }
    assert!(core.attachment_open(&owner, recording.id).await.is_err());
    core.voice.hush(Some(id));

    // In Model chat: sent with the message like a file, but never to the model.
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Work".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap()
        .id;
    let provider = MockProvider::with_models(vec![ModelInfo::basic("m")]);
    core.gateway
        .install_provider(account, Arc::new(provider.clone()));
    core.gateway.discover_models(account).await.unwrap();
    let chat = core
        .conversations()
        .create(NewConversation::default())
        .await
        .unwrap()
        .id;
    let check = core
        .attachments_check(&owner, &[second.id], account, "m", Some(chat))
        .await;
    assert!(!check.unwrap().blocked);
    let turn = |text: &str, attachments| TurnRequest {
        request_id: aai_core::id::MessageId::new().to_string(),
        conversation_id: chat,
        text: Some(text.into()),
        account_id: account,
        model_id: "m".into(),
        attachments,
        older_files_ok: false,
    };
    for (text, files) in [("Dzień dobry.", vec![second.id]), ("Dalej.", vec![])] {
        core.run_turn_as(&owner, turn(text, files), |_| {})
            .await
            .unwrap();
    }
    let request = provider.requests().pop().unwrap();
    let said: Vec<_> = request
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .map(|p| match p {
            ContentPart::Text { text } => text.as_str(),
            _ => panic!("only text goes out"),
        })
        .collect();
    assert_eq!(
        (said.first(), said.last()),
        (Some(&"Dzień dobry."), Some(&"Dalej."))
    );
    assert!(!said.iter().any(|t| t.contains("voice-message")));
    let kept = core.conversation_attachments(&owner, chat).await.unwrap();
    assert_eq!(kept.len(), 1);

    // It goes with its conversation, row and file.
    let stored = dir.path().join("ws/.attachments");
    let files = || std::fs::read_dir(&stored).map_or(0, Iterator::count);
    assert_eq!(files(), 2);
    core.delete_conversation(chat).await.unwrap();
    assert_eq!(files(), 1);

    // The owner deletes only the sound; the message stays.
    assert!(
        core.voice_message_remove(&Actor::System, recording.id)
            .await
            .is_err()
    );
    core.voice_message_remove(&owner, recording.id)
        .await
        .unwrap();
    assert_eq!(files(), 0);
    assert!(core.voice_messages(&owner, ada).await.unwrap().is_empty());
    let me = aai_comms::Participant::Owner;
    let message = core.comms.get_message(sent.id, me).await.unwrap();
    assert_eq!(message.body, "Dzień dobry.");
}

#[tokio::test]
async fn a_voice_message_taken_back_while_it_is_written_down_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let folder = dir.path().join("voice");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a"), "").unwrap();
    core.voice = VoiceService::with(Setup {
        folder,
        microphone: Arc::new(Room::default()),
        ears: Arc::new(Hears(std::time::Duration::from_millis(400))),
        mouths: Arc::new(Reads::default()),
        loudspeaker: Arc::new(Hall),
        packs: |_| &PACK,
        http: reqwest::Client::new(),
    });
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();

    let id = core.voice_listen(&owner).await.unwrap().unwrap();
    let (kept, ()) = tokio::join!(core.voice_message_finish(&owner, id), async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        core.voice.cancel(Some(id));
    });
    assert_eq!(kept.unwrap(), Err(VoiceProblem::Stopped));
    let stored = dir.path().join("ws/.attachments");
    assert_eq!(std::fs::read_dir(stored).map_or(0, Iterator::count), 0);
    let rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM attachments")
        .fetch_one(core.db.pool())
        .await
        .unwrap();
    assert_eq!(rows.0, 0);
    // Afterwards the owner can speak again, and that is kept.
    assert!(recorded(&core, &owner).await.recording.is_some());
}
