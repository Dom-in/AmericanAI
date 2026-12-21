//! Hands-free talking: the microphone stays open until the owner ends it,
//! every turn becomes text, and speaking interrupts the voice.

use super::{EndReason, ListenId, VoiceEvent, VoiceService};
use crate::audio::{OpenMicrophone, RATE, Resampler, level};
use crate::packs::PackId;
use crate::turns::{STEP, Turn, Turns};
use crate::{VoiceProblem, lock};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Without a word for this long the microphone closes by itself.
pub const LONGEST_QUIET: Duration = Duration::from_secs(3 * 60);
/// Over the voice, this much speech before looking whether it is the owner.
const LOOK_FIRST: usize = RATE as usize * 7 / 10;
const LOOK_AGAIN: usize = RATE as usize * 3 / 2;
/// Enough to tell the owner from the app's own voice.
const LOOK_AT: usize = RATE as usize * 5 / 2;
/// Left of a turn that was only the voice so far: the owner may have just begun.
const KEPT: usize = RATE as usize;
const METER_EVERY: usize = RATE as usize / 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    /// For the owner to speak.
    Waiting,
    Speaking,
    /// The turn is over and is being written down.
    Writing,
}

pub(super) struct HandsFree {
    pub id: ListenId,
    pub cancel: CancellationToken,
    said: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>>,
}

impl VoiceService {
    /// Open the microphone until [`VoiceService::cancel`], a stop, or a long
    /// quiet. Only on the owner's own press.
    pub async fn hands_free(&self) -> Result<ListenId, VoiceProblem> {
        if !self.0.files.ready(self.0.files.pack(PackId::Hearing)) {
            return Err(VoiceProblem::NotInstalled);
        }
        let halt = lock(&self.0.halt).clone();
        let _one = self.0.opening.lock().await;
        if lock(&self.0.listening).is_some() || lock(&self.0.hands_free).is_some() {
            return Err(VoiceProblem::AlreadyListening);
        }
        self.warm_up();
        let microphone = self.0.microphone.clone();
        let open = tokio::task::spawn_blocking(move || microphone.open())
            .await
            .map_err(|_| VoiceProblem::EngineFailed)??;
        let id = ListenId(self.0.next.fetch_add(1, Ordering::Relaxed));
        let cancel = halt.child_token();
        let (out, said) = mpsc::unbounded_channel();
        // Held while deciding, so a stop comes either before this or finds it.
        let mut hands_free = lock(&self.0.hands_free);
        if halt.is_cancelled() {
            return Err(VoiceProblem::Stopped);
        }
        *hands_free = Some(HandsFree {
            id,
            cancel: cancel.clone(),
            said: Arc::new(tokio::sync::Mutex::new(said)),
        });
        let me = self.clone();
        tokio::spawn(async move {
            let reason = me.converse(id, open, &cancel, &halt, &out).await;
            {
                let mut hands_free = lock(&me.0.hands_free);
                if hands_free.as_ref().is_some_and(|h| h.id == id) {
                    hands_free.take();
                }
            }
            me.0.speaker.lower(false);
            me.unload_when_idle();
            let _ = me.0.events.send(VoiceEvent::Ended { id, reason });
        });
        Ok(id)
    }

    /// Wait for the owner's next turn. Ends with [`VoiceProblem::NotListening`].
    pub async fn next_turn(&self, id: ListenId) -> Result<String, VoiceProblem> {
        let said = lock(&self.0.hands_free)
            .as_ref()
            .filter(|h| h.id == id)
            .map(|h| h.said.clone())
            .ok_or(VoiceProblem::NotListening)?;
        let mut said = said.lock().await;
        said.recv().await.ok_or(VoiceProblem::NotListening)
    }

    async fn converse(
        &self,
        id: ListenId,
        open: OpenMicrophone,
        cancel: &CancellationToken,
        halt: &CancellationToken,
        out: &mpsc::UnboundedSender<String>,
    ) -> EndReason {
        let OpenMicrophone {
            rate,
            sound: mut heard,
            device,
        } = open;
        // Closes at once when this is ended, even if something is being written down,
        // and with this function however it ends.
        let _close = cancel.clone().drop_guard();
        let ended = cancel.clone();
        tokio::spawn(async move {
            ended.cancelled().await;
            drop(device);
        });
        let tell = |state| {
            let _ = self.0.events.send(VoiceEvent::Turn { id, state });
        };
        let speaker = &self.0.speaker;
        let mut resampler = Resampler::new(rate, RATE);
        let mut waiting: Vec<f32> = Vec::new();
        let mut turns = Turns::default();
        let mut began = Instant::now();
        let mut last_word = tokio::time::Instant::now();
        // The length of the turn at which to look again who is speaking.
        let mut look_at = 0;
        let mut metered = 0;
        loop {
            let piece = tokio::select! {
                biased;
                () = cancel.cancelled() => return EndReason::Stopped,
                () = tokio::time::sleep_until(last_word + LONGEST_QUIET) => return EndReason::Quiet,
                piece = heard.recv() => piece,
            };
            let Some(piece) = piece else {
                return EndReason::MicrophoneLost;
            };
            waiting.extend(resampler.push(&piece));
            // Catch up after writing something down.
            while let Ok(piece) = heard.try_recv() {
                waiting.extend(resampler.push(&piece));
            }
            metered += piece.len();
            let steps: Vec<f32> = waiting.drain(..waiting.len() / STEP * STEP).collect();
            if steps.is_empty() {
                continue;
            }
            if metered * RATE as usize >= METER_EVERY * rate as usize {
                metered = 0;
                let level = level(&steps[steps.len().saturating_sub(METER_EVERY)..]);
                let _ = self.0.events.send(VoiceEvent::Level { id, level });
            }
            let likely = match self.watch(steps.clone(), halt).await {
                Ok(likely) => likely,
                Err(VoiceProblem::Stopped) => return EndReason::Stopped,
                Err(_) => return EndReason::Failed,
            };
            for (at, (step, likely)) in steps.chunks(STEP).zip(likely).enumerate() {
                match turns.push(step, likely) {
                    None => {}
                    Some(Turn::Began) => {
                        // The sound may have waited while something was written down.
                        let ago = Duration::from_secs_f32(
                            (steps.len() - at * STEP) as f32 / RATE as f32 + 0.2,
                        );
                        began = Instant::now().checked_sub(ago).unwrap_or(began);
                        look_at = turns.length() + LOOK_FIRST;
                        // Softer at once; silent when it is really the owner.
                        speaker.lower(true);
                        tell(TurnState::Speaking);
                    }
                    Some(Turn::Ended(sound)) => {
                        tell(TurnState::Writing);
                        match self.owner_said(sound, began, halt).await {
                            _ if cancel.is_cancelled() => return EndReason::Stopped,
                            Ok(Some(text)) => {
                                speaker.stop(None);
                                last_word = tokio::time::Instant::now();
                                let _ = out.send(text);
                            }
                            Ok(None) => {}
                            Err(VoiceProblem::Stopped) => return EndReason::Stopped,
                            Err(_) => return EndReason::Failed,
                        }
                        speaker.lower(false);
                        tell(TurnState::Waiting);
                    }
                }
            }
            if speaker.current().is_some() {
                last_word = tokio::time::Instant::now();
                if turns.is_speaking() && turns.length() >= look_at {
                    match self.owner_said(turns.latest(LOOK_AT), began, halt).await {
                        _ if cancel.is_cancelled() => return EndReason::Stopped,
                        Ok(Some(_)) => speaker.stop(None),
                        Ok(None) => {
                            // Only the voice: it goes on, and its words are not
                            // put before what the owner may still say.
                            speaker.lower(false);
                            turns.keep_latest(KEPT);
                            began = Instant::now()
                                .checked_sub(Duration::from_secs(1))
                                .unwrap_or(began);
                        }
                        Err(VoiceProblem::Stopped) => return EndReason::Stopped,
                        Err(_) => return EndReason::Failed,
                    }
                    look_at = turns.length() + LOOK_AGAIN;
                }
            }
        }
    }

    /// The words, unless there are none or they are the app's own voice.
    async fn owner_said(
        &self,
        sound: Vec<f32>,
        began: Instant,
        halt: &CancellationToken,
    ) -> Result<Option<String>, VoiceProblem> {
        let until = Instant::now();
        let text = self.transcribe(sound, halt).await?;
        Ok(text.filter(|text| !self.0.speaker.is_echo(text, began, until)))
    }

    async fn watch(
        &self,
        sound: Vec<f32>,
        halt: &CancellationToken,
    ) -> Result<Vec<f32>, VoiceProblem> {
        // Keeps the models loaded.
        self.0.uses.fetch_add(1, Ordering::Relaxed);
        self.with_ears(halt, async |ears| ears.watch(sound).await)
            .await
    }
}
