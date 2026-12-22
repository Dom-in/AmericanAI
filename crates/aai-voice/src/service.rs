//! The one object the app uses for voice.

use crate::audio::{
    Loudspeaker, Microphone, OpenMicrophone, RATE, Resampler, SystemLoudspeaker, SystemMicrophone,
    level,
};
use crate::mouth::{OpenMouth, RealMouths, Sound, WindowsVoice};
use crate::packs::{PackId, Source};
use crate::speaker::{SpeakId, SpeakState, SpeakWith, Speaker};
use crate::store::{DownloadProblem, Packs, VoiceFiles};
use crate::worker::{Ears, OpenEars, WorkerEars};
use crate::{VoiceProblem, failed, lock};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

mod hands_free;
use hands_free::HandsFree;
pub use hands_free::{LONGEST_QUIET, TurnState};

/// The microphone closes by itself after this long, whatever the screen does.
pub const LONGEST_RECORDING: Duration = Duration::from_secs(5 * 60);
/// People let go of the button before their last word has ended.
const AFTER_LETTING_GO: Duration = Duration::from_millis(250);
/// The models' memory is given back after this long without speech.
const KEEP_LOADED: Duration = Duration::from_secs(5 * 60);
/// How soon the microphone closes after Windows is locked, at most.
const LOCK_LOOK: Duration = Duration::from_millis(500);
const METER_EVERY: usize = RATE as usize / 15;

/// "Dzień dobry, to jest próba." in 16-bit samples at 16 kHz.
///
/// Made for this app on 2026-12-21 with the voice F1 of Supertonic 3
/// (huggingface.co/Supertone/supertonic-3, revision 3cadd1ee), under the
/// `OpenRAIL-M` licence. Its section 6: "Licensor claims no rights in the
/// Output You generate using the Model", so it may be passed on. The voice
/// itself is not in this file.
static TRIAL: &[u8] = include_bytes!("trial.pcm");
const TRIAL_WORDS: [&str; 2] = ["dobry", "próba"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ListenId(u64);

/// What came of a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Heard {
    Text {
        text: String,
    },
    /// Nobody spoke, or not clearly enough.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listened {
    pub heard: Heard,
    pub seconds: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The longest recording was reached.
    TooLong,
    /// The device went away.
    MicrophoneLost,
    /// Stop everything, or the app was locked.
    Stopped,
    /// Hands-free, and nobody spoke for a long time.
    Quiet,
    /// The speech program did not work.
    Failed,
}

/// Told to the screens. Never contains what was said.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceEvent {
    /// How loud it is right now, 0 to 1.
    Level { id: ListenId, level: f32 },
    /// The microphone closed without being asked to by the screen.
    Ended { id: ListenId, reason: EndReason },
    /// Hands-free: whose turn it is.
    Turn { id: ListenId, state: TurnState },
    /// A download moved on, ended or was deleted.
    Pack { status: PackStatus },
    /// Reading out began, was heard for the first time or ended.
    Speaking {
        id: SpeakId,
        #[serde(flatten)]
        state: SpeakState,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PackState {
    Missing,
    Downloading {
        done: u64,
        total: u64,
    },
    /// Downloaded; trying it once on this computer.
    Checking,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackProblem {
    NoNetwork,
    NotAvailable,
    WrongFile,
    NotSaved,
    /// It is downloaded, but failed its trial on this computer.
    DoesNotWork,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PackStatus {
    pub id: PackId,
    #[serde(flatten)]
    pub state: PackState,
    /// Why the last download did not end well.
    pub problem: Option<PackProblem>,
    pub download_bytes: u64,
    /// What is left of it; less after an interrupted download.
    pub missing_bytes: u64,
    pub sources: &'static [&'static Source],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VoiceStatus {
    pub packs: Vec<PackStatus>,
    pub listening: Option<ListenId>,
    pub speaking: Option<SpeakId>,
}

struct Listening {
    id: ListenId,
    let_go: Option<oneshot::Sender<()>>,
    cancel: CancellationToken,
    recording: JoinHandle<Recording>,
}

struct Recording {
    /// 16 kHz.
    sound: Vec<f32>,
    ended: Option<EndReason>,
}

struct Job {
    id: PackId,
    done: u64,
    checking: bool,
    cancel: CancellationToken,
}

struct Inner {
    files: VoiceFiles,
    http: reqwest::Client,
    microphone: Arc<dyn Microphone>,
    open_ears: Arc<dyn OpenEars>,
    /// Loaded models, if any.
    ears: tokio::sync::Mutex<Option<Box<dyn Ears>>>,
    uses: AtomicU64,
    next: AtomicU64,
    listening: Mutex<Option<Listening>>,
    hands_free: Mutex<Option<HandsFree>>,
    /// Ended, but the owner can still take back what they said.
    writing: Mutex<Vec<(ListenId, CancellationToken)>>,
    /// The window is hidden or minimised.
    out_of_sight: AtomicBool,
    opening: tokio::sync::Mutex<()>,
    job: Mutex<Option<Job>>,
    problems: Mutex<HashMap<PackId, PackProblem>>,
    speaker: Speaker,
    headphones: AtomicBool,
    /// Cancelled and replaced by every stop.
    halt: Mutex<CancellationToken>,
    events: broadcast::Sender<VoiceEvent>,
}

/// Something said that is being written down and kept.
pub struct Writing {
    service: VoiceService,
    id: ListenId,
    cancel: CancellationToken,
}

impl Writing {
    /// The owner took it back, or everything was stopped: nothing may stay.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        lock(&self.service.0.writing).retain(|(id, _)| *id != self.id);
    }
}

/// What the service is made of. Tests bring their own parts.
pub struct Setup {
    pub folder: PathBuf,
    pub microphone: Arc<dyn Microphone>,
    pub ears: Arc<dyn OpenEars>,
    pub mouths: Arc<dyn OpenMouth>,
    pub loudspeaker: Arc<dyn Loudspeaker>,
    pub packs: Packs,
    pub http: reqwest::Client,
}

#[derive(Clone)]
pub struct VoiceService(Arc<Inner>);

impl VoiceService {
    /// `folder` is where the downloads go. Opens nothing and starts nothing.
    pub fn new(folder: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        let program = std::env::current_exe().unwrap_or_default();
        Self::with(Setup {
            folder,
            microphone: Arc::new(SystemMicrophone),
            ears: Arc::new(WorkerEars {
                program: program.clone(),
            }),
            mouths: Arc::new(RealMouths { program }),
            loudspeaker: Arc::new(SystemLoudspeaker),
            packs: PackId::pack,
            http,
        })
    }

    pub fn with(setup: Setup) -> Self {
        let Setup {
            folder,
            microphone,
            ears,
            mouths,
            loudspeaker,
            packs,
            http,
        } = setup;
        let events = broadcast::channel(256).0;
        let files = VoiceFiles::new(folder, packs);
        Self(Arc::new(Inner {
            speaker: Speaker::new(files.clone(), mouths, loudspeaker, events.clone()),
            files,
            http,
            microphone,
            open_ears: ears,
            ears: tokio::sync::Mutex::new(None),
            uses: AtomicU64::new(0),
            next: AtomicU64::new(1),
            headphones: AtomicBool::new(false),
            listening: Mutex::default(),
            hands_free: Mutex::default(),
            writing: Mutex::default(),
            out_of_sight: AtomicBool::new(false),
            opening: tokio::sync::Mutex::default(),
            job: Mutex::default(),
            problems: Mutex::default(),
            halt: Mutex::default(),
            events,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VoiceEvent> {
        self.0.events.subscribe()
    }

    pub fn status(&self) -> VoiceStatus {
        VoiceStatus {
            packs: PackId::ALL.iter().map(|id| self.pack(*id)).collect(),
            listening: lock(&self.0.listening)
                .as_ref()
                .map(|l| l.id)
                .or_else(|| lock(&self.0.hands_free).as_ref().map(|h| h.id)),
            speaking: self.0.speaker.current(),
        }
    }

    fn pack(&self, id: PackId) -> PackStatus {
        let pack = self.0.files.pack(id);
        let missing_bytes = self.0.files.missing_bytes(pack);
        let state = match lock(&self.0.job).as_ref().filter(|job| job.id == id) {
            Some(job) if job.checking => PackState::Checking,
            Some(job) => PackState::Downloading {
                done: job.done,
                total: pack.download_bytes(),
            },
            None if self.0.files.ready(pack) => PackState::Ready,
            None => PackState::Missing,
        };
        PackStatus {
            id,
            state,
            problem: lock(&self.0.problems).get(&id).copied(),
            download_bytes: pack.download_bytes(),
            missing_bytes,
            sources: pack.sources,
        }
    }

    fn tell_pack(&self, id: PackId) {
        let _ = self.0.events.send(VoiceEvent::Pack {
            status: self.pack(id),
        });
    }

    // ---- downloads ------------------------------------------------------------------------

    /// Start downloading. The caller has asked the owner. Follow it with
    /// [`VoiceEvent::Pack`], or wait for what went wrong, if anything.
    /// `None`: a download is already under way.
    pub fn install(&self, id: PackId) -> Option<JoinHandle<Option<PackProblem>>> {
        let cancel = {
            let mut job = lock(&self.0.job);
            if job.is_some() {
                return None;
            }
            let cancel = lock(&self.0.halt).child_token();
            let pack = self.0.files.pack(id);
            let done = pack.download_bytes() - self.0.files.missing_bytes(pack);
            *job = Some(Job {
                id,
                done,
                checking: false,
                cancel: cancel.clone(),
            });
            cancel
        };
        lock(&self.0.problems).remove(&id);
        self.tell_pack(id);
        let me = self.clone();
        Some(tokio::spawn(async move {
            let problem = me.run_install(id, &cancel).await;
            if let Some(problem) = problem {
                lock(&me.0.problems).insert(id, problem);
            }
            *lock(&me.0.job) = None;
            me.tell_pack(id);
            problem
        }))
    }

    async fn run_install(&self, id: PackId, cancel: &CancellationToken) -> Option<PackProblem> {
        let pack = self.0.files.pack(id);
        let before = pack.download_bytes() - self.0.files.missing_bytes(pack);
        let told = AtomicU64::new(0);
        let progress = |n: u64| {
            if let Some(job) = lock(&self.0.job).as_mut() {
                job.done = before + n;
            }
            // About 300 messages for the whole download.
            let step = n / 2_500_000;
            if told.swap(step, Ordering::Relaxed) != step {
                self.tell_pack(id);
            }
        };
        match self
            .0
            .files
            .download(&self.0.http, pack, cancel, progress)
            .await
        {
            Ok(()) => {}
            Err(DownloadProblem::Cancelled) => return None,
            Err(DownloadProblem::NoNetwork) => return Some(PackProblem::NoNetwork),
            Err(DownloadProblem::NotAvailable) => return Some(PackProblem::NotAvailable),
            Err(DownloadProblem::WrongFile) => return Some(PackProblem::WrongFile),
            Err(DownloadProblem::NotSaved) => return Some(PackProblem::NotSaved),
        }
        if let Some(job) = lock(&self.0.job).as_mut() {
            job.checking = true;
        }
        self.tell_pack(id);
        let works = match id {
            PackId::Hearing => self.hears_the_trial(cancel).await,
            PackId::Speaking => self.0.speaker.trial(cancel).await,
        };
        (!works && !cancel.is_cancelled()).then_some(PackProblem::DoesNotWork)
    }

    async fn hears_the_trial(&self, cancel: &CancellationToken) -> bool {
        let trial = TRIAL
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
            .collect();
        self.transcribe(trial, cancel).await.is_ok_and(|text| {
            let text = text.unwrap_or_default().to_lowercase();
            TRIAL_WORDS.iter().all(|w| text.contains(w))
        })
    }

    /// End the download that is running, if any.
    pub fn cancel_install(&self) {
        if let Some(job) = &*lock(&self.0.job) {
            job.cancel.cancel();
        }
    }

    /// Delete a pack's files. Ends listening or speaking first.
    pub async fn remove(&self, id: PackId) -> std::io::Result<()> {
        self.cancel_install();
        if id == PackId::Hearing {
            self.cancel(None);
        }
        // A file being put in place right now must not come after the deletion.
        for _ in 0..100 {
            if lock(&self.0.job).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // A file cannot be deleted while a worker has it open.
        match id {
            PackId::Hearing => drop(self.0.ears.lock().await.take()),
            PackId::Speaking => self.0.speaker.unload().await,
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let removed = self.0.files.remove(id).await;
        lock(&self.0.problems).remove(&id);
        self.tell_pack(id);
        removed
    }

    // ---- listening ------------------------------------------------------------------------

    /// Whether the owner can see the window. The microphone is never open without
    /// it: it closes now, and does not open before the window is back.
    pub fn set_in_sight(&self, in_sight: bool) {
        self.0.out_of_sight.store(!in_sight, Ordering::SeqCst);
        if !in_sight {
            self.close_microphone();
        }
    }

    /// Close the microphone. What was already ended and is being written down stays.
    pub fn close_microphone(&self) {
        if let Some(h) = lock(&self.0.hands_free).take() {
            h.cancel.cancel();
        }
        if let Some(l) = lock(&self.0.listening).take() {
            l.cancel.cancel();
        }
    }

    /// Whether the microphone may open now; asked again once it has.
    fn may_listen(&self, halt: &CancellationToken) -> bool {
        !halt.is_cancelled() && !self.0.out_of_sight.load(Ordering::SeqCst)
    }

    /// Close the microphone of `id` when Windows is locked. Ends with it.
    fn watch_the_lock(&self, id: ListenId) {
        let me = self.clone();
        tokio::spawn(async move {
            while me.is_open(id) {
                if me.0.microphone.is_locked_away() {
                    tracing::info!("Windows is locked; the microphone is closed");
                    me.cancel(Some(id));
                    return;
                }
                tokio::time::sleep(LOCK_LOOK).await;
            }
        });
    }

    fn is_open(&self, id: ListenId) -> bool {
        lock(&self.0.listening).as_ref().is_some_and(|l| l.id == id)
            || lock(&self.0.hands_free)
                .as_ref()
                .is_some_and(|h| h.id == id)
    }

    /// Open the microphone. Only on the owner's own press.
    pub async fn listen(&self) -> Result<ListenId, VoiceProblem> {
        let halt = lock(&self.0.halt).clone();
        if !self.may_listen(&halt) {
            return Err(VoiceProblem::Stopped);
        }
        if !self.0.files.ready(self.0.files.pack(PackId::Hearing)) {
            return Err(VoiceProblem::NotInstalled);
        }
        let _one = self.0.opening.lock().await;
        if lock(&self.0.listening).is_some() || lock(&self.0.hands_free).is_some() {
            return Err(VoiceProblem::AlreadyListening);
        }
        // The microphone would hear the voice.
        self.0.speaker.stop(None);
        // Loads while the owner speaks, so the text comes sooner.
        self.warm_up();
        let microphone = self.0.microphone.clone();
        let open = tokio::task::spawn_blocking(move || microphone.open())
            .await
            .map_err(|_| VoiceProblem::EngineFailed)??;
        let id = ListenId(self.0.next.fetch_add(1, Ordering::Relaxed));
        let (let_go, released) = oneshot::channel();
        let cancel = halt.child_token();
        // Held while deciding, so a stop comes either before this or finds the recording.
        let mut listening = lock(&self.0.listening);
        if !self.may_listen(&halt) {
            return Err(VoiceProblem::Stopped);
        }
        let recording = tokio::spawn(record(
            open,
            id,
            released,
            cancel.clone(),
            self.0.events.clone(),
        ));
        *listening = Some(Listening {
            id,
            let_go: Some(let_go),
            cancel,
            recording,
        });
        // Something may have begun to be read out while the microphone was opening.
        self.0.speaker.stop(None);
        drop(listening);
        self.watch_the_lock(id);
        Ok(id)
    }

    /// The owner let go: close the microphone and write down what was said.
    pub async fn finish(&self, id: ListenId) -> Result<Listened, VoiceProblem> {
        let (listened, _, _writing) = self.finish_with_sound(id).await?;
        Ok(listened)
    }

    /// The same, and the sound at [`RATE`], for a voice message. It can be taken
    /// back with [`Self::cancel`] until the [`Writing`] is dropped.
    pub async fn finish_with_sound(
        &self,
        id: ListenId,
    ) -> Result<(Listened, Vec<f32>, Writing), VoiceProblem> {
        let halt = lock(&self.0.halt).clone();
        let (mut current, writing) = {
            let mut listening = lock(&self.0.listening);
            if listening.as_ref().is_none_or(|l| l.id != id) {
                return Err(VoiceProblem::NotListening);
            }
            let current = listening.take().ok_or(VoiceProblem::NotListening)?;
            // Still under the lock, so a cancel finds it in one place or the other.
            let cancel = current.cancel.clone();
            lock(&self.0.writing).push((id, cancel.clone()));
            let service = self.clone();
            let writing = Writing {
                service,
                id,
                cancel,
            };
            (current, writing)
        };
        if let Some(let_go) = current.let_go.take() {
            let _ = let_go.send(());
        }
        let recording = current
            .recording
            .await
            .map_err(|_| VoiceProblem::EngineFailed)?;
        if recording.ended == Some(EndReason::Stopped) || halt.is_cancelled() {
            return Err(VoiceProblem::Stopped);
        }
        let seconds = recording.sound.len() as f32 / RATE as f32;
        if recording.sound.is_empty() && recording.ended == Some(EndReason::MicrophoneLost) {
            return Err(VoiceProblem::MicrophoneLost);
        }
        let text = self.transcribe(recording.sound.clone(), &halt).await?;
        if writing.is_cancelled() {
            return Err(VoiceProblem::Stopped);
        }
        let heard = text.map_or(Heard::Nothing, |text| Heard::Text { text });
        Ok((Listened { heard, seconds }, recording.sound, writing))
    }

    /// Close the microphone and forget the sound, also when it is already being
    /// written down. `None`: whatever there is.
    pub fn cancel(&self, id: Option<ListenId>) {
        {
            let mut hands_free = lock(&self.0.hands_free);
            if hands_free
                .as_ref()
                .is_some_and(|h| id.is_none_or(|id| h.id == id))
                && let Some(h) = hands_free.take()
            {
                h.cancel.cancel();
            }
        }
        let mut listening = lock(&self.0.listening);
        if listening
            .as_ref()
            .is_some_and(|l| id.is_none_or(|id| l.id == id))
            && let Some(l) = listening.take()
        {
            l.cancel.cancel();
        }
        for (writing, cancel) in &*lock(&self.0.writing) {
            if id.is_none_or(|id| *writing == id) {
                cancel.cancel();
            }
        }
    }

    // ---- speaking -------------------------------------------------------------------------

    /// The voices of Windows on this computer.
    pub async fn windows_voices(&self) -> Vec<WindowsVoice> {
        self.0.speaker.windows_voices().await
    }

    /// Begin to read something out; whatever was being said ends. Never while listening.
    pub fn speak(&self, with: SpeakWith) -> Result<SpeakId, VoiceProblem> {
        // Held until it is known to the speaker, so that `listen` can end it.
        let listening = lock(&self.0.listening);
        if listening.is_some() {
            return Err(VoiceProblem::AlreadyListening);
        }
        Ok(self.0.speaker.start(with))
    }

    /// The next sentences. `false`: this is no longer being read out.
    pub fn speak_more(&self, id: SpeakId, text: &str) -> bool {
        self.0.speaker.add(id, text)
    }

    /// There is no more text; what is there is still said.
    pub fn speak_end(&self, id: SpeakId) {
        self.0.speaker.end(id);
    }

    /// Play a recording. It is followed and stopped like something read out.
    /// Not hands-free, where the microphone would take it for the owner.
    pub fn play(&self, sound: Sound) -> Result<SpeakId, VoiceProblem> {
        let listening = lock(&self.0.listening);
        if listening.is_some() || lock(&self.0.hands_free).is_some() {
            return Err(VoiceProblem::AlreadyListening);
        }
        Ok(self.0.speaker.play(sound))
    }

    /// A new speed for what is being read out, from the next sentence on.
    pub fn set_speed(&self, speed: f32) {
        self.0.speaker.set_speed(speed);
    }

    /// Silence, at once. `None`: whatever is being said.
    pub fn hush(&self, id: Option<SpeakId>) {
        self.0.speaker.stop(id);
    }

    /// End everything at once: microphone, writing down, speaking, downloads. Never waits.
    pub fn stop_all(&self) {
        self.0.speaker.halt();
        std::mem::take(&mut *lock(&self.0.halt)).cancel();
        // The recording ends itself and says so; nobody will ask for it.
        lock(&self.0.listening).take();
        lock(&self.0.hands_free).take();
        // Busy models are dropped by whoever uses them.
        if let Ok(mut ears) = self.0.ears.try_lock() {
            ears.take();
        }
    }

    // ---- the models -----------------------------------------------------------------------

    fn warm_up(&self) {
        let me = self.clone();
        let halt = lock(&self.0.halt).clone();
        tokio::spawn(async move {
            let mut ears = me.0.ears.lock().await;
            if let Err(e) = me.loaded(&mut ears, &halt).await {
                tracing::warn!(error = ?e, "the speech models could not be loaded ahead of time");
            }
        });
    }

    async fn loaded<'a>(
        &self,
        ears: &'a mut Option<Box<dyn Ears>>,
        halt: &CancellationToken,
    ) -> Result<&'a mut Box<dyn Ears>, VoiceProblem> {
        if ears.is_none() {
            let opened = tokio::select! {
                biased;
                () = halt.cancelled() => return Err(VoiceProblem::Stopped),
                opened = self.0.open_ears.open(self.0.files.root().to_path_buf()) => opened,
            };
            *ears = Some(opened.map_err(failed)?);
            self.unload_when_idle();
        }
        ears.as_mut().ok_or(VoiceProblem::EngineFailed)
    }

    async fn transcribe(
        &self,
        sound: Vec<f32>,
        halt: &CancellationToken,
    ) -> Result<Option<String>, VoiceProblem> {
        let result = self.with_ears(halt, |ears| ears.transcribe(sound)).await;
        self.unload_when_idle();
        result
    }

    async fn with_ears<T>(
        &self,
        halt: &CancellationToken,
        work: impl FnOnce(&mut Box<dyn Ears>) -> BoxFuture<'_, Result<T, String>>,
    ) -> Result<T, VoiceProblem> {
        let mut ears = tokio::select! {
            biased;
            () = halt.cancelled() => return Err(VoiceProblem::Stopped),
            ears = self.0.ears.lock() => ears,
        };
        let result = tokio::select! {
            biased;
            () = halt.cancelled() => Err(VoiceProblem::Stopped),
            result = async { work(self.loaded(&mut ears, halt).await?).await.map_err(failed) } => result,
        };
        if result.is_err() {
            // It may be in the middle of something: the next one starts afresh.
            ears.take();
        }
        result
    }

    fn unload_when_idle(&self) {
        let use_no = self.0.uses.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            tokio::time::sleep(KEEP_LOADED).await;
            if let Some(inner) = inner.upgrade()
                && inner.uses.load(Ordering::Relaxed) == use_no
            {
                inner.ears.lock().await.take();
            }
        });
    }
}

/// Keep what the microphone hears, in memory, until one of the ends.
async fn record(
    open: OpenMicrophone,
    id: ListenId,
    released: oneshot::Receiver<()>,
    cancel: CancellationToken,
    events: broadcast::Sender<VoiceEvent>,
) -> Recording {
    let OpenMicrophone {
        rate,
        sound: mut heard,
        device,
    } = open;
    let mut resampler = Resampler::new(rate, RATE);
    let mut sound: Vec<f32> = Vec::new();
    let mut metered = 0;
    let let_go = async {
        // An error means the screen's side is gone without letting go: `cancel` follows.
        if released.await.is_err() {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(AFTER_LETTING_GO).await;
    };
    let limit = tokio::time::sleep(LONGEST_RECORDING);
    tokio::pin!(let_go, limit);
    let ended = loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => break Some(EndReason::Stopped),
            () = &mut let_go => break None,
            () = &mut limit => break Some(EndReason::TooLong),
            piece = heard.recv() => {
                let Some(piece) = piece else { break Some(EndReason::MicrophoneLost) };
                sound.extend(resampler.push(&piece));
                if sound.len() - metered >= METER_EVERY {
                    let _ = events.send(VoiceEvent::Level { id, level: level(&sound[metered..]) });
                    metered = sound.len();
                }
            }
        }
    };
    // Closed before anything else happens with the sound.
    drop(device);
    if ended == Some(EndReason::Stopped) {
        sound = Vec::new();
    } else {
        sound.extend(resampler.finish());
    }
    if let Some(reason) = ended {
        let _ = events.send(VoiceEvent::Ended { id, reason });
    }
    Recording { sound, ended }
}
