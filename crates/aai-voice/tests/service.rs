//! Listening and downloading, with a microphone and ears made for the test
//! and a web server on this computer.

use aai_voice::audio::{Loudspeaker, Microphone, OpenLoudspeaker, OpenMicrophone, Queue};
use aai_voice::mouth::{Choice, Family, Line, Mouth, OpenMouth, Sound, WindowsVoice};
use aai_voice::packs::{File, Member, Pack, PackId, Source};
use aai_voice::service::{EndReason, PackProblem, PackState, Setup};
use aai_voice::worker::{Ears, OpenEars};
use aai_voice::{Heard, SpeakId, SpeakState, SpeakWith, VoiceEvent, VoiceProblem, VoiceService};
use futures::future::BoxFuture;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

macro_rules! file {
    ($path:literal, $member:expr) => {
        File {
            path: $path,
            url: concat!("http://voice.test/", $path),
            size: 0,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            member: $member,
        }
    };
}
static EMPTY: Source = Source {
    name: "",
    author: "",
    licence: "",
    licence_url: "",
    page: "",
    files: &[file!("hearing/a", None)],
};
/// A pack that is there as soon as its empty file is.
static SMALL: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&EMPTY],
};

#[derive(Default)]
struct Room {
    sound: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<f32>>>>,
    open: Arc<AtomicBool>,
    opened: AtomicUsize,
    /// How long the device takes to open.
    slow: Mutex<Duration>,
    locked: AtomicBool,
}
struct Closes(Arc<AtomicBool>);
impl Drop for Closes {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}
impl Microphone for Room {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem> {
        std::thread::sleep(*self.slow.lock().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        *self.sound.lock().unwrap() = Some(tx);
        self.open.store(true, SeqCst);
        self.opened.fetch_add(1, SeqCst);
        Ok(OpenMicrophone {
            rate: 16_000,
            sound: rx,
            device: Box::new(Closes(self.open.clone())),
        })
    }
    fn is_locked_away(&self) -> bool {
        self.locked.load(SeqCst)
    }
}
impl Room {
    fn say(&self, seconds: f32) {
        self.hear(0.25, seconds);
    }
    fn hear(&self, loud: f32, seconds: f32) {
        let sound = vec![loud; (16_000.0 * seconds) as usize];
        self.sound
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(sound)
            .unwrap();
    }
    fn unplug(&self) {
        self.sound.lock().unwrap().take();
    }
}

/// This loud, the microphone hears the app's own voice.
const VOICE: f32 = 0.5;

/// Says how long the sound was, or `None` for silence; or never answers.
/// Hears the words of [`VOICE`].
struct Counting {
    stuck: bool,
}
impl OpenEars for Counting {
    fn open(&self, _: PathBuf) -> BoxFuture<'_, Result<Box<dyn Ears>, String>> {
        let stuck = self.stuck;
        Box::pin(async move { Ok(Box::new(Counting { stuck }) as Box<dyn Ears>) })
    }
}
impl Ears for Counting {
    fn transcribe(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            if self.stuck {
                std::future::pending::<()>().await;
            }
            if sound.contains(&VOICE) && !sound.contains(&0.25) {
                return Ok(Some("pierwsze zdanie".into()));
            }
            let tenths = sound.iter().filter(|s| **s != 0.0).count() / 1600;
            Ok((tenths > 0).then(|| format!("{tenths} tenths")))
        })
    }
    fn watch(&mut self, sound: Vec<f32>) -> BoxFuture<'_, Result<Vec<f32>, String>> {
        let likely = |step: &[f32]| if step[0] != 0.0 { 0.9 } else { 0.0 };
        Box::pin(async move { Ok(sound.chunks(512).map(likely).collect()) })
    }
}

/// Every line becomes 0.1 s of sound; "slow" lines take ten seconds to make.
#[derive(Default, Clone)]
struct Reader {
    said: Arc<Mutex<Vec<(Family, Line)>>>,
    opened: Arc<AtomicUsize>,
}
impl OpenMouth for Reader {
    fn open(
        &self,
        family: Family,
        _: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn Mouth>, VoiceProblem>> {
        self.opened.fetch_add(1, SeqCst);
        let me = ReaderMouth(self.clone(), family);
        Box::pin(async move { Ok(Box::new(me) as Box<dyn Mouth>) })
    }
    fn windows_voices(&self) -> Vec<WindowsVoice> {
        vec![WindowsVoice {
            id: "zira".into(),
            name: "Zira".into(),
            language: "en-US".into(),
            female: true,
        }]
    }
}
struct ReaderMouth(Reader, Family);
impl Mouth for ReaderMouth {
    fn say<'a>(&'a mut self, line: &'a Line) -> BoxFuture<'a, Result<Sound, VoiceProblem>> {
        Box::pin(async move {
            self.0.said.lock().unwrap().push((self.1, line.clone()));
            if line.text.contains("slow") {
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
            Ok(Sound {
                rate: 8000,
                samples: vec![0.5; 800],
            })
        })
    }
}

/// A loudspeaker into which nobody listens until [`Hall::play`].
#[derive(Default)]
struct Hall {
    queue: Mutex<Option<Arc<Queue>>>,
    open: Arc<AtomicBool>,
}
impl Loudspeaker for Hall {
    fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem> {
        let queue = Arc::new(Queue::default());
        *self.queue.lock().unwrap() = Some(queue.clone());
        self.open.store(true, SeqCst);
        Ok(OpenLoudspeaker {
            rate: 8000,
            delay: Duration::ZERO,
            queue,
            device: Box::new(Closes(self.open.clone())),
        })
    }
}
impl Hall {
    /// Play everything that waits; how many samples were not silence.
    fn play(&self) -> usize {
        let queue = self.queue.lock().unwrap().clone().unwrap();
        let mut out = vec![0.0; queue.waiting()];
        queue.take(&mut out);
        out.iter().filter(|s| s.abs() > 0.1).count()
    }
}

struct Desk {
    voice: VoiceService,
    room: Arc<Room>,
    folder: tempfile::TempDir,
    reader: Reader,
    hall: Arc<Hall>,
}

fn desk(stuck: bool) -> Desk {
    let folder = tempfile::tempdir().unwrap();
    let room = Arc::new(Room::default());
    let (reader, hall) = (Reader::default(), Arc::new(Hall::default()));
    let voice = VoiceService::with(Setup {
        folder: folder.path().into(),
        microphone: room.clone(),
        ears: Arc::new(Counting { stuck }),
        mouths: Arc::new(reader.clone()),
        loudspeaker: hall.clone(),
        packs: |_| &SMALL,
        http: reqwest::Client::new(),
    });
    Desk {
        voice,
        room,
        folder,
        reader,
        hall,
    }
}

impl Desk {
    fn ready(self) -> Self {
        std::fs::create_dir_all(self.folder.path().join("hearing")).unwrap();
        std::fs::write(self.folder.path().join("hearing/a"), "").unwrap();
        self
    }
}

#[tokio::test]
async fn nothing_opens_the_microphone_before_the_download() {
    let desk = desk(false);
    assert_eq!(desk.voice.listen().await, Err(VoiceProblem::NotInstalled));
    assert_eq!(desk.room.opened.load(SeqCst), 0);
    assert_eq!(desk.voice.status().packs[0].state, PackState::Missing);
}

#[tokio::test]
async fn what_was_said_becomes_text_and_the_microphone_closes() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.listen().await.unwrap();
    assert!(desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.status().listening, Some(id));
    assert_eq!(
        desk.voice.listen().await,
        Err(VoiceProblem::AlreadyListening)
    );
    desk.room.say(0.5);
    // The word that was still being said when the button was let go.
    let (heard, ()) = tokio::join!(desk.voice.finish(id), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        desk.room.say(0.2);
    });
    let heard = heard.unwrap();
    assert_eq!(
        heard.heard,
        Heard::Text {
            text: "7 tenths".into()
        }
    );
    assert!((heard.seconds - 0.7).abs() < 0.01);
    assert!(!desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.status().listening, None);
    assert!(matches!(events.recv().await, Ok(VoiceEvent::Level { level, .. }) if level > 0.5));
    // No event carries the words.
    while let Ok(event) = events.try_recv() {
        assert!(!serde_json::to_string(&event).unwrap().contains("tenths"));
    }
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));
}

#[tokio::test]
async fn silence_is_not_words() {
    let desk = desk(false).ready();
    let id = desk.voice.listen().await.unwrap();
    assert_eq!(desk.voice.finish(id).await.unwrap().heard, Heard::Nothing);
}

#[tokio::test]
async fn cancelling_and_stopping_close_the_microphone_and_forget_the_sound() {
    let desk = desk(false).ready();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.5);
    desk.voice.cancel(Some(id));
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));

    let id = desk.voice.listen().await.unwrap();
    let mut events = desk.voice.subscribe();
    desk.room.say(0.5);
    desk.voice.stop_all();
    loop {
        if let VoiceEvent::Ended { id: ended, reason } = events.recv().await.unwrap() {
            assert_eq!((ended, reason), (id, EndReason::Stopped));
            break;
        }
    }
    assert!(!desk.room.open.load(SeqCst));
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));
    // Afterwards the owner can speak again.
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.3);
    assert_eq!(
        desk.voice.finish(id).await.unwrap().heard,
        Heard::Text {
            text: "3 tenths".into()
        }
    );
}

#[tokio::test]
async fn a_stop_also_ends_the_writing_down() {
    let desk = desk(true).ready();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.5);
    let (heard, ()) = tokio::join!(desk.voice.finish(id), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        desk.voice.stop_all();
    });
    assert_eq!(heard, Err(VoiceProblem::Stopped));
}

#[tokio::test]
async fn an_unplugged_microphone_is_said_and_what_came_before_is_kept() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.listen().await.unwrap();
    desk.room.say(0.4);
    desk.room.unplug();
    while !matches!(
        events.recv().await.unwrap(),
        VoiceEvent::Ended {
            reason: EndReason::MicrophoneLost,
            ..
        }
    ) {}
    assert_eq!(
        desk.voice.finish(id).await.unwrap().heard,
        Heard::Text {
            text: "4 tenths".into()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_forgotten_microphone_closes_by_itself() {
    let desk = desk(false).ready();
    desk.voice.listen().await.unwrap();
    tokio::time::sleep(aai_voice::service::LONGEST_RECORDING + Duration::from_secs(1)).await;
    assert!(!desk.room.open.load(SeqCst));
}

// ---- reading out ---------------------------------------------------------------------------

fn with(voice: &str) -> SpeakWith {
    SpeakWith {
        voice: Choice::parse(voice).unwrap(),
        speed: 1.25,
        likely: "pl".into(),
    }
}

/// Waits for this state of `id`.
async fn until(
    events: &mut tokio::sync::broadcast::Receiver<VoiceEvent>,
    id: SpeakId,
    wanted: SpeakState,
) {
    loop {
        if let VoiceEvent::Speaking { id: of, state } = events.recv().await.unwrap()
            && of == id
        {
            if state == wanted {
                return;
            }
            assert!(!matches!(state, SpeakState::Ended { .. }), "{state:?}");
        }
    }
}
const DONE: SpeakState = SpeakState::Ended { problem: None };

#[tokio::test]
async fn an_answer_is_heard_while_it_is_still_being_written() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.speak(with("natural:F2")).unwrap();
    assert!(desk.voice.speak_more(id, "Gotowe, to kosztuje 1250 zł."));
    until(&mut events, id, SpeakState::Speaking).await;
    assert!(desk.hall.play() > 700);
    // An English sentence in the same answer gets an English reading.
    assert!(desk.voice.speak_more(
        id,
        "The rest of this answer is written in English, all of it."
    ));
    desk.voice.speak_end(id);
    assert!(!desk.voice.speak_more(id, "too late"));
    let playing = async {
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            desk.hall.play();
        }
    };
    tokio::select! {
        () = playing => unreachable!(),
        () = until(&mut events, id, DONE) => {}
    }
    assert!(!desk.hall.open.load(SeqCst));
    assert_eq!(desk.voice.status().speaking, None);
    let said = desk.reader.said.lock().unwrap().clone();
    assert_eq!(said.len(), 2);
    assert_eq!(
        said[0].1.text,
        "Gotowe, to kosztuje tysiąc dwieście pięćdziesiąt złotych."
    );
    assert_eq!((said[0].1.language.as_str(), said[0].1.speed), ("pl", 1.25));
    assert_eq!(
        (said[1].1.language.as_str(), said[1].1.voice.as_str()),
        ("en", "F2")
    );
    // No event carries the words, and the voices were loaded once.
    while let Ok(event) = events.try_recv() {
        assert!(!serde_json::to_string(&event).unwrap().contains("Gotowe"));
    }
    assert_eq!(desk.reader.opened.load(SeqCst), 1);
}

#[tokio::test]
async fn stopping_and_pressing_to_talk_are_silence_at_once() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    for press_to_talk in [false, true] {
        let id = desk.voice.speak(with("natural:F1")).unwrap();
        desk.voice.speak_more(id, "Pierwsze zdanie. ");
        until(&mut events, id, SpeakState::Speaking).await;
        if press_to_talk {
            let listening = desk.voice.listen().await.unwrap();
            assert_eq!(
                desk.voice.speak(with("natural:F1")),
                Err(VoiceProblem::AlreadyListening)
            );
            desk.voice.cancel(Some(listening));
        } else {
            desk.voice.hush(Some(id));
        }
        until(&mut events, id, DONE).await;
        assert!(!desk.hall.open.load(SeqCst));
        assert!(!desk.voice.speak_more(id, "więcej"));
    }
    // Being stopped in the middle of a sentence does not cost loading the voices again ...
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "slow");
    while desk.reader.said.lock().unwrap().len() < 3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    desk.voice.hush(None);
    until(&mut events, id, DONE).await;
    assert_eq!(desk.reader.opened.load(SeqCst), 1);
    // ... but "Stop everything" also ends the work.
    desk.voice.stop_all();
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "Znowu.");
    tokio::time::timeout(
        Duration::from_secs(5),
        until(&mut events, id, SpeakState::Speaking),
    )
    .await
    .unwrap();
    assert_eq!(desk.reader.opened.load(SeqCst), 2);
}

#[tokio::test]
async fn an_answer_that_begins_while_the_microphone_opens_is_not_heard_by_it() {
    let desk = desk(false).ready();
    *desk.room.slow.lock().unwrap() = Duration::from_millis(300);
    let (listening, spoken) = tokio::join!(desk.voice.listen(), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let id = desk.voice.speak(with("natural:F1")).unwrap();
        desk.voice.speak_more(id, "Pierwsze zdanie.");
        id
    });
    listening.unwrap();
    assert!(!desk.voice.speak_more(spoken, "Drugie zdanie."));
    assert_eq!(desk.voice.status().speaking, None);
    assert_eq!(
        desk.voice.speak(with("natural:F1")),
        Err(VoiceProblem::AlreadyListening)
    );
}

#[tokio::test]
async fn without_a_voice_for_the_language_it_says_so() {
    // Nothing downloaded; Windows has an English voice only.
    let desk = desk(false);
    let mut events = desk.voice.subscribe();
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice
        .speak_more(id, "Dzień dobry, plan na piątek jest już gotowy.");
    let problem = Some(VoiceProblem::NoVoiceForLanguage);
    loop {
        if let VoiceEvent::Speaking {
            state: SpeakState::Ended { problem: p },
            ..
        } = events.recv().await.unwrap()
        {
            assert_eq!(p, problem);
            break;
        }
    }
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice
        .speak_more(id, "Good morning, the plan for Friday is ready for you.");
    until(&mut events, id, SpeakState::Speaking).await;
    assert_eq!(desk.reader.said.lock().unwrap()[0].0, Family::Windows);
}

#[tokio::test]
async fn an_unplugged_loudspeaker_ends_it() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "Pierwsze zdanie.");
    desk.voice.speak_end(id);
    until(&mut events, id, SpeakState::Speaking).await;
    desk.hall.queue.lock().unwrap().as_ref().unwrap().lose();
    let problem = Some(VoiceProblem::NoLoudspeaker);
    until(&mut events, id, SpeakState::Ended { problem }).await;
}

// ---- hands-free ----------------------------------------------------------------------------

#[tokio::test]
async fn hands_free_every_turn_becomes_text_until_it_is_closed() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let id = desk.voice.hands_free().await.unwrap();
    assert_eq!(desk.voice.status().listening, Some(id));
    let busy = Err(VoiceProblem::AlreadyListening);
    assert_eq!(desk.voice.listen().await, busy);
    assert_eq!(desk.voice.hands_free().await, busy);
    for (seconds, text) in [(0.5, "5 tenths"), (0.8, "8 tenths")] {
        desk.room.say(seconds);
        desk.room.hear(0.0, 1.2);
        assert_eq!(desk.voice.next_turn(id).await.as_deref(), Ok(text));
        assert!(desk.room.open.load(SeqCst));
    }
    // Closing it forgets what is being said.
    desk.room.say(0.5);
    let (next, ()) = tokio::join!(desk.voice.next_turn(id), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        desk.voice.cancel(Some(id));
    });
    assert_eq!(next, Err(VoiceProblem::NotListening));
    assert_eq!(
        desk.voice.next_turn(id).await,
        Err(VoiceProblem::NotListening)
    );
    let mut states = Vec::new();
    loop {
        match events.recv().await.unwrap() {
            VoiceEvent::Turn { state, .. } => states.push(state),
            VoiceEvent::Ended { reason, .. } => {
                assert_eq!(reason, EndReason::Stopped);
                break;
            }
            event => assert!(!serde_json::to_string(&event).unwrap().contains("tenths")),
        }
    }
    use aai_voice::TurnState::{Speaking, Waiting, Writing};
    let turn = [Speaking, Writing, Waiting];
    assert_eq!(states, [&turn[..], &turn, &[Speaking]].concat());
    assert!(!desk.room.open.load(SeqCst));
    // "Stop everything" ends it too.
    let id = desk.voice.hands_free().await.unwrap();
    desk.voice.stop_all();
    assert_eq!(
        desk.voice.next_turn(id).await,
        Err(VoiceProblem::NotListening)
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!desk.room.open.load(SeqCst));
}

#[tokio::test]
async fn a_hidden_window_or_a_locked_windows_closes_the_microphone() {
    let desk = desk(false).ready();
    let closed = async || {
        for _ in 0..100 {
            if !desk.room.open.load(SeqCst) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    };
    // Hidden behind the tray icon, or minimised.
    let id = desk.voice.hands_free().await.unwrap();
    desk.room.say(0.5);
    desk.voice.set_in_sight(false);
    assert!(closed().await);
    let gone = Err(VoiceProblem::NotListening);
    assert_eq!(desk.voice.next_turn(id).await, gone);
    let opened = desk.room.opened.load(SeqCst);
    assert_eq!(desk.voice.listen().await, Err(VoiceProblem::Stopped));
    let refused = desk.voice.hands_free().await;
    assert_eq!(refused, Err(VoiceProblem::Stopped));
    assert_eq!(desk.room.opened.load(SeqCst), opened);
    // Hidden while the microphone opens.
    desk.voice.set_in_sight(true);
    *desk.room.slow.lock().unwrap() = Duration::from_millis(300);
    let (listening, ()) = tokio::join!(desk.voice.hands_free(), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        desk.voice.set_in_sight(false);
    });
    assert_eq!(listening, Err(VoiceProblem::Stopped));
    assert!(closed().await);
    *desk.room.slow.lock().unwrap() = Duration::ZERO;
    desk.voice.set_in_sight(true);

    // Win+L, whatever the microphone is open for.
    let id = desk.voice.hands_free().await.unwrap();
    desk.room.locked.store(true, SeqCst);
    assert!(closed().await);
    assert_eq!(desk.voice.next_turn(id).await, gone);
    desk.room.locked.store(false, SeqCst);
    let id = desk.voice.listen().await.unwrap();
    desk.room.locked.store(true, SeqCst);
    assert!(closed().await);
    assert_eq!(desk.voice.finish(id).await, Err(VoiceProblem::NotListening));
}

#[tokio::test]
async fn without_headphones_nothing_is_heard_while_the_voice_speaks() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let turn = desk.voice.hands_free().await.unwrap();
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "Pierwsze zdanie.");
    until(&mut events, id, SpeakState::Speaking).await;
    // The voice, words nobody knows because the room changed them, and the owner.
    desk.room.hear(VOICE, 1.0);
    desk.room.hear(0.0, 1.2);
    desk.room.say(2.0);
    desk.room.hear(0.0, 1.2);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(desk.voice.status().speaking, Some(id));
    // What is still in the air after "Interrupt" is the voice as well.
    desk.voice.hush(Some(id));
    desk.room.say(0.3);
    tokio::time::sleep(Duration::from_millis(900)).await;
    // The first thing that is handed over was said after that.
    desk.room.say(0.5);
    desk.room.hear(0.0, 1.2);
    let next = tokio::time::timeout(Duration::from_secs(5), desk.voice.next_turn(turn));
    assert_eq!(next.await.unwrap().as_deref(), Ok("5 tenths"));
}

#[tokio::test]
async fn the_voice_does_not_begin_while_the_owner_speaks() {
    let desk = desk(false).ready();
    let mut events = desk.voice.subscribe();
    let turn = desk.voice.hands_free().await.unwrap();
    desk.room.say(0.5);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "Pierwsze zdanie.");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!desk.hall.open.load(SeqCst));
    desk.room.say(0.5);
    desk.room.hear(0.0, 1.2);
    assert_eq!(desk.voice.next_turn(turn).await.as_deref(), Ok("10 tenths"));
    // What it wanted to say is out of date now.
    until(&mut events, id, DONE).await;
    assert!(!desk.hall.open.load(SeqCst));
}

#[tokio::test]
async fn with_headphones_the_owner_interrupts_the_voice_and_the_voice_does_not_interrupt_itself() {
    let desk = desk(false).ready();
    desk.voice.set_headphones(true);
    let mut events = desk.voice.subscribe();
    let turn = desk.voice.hands_free().await.unwrap();
    let id = desk.voice.speak(with("natural:F1")).unwrap();
    desk.voice.speak_more(id, "Pierwsze zdanie.");
    until(&mut events, id, SpeakState::Speaking).await;
    // The sound below arrives at once, but is counted as lasting until now.
    tokio::time::sleep(Duration::from_millis(500)).await;
    desk.room.hear(VOICE, 1.0);
    desk.room.hear(0.0, 1.2);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(desk.voice.status().speaking, Some(id));
    // The voice stops while the owner is still speaking.
    desk.room.say(1.0);
    tokio::time::timeout(Duration::from_secs(5), until(&mut events, id, DONE))
        .await
        .unwrap();
    assert!(!desk.hall.open.load(SeqCst));
    desk.room.say(0.5);
    desk.room.hear(0.0, 1.2);
    // The first thing that is handed over is the owner's.
    assert_eq!(desk.voice.next_turn(turn).await.as_deref(), Ok("15 tenths"));
}

#[tokio::test(start_paused = true)]
async fn hands_free_closes_by_itself_when_nobody_speaks() {
    let desk = desk(false).ready();
    let id = desk.voice.hands_free().await.unwrap();
    let mut events = desk.voice.subscribe();
    tokio::time::sleep(aai_voice::service::LONGEST_QUIET + Duration::from_secs(1)).await;
    let reason = EndReason::Quiet;
    assert_eq!(
        events.recv().await.unwrap(),
        VoiceEvent::Ended { id, reason }
    );
    assert!(!desk.room.open.load(SeqCst));
}

// ---- downloads -----------------------------------------------------------------------------

/// "hello voice", as it is and inside a .tgz.
const HELLO: &[u8] = b"hello voice";
const HELLO_SHA: &str = "7c1fb7f5d979509eb9505b6837438c2dea95086b49289daddbbf68839f60a51b";
const TGZ: &[u8] = include_bytes!("hello.tgz");
static DOWNLOADED: Source = Source {
    files: &[
        File {
            path: "hearing/plain",
            url: "http://voice.test/plain",
            size: HELLO.len() as u64,
            sha256: HELLO_SHA,
            member: None,
        },
        File {
            path: "runtime/packed",
            url: "http://voice.test/packed",
            size: TGZ.len() as u64,
            sha256: "80f71bba0cd8e67be2aa1a4c3c5e46937a787b224b41470b9d5175b2f8ba1c30",
            member: Some(Member {
                name: "package/hello.txt",
                size: HELLO.len() as u64,
                sha256: HELLO_SHA,
            }),
        },
    ],
    ..EMPTY_PARTS
};
const EMPTY_PARTS: Source = Source {
    name: "",
    author: "",
    licence: "",
    licence_url: "",
    page: "",
    files: &[],
};
static BIGGER: Pack = Pack {
    id: PackId::Hearing,
    sources: &[&DOWNLOADED],
};

/// Never downloaded.
static OTHER: Pack = Pack {
    id: PackId::Speaking,
    sources: &[&Source {
        files: &[file!("speaking/b", None)],
        ..EMPTY_PARTS
    }],
};

/// Answers `/plain` and `/packed`; `spoil` changes a byte of the first.
async fn server(spoil: bool, ranges: Arc<Mutex<Vec<String>>>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                if socket.read_exact(&mut byte).await.is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            let mut body = if request.starts_with("get /plain") {
                HELLO.to_vec()
            } else {
                TGZ.to_vec()
            };
            if spoil {
                body[3] ^= 1;
            }
            let from = request
                .lines()
                .find_map(|l| l.strip_prefix("range: bytes="));
            let (status, body) = match from {
                Some(from) => {
                    ranges.lock().unwrap().push(from.to_string());
                    let from: usize = from.trim_end_matches('-').parse().unwrap();
                    ("206 Partial Content", body.split_off(from))
                }
                None => ("200 OK", body),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        }
    });
    address
}

async fn downloading(spoil: bool, ranges: Arc<Mutex<Vec<String>>>) -> Desk {
    let address = server(spoil, ranges).await;
    let mut desk = desk(false);
    desk.voice = VoiceService::with(Setup {
        folder: desk.folder.path().into(),
        microphone: desk.room.clone(),
        ears: Arc::new(Counting { stuck: false }),
        mouths: Arc::new(desk.reader.clone()),
        loudspeaker: desk.hall.clone(),
        packs: |id| match id {
            PackId::Hearing => &BIGGER,
            PackId::Speaking => &OTHER,
        },
        http: reqwest::Client::builder()
            .resolve("voice.test", address)
            .no_proxy()
            .build()
            .unwrap(),
    });
    desk
}

/// Installs and waits for the end.
async fn install(desk: &Desk) -> aai_voice::service::PackStatus {
    let mut events = desk.voice.subscribe();
    assert!(desk.voice.install(PackId::Hearing).is_some());
    assert!(desk.voice.install(PackId::Speaking).is_none());
    loop {
        if let VoiceEvent::Pack { status } = events.recv().await.unwrap()
            && matches!(status.state, PackState::Missing | PackState::Ready)
        {
            return status;
        }
    }
}

#[tokio::test]
async fn a_download_is_checked_unpacked_and_can_be_deleted() {
    let desk = downloading(false, Arc::default()).await;
    let status = install(&desk).await;
    // The test's ears never hear the trial sentence, so it says so instead of claiming it works.
    assert_eq!(
        (status.state, status.problem),
        (PackState::Ready, Some(PackProblem::DoesNotWork))
    );
    let at = |p: &str| desk.folder.path().join(p);
    assert_eq!(std::fs::read(at("hearing/plain")).unwrap(), HELLO);
    assert_eq!(std::fs::read(at("runtime/packed")).unwrap(), HELLO);
    assert!(!at("runtime/packed.part").exists());
    desk.voice.remove(PackId::Hearing).await.unwrap();
    assert!(!at("hearing/plain").exists() && !at("runtime/packed").exists());
    assert_eq!(desk.voice.status().packs[0].state, PackState::Missing);
}

#[tokio::test]
async fn an_interrupted_download_goes_on_where_it_ended() {
    let ranges = Arc::default();
    let desk = downloading(false, Arc::clone(&ranges)).await;
    std::fs::create_dir_all(desk.folder.path().join("hearing")).unwrap();
    std::fs::write(desk.folder.path().join("hearing/plain.part"), &HELLO[..4]).unwrap();
    assert_eq!(install(&desk).await.state, PackState::Ready);
    assert_eq!(*ranges.lock().unwrap(), ["4-"]);
    assert_eq!(
        std::fs::read(desk.folder.path().join("hearing/plain")).unwrap(),
        HELLO
    );
}

#[tokio::test]
async fn a_changed_file_is_thrown_away() {
    let desk = downloading(true, Arc::default()).await;
    let status = install(&desk).await;
    assert_eq!(
        (status.state, status.problem),
        (PackState::Missing, Some(PackProblem::WrongFile))
    );
    let left: Vec<_> = std::fs::read_dir(desk.folder.path().join("hearing"))
        .unwrap()
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
