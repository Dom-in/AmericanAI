//! Reading text out. It comes in pieces while an answer is still being
//! written; the first piece is heard while the next ones are being made.

use crate::audio::{Loudspeaker, OpenLoudspeaker, Queue, Resampler};
use crate::mouth::{Choice, Family, Line, Mouth, OpenMouth, Sound, WindowsVoice};
use crate::packs::PackId;
use crate::service::VoiceEvent;
use crate::spoken::{self, Lang};
use crate::store::VoiceFiles;
use crate::turns::Said;
use crate::{VoiceProblem, language, lock};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

/// The models' memory is given back after this long without speech.
const KEEP_LOADED: Duration = Duration::from_secs(5 * 60);
/// Sound made ahead of the voice. More would be work for nothing when it is stopped.
const AHEAD: Duration = Duration::from_secs(8);
/// The voice can still be heard for this long after its end: in the devices'
/// buffers, on the way to wireless loudspeakers, and in the room.
const TAIL: Duration = Duration::from_millis(700);
const PAUSE: Duration = Duration::from_millis(220);
/// The first sound comes sooner when there is less to say in it.
const FIRST_PART: usize = 90;
const PART: usize = 300;
/// One piece from the screen. A whole answer comes in many.
const LONGEST_PIECE: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpeakId(u64);

/// Told to the screens. Never contains the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SpeakState {
    /// Nothing to hear yet.
    Preparing,
    Speaking,
    Ended {
        /// Why it could not go on; `None` when it was finished or stopped.
        problem: Option<VoiceProblem>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakWith {
    pub voice: Choice,
    /// 1 is the voice's own speed.
    pub speed: f32,
    /// The language the owner uses the app in, for text too short to tell.
    pub likely: String,
}

struct Current {
    id: SpeakId,
    /// Gone when the text has ended.
    pieces: Option<mpsc::UnboundedSender<String>>,
    quiet: CancellationToken,
    speed: Arc<Speed>,
}

/// Can change while something is being read out.
struct Speed(AtomicU32);
impl Speed {
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

struct Inner {
    files: VoiceFiles,
    open: Arc<dyn OpenMouth>,
    loudspeaker: Arc<dyn Loudspeaker>,
    /// The loaded voices, if any.
    mouth: tokio::sync::Mutex<Option<(Family, Box<dyn Mouth>)>>,
    windows: Mutex<Option<Vec<WindowsVoice>>>,
    current: Mutex<Option<Current>>,
    /// What the open loudspeaker plays from.
    playing: Mutex<Option<Arc<Queue>>>,
    low: AtomicBool,
    audible: Mutex<Audible>,
    said: Mutex<Said>,
    next: AtomicU64,
    uses: AtomicU64,
    halt: Mutex<CancellationToken>,
    events: broadcast::Sender<VoiceEvent>,
}

#[derive(Default)]
struct Audible {
    open: usize,
    until: Option<Instant>,
}

/// Kept with an open loudspeaker.
struct Playing(Arc<Inner>);
impl Drop for Playing {
    fn drop(&mut self) {
        let mut audible = lock(&self.0.audible);
        audible.open -= 1;
        audible.until = Some(Instant::now() + TAIL);
    }
}

#[derive(Clone)]
pub struct Speaker(Arc<Inner>);

impl Speaker {
    pub(crate) fn new(
        files: VoiceFiles,
        open: Arc<dyn OpenMouth>,
        loudspeaker: Arc<dyn Loudspeaker>,
        events: broadcast::Sender<VoiceEvent>,
    ) -> Self {
        Self(Arc::new(Inner {
            files,
            open,
            loudspeaker,
            mouth: tokio::sync::Mutex::new(None),
            windows: Mutex::default(),
            current: Mutex::default(),
            playing: Mutex::default(),
            low: AtomicBool::new(false),
            audible: Mutex::default(),
            said: Mutex::default(),
            next: AtomicU64::new(1),
            uses: AtomicU64::new(0),
            halt: Mutex::default(),
            events,
        }))
    }

    pub fn current(&self) -> Option<SpeakId> {
        lock(&self.0.current).as_ref().map(|c| c.id)
    }

    /// The voices of Windows, looked up anew: the owner may have added some.
    pub async fn windows_voices(&self) -> Vec<WindowsVoice> {
        let open = self.0.open.clone();
        let voices = tokio::task::spawn_blocking(move || open.windows_voices())
            .await
            .unwrap_or_default();
        *lock(&self.0.windows) = Some(voices.clone());
        voices
    }

    /// Begin to speak; whatever was being said ends. Text follows with [`Self::add`].
    pub fn start(&self, with: SpeakWith) -> SpeakId {
        let (pieces, text) = mpsc::unbounded_channel();
        let speed = Arc::new(Speed(AtomicU32::new(with.speed.to_bits())));
        self.begin(Some(pieces), speed.clone(), |me, id, quiet, halt| async move {
            me.run(id, with, &speed, text, &quiet, &halt).await
        })
    }

    /// Play a recording; whatever was being said ends.
    pub fn play(&self, sound: Sound) -> SpeakId {
        let speed = Arc::new(Speed(AtomicU32::new(0)));
        self.begin(None, speed, |me, id, quiet, _| async move {
            let out = me.open_loudspeaker(id, &quiet).await?;
            let mut resampler = Resampler::new(sound.rate, out.rate);
            out.queue.push(&resampler.push(&sound.samples));
            out.queue.push(&resampler.finish());
            drain(&out, Duration::ZERO, &quiet).await?;
            tokio::time::sleep(out.delay).await;
            Ok(())
        })
    }

    fn begin<F>(
        &self,
        pieces: Option<mpsc::UnboundedSender<String>>,
        speed: Arc<Speed>,
        work: impl FnOnce(Self, SpeakId, CancellationToken, CancellationToken) -> F,
    ) -> SpeakId
    where
        F: Future<Output = Result<(), VoiceProblem>> + Send + 'static,
    {
        let id = SpeakId(self.0.next.fetch_add(1, Ordering::Relaxed));
        let halt = lock(&self.0.halt).clone();
        let quiet = halt.child_token();
        let before = lock(&self.0.current).replace(Current {
            id,
            pieces,
            quiet: quiet.clone(),
            speed,
        });
        if let Some(before) = before {
            before.quiet.cancel();
            lock(&self.0.said).stopped(Instant::now());
        }
        self.tell(id, SpeakState::Preparing);
        let me = self.clone();
        let work = work(self.clone(), id, quiet.clone(), halt);
        tokio::spawn(async move {
            let problem = work.await.err();
            {
                let mut current = lock(&me.0.current);
                if current.as_ref().is_some_and(|c| c.id == id) {
                    current.take();
                }
            }
            let problem = problem.filter(|_| !quiet.is_cancelled());
            me.tell(id, SpeakState::Ended { problem });
        });
        id
    }

    /// The next sentences. `false`: this is no longer being read out.
    pub fn add(&self, id: SpeakId, text: &str) -> bool {
        let current = lock(&self.0.current);
        let Some(current) = current.as_ref().filter(|c| c.id == id) else {
            return false;
        };
        let text: String = text.chars().take(LONGEST_PIECE).collect();
        current
            .pieces
            .as_ref()
            .is_some_and(|p| p.send(text).is_ok())
    }

    /// There is no more text. The voice finishes what it has.
    pub fn end(&self, id: SpeakId) {
        if let Some(current) = lock(&self.0.current).as_mut().filter(|c| c.id == id) {
            current.pieces.take();
        }
    }

    /// From the next sentence on.
    pub fn set_speed(&self, speed: f32) {
        if let Some(current) = &*lock(&self.0.current) {
            current.speed.0.store(speed.to_bits(), Ordering::Relaxed);
        }
    }

    /// Silence, at once. `None`: whatever is being said.
    pub fn stop(&self, id: Option<SpeakId>) {
        let mut current = lock(&self.0.current);
        if current
            .as_ref()
            .is_some_and(|c| id.is_none_or(|id| id == c.id))
            && let Some(c) = current.take()
        {
            c.quiet.cancel();
            lock(&self.0.said).stopped(Instant::now());
        }
    }

    /// Whether a microphone in the room could hear the voice now.
    pub(crate) fn is_audible(&self) -> bool {
        let audible = lock(&self.0.audible);
        audible.open > 0 || audible.until.is_some_and(|until| Instant::now() < until)
    }

    /// While somebody may be speaking the voice is softer and does not begin.
    pub(crate) fn lower(&self, low: bool) {
        self.0.low.store(low, Ordering::Relaxed);
        if let Some(queue) = &*lock(&self.0.playing) {
            queue.lower(low);
        }
    }

    /// Whether these words were only the voice, heard by the microphone.
    pub(crate) fn is_echo(&self, heard: &str, from: Instant, to: Instant) -> bool {
        lock(&self.0.said).is_echo(heard, from, to)
    }

    /// Silence, and the voice's process ends too. Never waits.
    pub(crate) fn halt(&self) {
        std::mem::take(&mut *lock(&self.0.halt)).cancel();
        lock(&self.0.current).take();
        if let Ok(mut mouth) = self.0.mouth.try_lock() {
            mouth.take();
        }
    }

    pub(crate) async fn unload(&self) {
        self.halt();
        self.0.mouth.lock().await.take();
    }

    /// Say one sentence to nobody, to see that the voices work on this computer.
    pub(crate) async fn trial(&self, cancel: &CancellationToken) -> bool {
        let line = Line {
            text: "Dzień dobry, to jest próba.".into(),
            language: "pl".into(),
            voice: "F1".into(),
            speed: 1.0,
        };
        let Ok(Sound { rate, samples }) = self.make(Family::Natural, line, cancel).await else {
            return false;
        };
        let seconds = samples.len() as f32 / rate.max(1) as f32;
        let loudness = crate::audio::level(&samples);
        tracing::info!(seconds, loudness, "the natural voices were tried");
        (0.8..6.0).contains(&seconds) && loudness > 0.05
    }

    fn tell(&self, id: SpeakId, state: SpeakState) {
        let _ = self.0.events.send(VoiceEvent::Speaking { id, state });
    }

    async fn run(
        &self,
        id: SpeakId,
        with: SpeakWith,
        speed: &Speed,
        mut text: mpsc::UnboundedReceiver<String>,
        quiet: &CancellationToken,
        halt: &CancellationToken,
    ) -> Result<(), VoiceProblem> {
        let known = lock(&self.0.windows).clone();
        let windows = match known {
            Some(known) => known,
            None => self.windows_voices().await,
        };
        let natural = self.0.files.ready(self.0.files.pack(PackId::Speaking));
        let mut out: Option<OpenLoudspeaker> = None;
        let mut likely = with.likely.clone();
        loop {
            let piece = tokio::select! {
                biased;
                () = quiet.cancelled() => return Err(VoiceProblem::Stopped),
                piece = text.recv() => piece,
            };
            let Some(piece) = piece else { break };
            // A short sentence is taken for the language of those before it.
            let tag = language::detect(&piece, &likely);
            likely.clone_from(&tag);
            let words = match Lang::of(&tag) {
                Some(lang) => spoken::prepare(&piece, lang),
                None => piece,
            };
            for part in parts(&words, if out.is_none() { FIRST_PART } else { PART }) {
                let (family, voice) = with.voice.for_language(&tag, natural, &windows)?;
                let speed = speed.get();
                let line = Line {
                    text: part.into(),
                    language: tag.clone(),
                    voice,
                    speed,
                };
                // It may finish this part after the voice was stopped: starting the
                // program again would take longer. Only `halt` ends it.
                let (me, end) = (self.clone(), halt.clone());
                let made = tokio::spawn(async move { me.make(family, line, &end).await });
                let sound = tokio::select! {
                    biased;
                    () = quiet.cancelled() => return Err(VoiceProblem::Stopped),
                    sound = made => sound.map_err(|_| VoiceProblem::EngineFailed)??,
                };
                if sound.samples.is_empty() || sound.rate == 0 {
                    continue;
                }
                let out = match &mut out {
                    Some(out) => out,
                    None => out.insert(self.open_loudspeaker(id, quiet).await?),
                };
                let before = out.queue.waiting() as f32 / out.rate as f32;
                let from = Instant::now() + Duration::from_secs_f32(before);
                let long = sound.samples.len() as f32 / sound.rate as f32;
                let to = from + Duration::from_secs_f32(long) + out.delay;
                lock(&self.0.said).add(from, to, part);
                let mut resampler = Resampler::new(sound.rate, out.rate);
                out.queue.push(&resampler.push(&sound.samples));
                out.queue.push(&resampler.finish());
                let pause = PAUSE.as_secs_f32() / speed.max(0.5) * out.rate as f32;
                out.queue.push(&vec![0.0; pause as usize]);
                drain(out, AHEAD, quiet).await?;
            }
        }
        if let Some(out) = &out {
            drain(out, Duration::ZERO, quiet).await?;
            tokio::select! {
                () = quiet.cancelled() => {}
                () = tokio::time::sleep(out.delay) => {}
            }
        }
        Ok(())
    }

    async fn open_loudspeaker(
        &self,
        id: SpeakId,
        quiet: &CancellationToken,
    ) -> Result<OpenLoudspeaker, VoiceProblem> {
        // Not into the middle of what the owner is saying.
        while self.0.low.load(Ordering::Relaxed) {
            tokio::select! {
                biased;
                () = quiet.cancelled() => return Err(VoiceProblem::Stopped),
                () = tokio::time::sleep(Duration::from_millis(40)) => {}
            }
        }
        lock(&self.0.audible).open += 1;
        let playing = Playing(self.0.clone());
        let loudspeaker = self.0.loudspeaker.clone();
        let mut opened = tokio::task::spawn_blocking(move || loudspeaker.open())
            .await
            .map_err(|_| VoiceProblem::EngineFailed)??;
        opened.device = Box::new((opened.device, playing));
        if quiet.is_cancelled() {
            return Err(VoiceProblem::Stopped);
        }
        opened.queue.lower(self.0.low.load(Ordering::Relaxed));
        *lock(&self.0.playing) = Some(opened.queue.clone());
        self.tell(id, SpeakState::Speaking);
        Ok(opened)
    }

    async fn make(
        &self,
        family: Family,
        line: Line,
        halt: &CancellationToken,
    ) -> Result<Sound, VoiceProblem> {
        let mut mouth = self.0.mouth.lock().await;
        let work = async {
            if mouth.as_ref().is_none_or(|(f, _)| *f != family) {
                mouth.take();
                let folder = self.0.files.root().to_path_buf();
                *mouth = Some((family, self.0.open.open(family, folder).await?));
            }
            let (_, voice) = mouth.as_mut().ok_or(VoiceProblem::EngineFailed)?;
            voice.say(&line).await
        };
        let result = tokio::select! {
            biased;
            () = halt.cancelled() => Err(VoiceProblem::Stopped),
            result = work => result,
        };
        if result.is_err() {
            // It may be in the middle of something: the next one starts afresh.
            mouth.take();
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
                inner.mouth.lock().await.take();
            }
        });
    }
}

/// Wait until at most `left` of the sound is still to be heard.
async fn drain(
    out: &OpenLoudspeaker,
    left: Duration,
    quiet: &CancellationToken,
) -> Result<(), VoiceProblem> {
    let left = (left.as_secs_f32() * out.rate as f32) as usize;
    while out.queue.waiting() > left {
        if out.queue.is_lost() {
            return Err(VoiceProblem::NoLoudspeaker);
        }
        tokio::select! {
            biased;
            () = quiet.cancelled() => return Err(VoiceProblem::Stopped),
            () = tokio::time::sleep(Duration::from_millis(40)) => {}
        }
    }
    Ok(())
}

/// Cut into parts a voice can say in one go: after a sentence if one ends
/// in reach, else after a comma, else between words.
fn parts(text: &str, first: usize) -> Vec<&str> {
    let mut rest = text.trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let most = if out.is_empty() { first } else { PART };
        let (mut sentence, mut comma, mut space, mut hard) = (0, 0, 0, 0);
        let mut over = false;
        let mut before = ' ';
        for (count, (at, c)) in rest.char_indices().enumerate() {
            if count >= most {
                over = true;
                break;
            }
            if c.is_whitespace() {
                match before {
                    '.' | '!' | '?' | '…' | ':' => sentence = at,
                    ',' | ';' | '–' | '—' => comma = at,
                    _ => space = at,
                }
                if c == '\n' {
                    sentence = at;
                }
            }
            hard = at + c.len_utf8();
            before = c;
        }
        let end = if !over {
            rest.len()
        } else {
            [sentence, comma, space, hard]
                .into_iter()
                .find(|e| *e > 0)
                .unwrap_or(rest.len())
        };
        let (part, more) = rest.split_at(end);
        if !part.trim().is_empty() {
            out.push(part.trim());
        }
        rest = more.trim_start();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_where_one_would_breathe() {
        assert_eq!(parts("  Tak. Nie. ", 90), ["Tak. Nie."]);
        assert_eq!(
            parts("Tak, już robię. Potem.", 17),
            ["Tak, już robię.", "Potem."]
        );
        assert_eq!(parts("Tak, już robię to", 9), ["Tak,", "już robię to"]);
        assert_eq!(parts("żółć żółć żółć", 7), ["żółć", "żółć żółć"]);
        let word = "ż".repeat(PART + 5);
        assert_eq!(
            parts(&word, 10)
                .iter()
                .map(|p| p.chars().count())
                .collect::<Vec<_>>(),
            [10, 295]
        );
        assert!(parts(" \n ", 10).is_empty());
    }
}
