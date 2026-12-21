//! The one object the app uses for voice.

use crate::VoiceProblem;
use crate::audio::{Microphone, OpenMicrophone, RATE, Resampler, SystemMicrophone, level};
use crate::packs::{PackId, Source};
use crate::store::{DownloadProblem, Packs, VoiceFiles};
use crate::worker::{Ears, OpenEars, WorkerEars};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// The microphone closes by itself after this long, whatever the screen does.
pub const LONGEST_RECORDING: Duration = Duration::from_secs(5 * 60);
/// People let go of the button before their last word has ended.
const AFTER_LETTING_GO: Duration = Duration::from_millis(250);
/// The models' memory is given back after this long without speech.
const KEEP_LOADED: Duration = Duration::from_secs(5 * 60);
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
}

/// Told to the screens. Never contains what was said.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceEvent {
    /// How loud it is right now, 0 to 1.
    Level { id: ListenId, level: f32 },
    /// The microphone closed without being asked to by the screen.
    Ended { id: ListenId, reason: EndReason },
    /// A download moved on, ended or was deleted.
    Pack { status: PackStatus },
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
    /// It is downloaded, but wrote down something else than was said.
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
    opening: tokio::sync::Mutex<()>,
    job: Mutex<Option<Job>>,
    problem: Mutex<Option<PackProblem>>,
    /// Cancelled and replaced by every stop.
    halt: Mutex<CancellationToken>,
    events: broadcast::Sender<VoiceEvent>,
}

/// What the service is made of. Tests bring their own parts.
pub struct Setup {
    pub folder: PathBuf,
    pub microphone: Arc<dyn Microphone>,
    pub ears: Arc<dyn OpenEars>,
    pub packs: Packs,
    pub http: reqwest::Client,
}

#[derive(Clone)]
pub struct VoiceService(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl VoiceService {
    /// `folder` is where the downloads go. Opens nothing and starts nothing.
    pub fn new(folder: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        Self::with(Setup {
            folder,
            microphone: Arc::new(SystemMicrophone),
            ears: Arc::new(WorkerEars {
                program: std::env::current_exe().unwrap_or_default(),
            }),
            packs: PackId::pack,
            http,
        })
    }

    pub fn with(setup: Setup) -> Self {
        let Setup {
            folder,
            microphone,
            ears,
            packs,
            http,
        } = setup;
        Self(Arc::new(Inner {
            files: VoiceFiles::new(folder, packs),
            http,
            microphone,
            open_ears: ears,
            ears: tokio::sync::Mutex::new(None),
            uses: AtomicU64::new(0),
            next: AtomicU64::new(1),
            listening: Mutex::default(),
            opening: tokio::sync::Mutex::default(),
            job: Mutex::default(),
            problem: Mutex::default(),
            halt: Mutex::default(),
            events: broadcast::channel(256).0,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VoiceEvent> {
        self.0.events.subscribe()
    }

    pub fn status(&self) -> VoiceStatus {
        VoiceStatus {
            packs: PackId::ALL.iter().map(|id| self.pack(*id)).collect(),
            listening: lock(&self.0.listening).as_ref().map(|l| l.id),
        }
    }

    fn pack(&self, id: PackId) -> PackStatus {
        let pack = self.0.files.pack(id);
        let missing_bytes = self.0.files.missing_bytes(pack);
        let state = match &*lock(&self.0.job) {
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
            problem: *lock(&self.0.problem),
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
                done,
                checking: false,
                cancel: cancel.clone(),
            });
            cancel
        };
        *lock(&self.0.problem) = None;
        self.tell_pack(id);
        let me = self.clone();
        Some(tokio::spawn(async move {
            let problem = me.run_install(id, &cancel).await;
            *lock(&me.0.problem) = problem;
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
        let trial = TRIAL
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
            .collect();
        let works = self.transcribe(trial, cancel).await.is_ok_and(|text| {
            let text = text.unwrap_or_default().to_lowercase();
            TRIAL_WORDS.iter().all(|w| text.contains(w))
        });
        (!works && !cancel.is_cancelled()).then_some(PackProblem::DoesNotWork)
    }

    pub fn cancel_install(&self) {
        if let Some(job) = &*lock(&self.0.job) {
            job.cancel.cancel();
        }
    }

    /// Delete a pack's files. Ends listening first.
    pub async fn remove(&self, id: PackId) -> std::io::Result<()> {
        self.cancel_install();
        self.cancel(None);
        // A file being put in place right now must not come after the deletion.
        for _ in 0..100 {
            if lock(&self.0.job).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The library cannot be deleted while a worker has it open.
        if let Some(ears) = self.0.ears.lock().await.take() {
            drop(ears);
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let removed = self.0.files.remove(id).await;
        *lock(&self.0.problem) = None;
        self.tell_pack(id);
        removed
    }

    // ---- listening ------------------------------------------------------------------------

    /// Open the microphone. Only on the owner's own press.
    pub async fn listen(&self) -> Result<ListenId, VoiceProblem> {
        if !self.0.files.ready(self.0.files.pack(PackId::Hearing)) {
            return Err(VoiceProblem::NotInstalled);
        }
        let halt = lock(&self.0.halt).clone();
        let _one = self.0.opening.lock().await;
        if lock(&self.0.listening).is_some() {
            return Err(VoiceProblem::AlreadyListening);
        }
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
        if halt.is_cancelled() {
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
        Ok(id)
    }

    /// The owner let go: close the microphone and write down what was said.
    pub async fn finish(&self, id: ListenId) -> Result<Listened, VoiceProblem> {
        let halt = lock(&self.0.halt).clone();
        let mut current = {
            let mut listening = lock(&self.0.listening);
            if listening.as_ref().is_none_or(|l| l.id != id) {
                return Err(VoiceProblem::NotListening);
            }
            listening.take().ok_or(VoiceProblem::NotListening)?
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
        let text = self.transcribe(recording.sound, &halt).await?;
        Ok(Listened {
            heard: text.map_or(Heard::Nothing, |text| Heard::Text { text }),
            seconds,
        })
    }

    /// Close the microphone and forget the sound. `None`: whatever is open.
    pub fn cancel(&self, id: Option<ListenId>) {
        let mut listening = lock(&self.0.listening);
        if listening
            .as_ref()
            .is_some_and(|l| id.is_none_or(|id| l.id == id))
            && let Some(l) = listening.take()
        {
            l.cancel.cancel();
        }
    }

    /// End everything at once: microphone, writing down, downloads. Never waits.
    pub fn stop_all(&self) {
        std::mem::take(&mut *lock(&self.0.halt)).cancel();
        // The recording ends itself and says so; nobody will ask for it.
        lock(&self.0.listening).take();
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
        let mut ears = tokio::select! {
            biased;
            () = halt.cancelled() => return Err(VoiceProblem::Stopped),
            ears = self.0.ears.lock() => ears,
        };
        let result = tokio::select! {
            biased;
            () = halt.cancelled() => Err(VoiceProblem::Stopped),
            result = async { self.loaded(&mut ears, halt).await?.transcribe(sound).await.map_err(failed) } => result,
        };
        if result.is_err() {
            // It may be in the middle of something: the next one starts afresh.
            ears.take();
        }
        self.unload_when_idle();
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

fn failed(e: String) -> VoiceProblem {
    tracing::warn!(error = %e, "the speech program did not work");
    VoiceProblem::EngineFailed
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
