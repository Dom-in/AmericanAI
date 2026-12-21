//! The loudspeaker (WASAPI shared mode, the device chosen in Windows). Open
//! only while something is being said.

use crate::VoiceProblem;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Taken off the loudness while somebody may be speaking.
const LOW: f32 = 0.7;
/// Per sample; about 20 ms from one to the other.
const FADE: f32 = 0.001;

/// Sound that waits for its turn. The device takes from the front.
#[derive(Default)]
pub struct Queue(Mutex<Waiting>);

#[derive(Default)]
struct Waiting {
    samples: VecDeque<f32>,
    /// Softer, while somebody may be speaking.
    low: bool,
    /// Moves towards what `low` asks for, so that it does not click.
    down: f32,
    /// The device went away.
    lost: bool,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, samples: &[f32]) {
        self.lock().samples.extend(samples);
    }

    /// Samples that nobody has heard yet.
    pub fn waiting(&self) -> usize {
        self.lock().samples.len()
    }

    pub fn lower(&self, low: bool) {
        self.lock().low = low;
    }

    pub fn is_lost(&self) -> bool {
        self.lock().lost
    }

    pub fn lose(&self) {
        self.lock().lost = true;
    }

    /// Fill `out` with what comes next, and silence after that.
    pub fn take(&self, out: &mut [f32]) {
        let mut waiting = self.lock();
        let wanted = if waiting.low { LOW } else { 0.0 };
        for sample in out {
            waiting.down += (wanted - waiting.down).clamp(-FADE, FADE);
            let next = waiting.samples.pop_front().unwrap_or(0.0);
            *sample = next * (1.0 - waiting.down);
        }
    }
}

/// An open loudspeaker. Dropping it makes silence at once.
pub struct OpenLoudspeaker {
    pub rate: u32,
    /// Between giving a sample to the device and hearing it.
    pub delay: Duration,
    pub queue: Arc<Queue>,
    /// Closes the device when dropped.
    pub device: Box<dyn Send + Sync>,
}

/// Where sound goes. Tests collect it instead.
pub trait Loudspeaker: Send + Sync {
    fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem>;
}

pub struct SystemLoudspeaker;

#[cfg(windows)]
mod windows {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{ErrorKind, Sample, SampleFormat, SizedSample};
    use std::sync::mpsc;

    /// A device that has not answered by now will not.
    const OPEN_WITHIN: Duration = Duration::from_secs(5);

    /// Tells the thread that owns the device to close it.
    struct Close(#[allow(dead_code)] mpsc::Sender<()>);

    impl Loudspeaker for SystemLoudspeaker {
        fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem> {
            let queue = Arc::new(Queue::default());
            let (opened, answer) = mpsc::sync_channel(1);
            let (close, closed) = mpsc::channel::<()>();
            let source = queue.clone();
            std::thread::Builder::new()
                .name("loudspeaker".into())
                .spawn(move || match start(source) {
                    Ok((stream, rate)) => {
                        if opened.send(Ok(rate)).is_ok() {
                            // Ends when `Close` is dropped.
                            let _ = closed.recv();
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "the loudspeaker could not be opened");
                        let _ = opened.send(Err(VoiceProblem::NoLoudspeaker));
                    }
                })
                .map_err(|_| VoiceProblem::EngineFailed)?;
            let rate = answer
                .recv_timeout(OPEN_WITHIN)
                .map_err(|_| VoiceProblem::NoLoudspeaker)??;
            Ok(OpenLoudspeaker {
                rate,
                delay: Duration::from_millis(150),
                queue,
                device: Box::new(Mutex::new(Close(close))),
            })
        }
    }

    fn start(queue: Arc<Queue>) -> Result<(cpal::Stream, u32), cpal::Error> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| cpal::Error::from(ErrorKind::DeviceNotAvailable))?;
        let config = device.default_output_config()?;
        let rate = config.sample_rate();
        let stream = match config.sample_format() {
            SampleFormat::F32 => play::<f32>(&device, &config, queue),
            SampleFormat::I16 => play::<i16>(&device, &config, queue),
            SampleFormat::I32 => play::<i32>(&device, &config, queue),
            _ => Err(ErrorKind::UnsupportedConfig.into()),
        }?;
        stream.play()?;
        Ok((stream, rate))
    }

    fn play<T: SizedSample + cpal::FromSample<f32> + Send + 'static>(
        device: &cpal::Device,
        config: &cpal::SupportedStreamConfig,
        queue: Arc<Queue>,
    ) -> Result<cpal::Stream, cpal::Error> {
        let channels = usize::from(config.channels()).max(1);
        let lost = queue.clone();
        let mut mono = Vec::new();
        device.build_output_stream(
            config.config(),
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                mono.resize(out.len() / channels, 0.0);
                queue.take(&mut mono);
                for (frame, sample) in out.chunks_mut(channels).zip(&mono) {
                    frame.fill(T::from_sample(*sample));
                }
            },
            move |e| match e.kind() {
                // The stream goes on.
                ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied | ErrorKind::Xrun => {}
                _ => {
                    tracing::warn!(error = %e, "the loudspeaker stopped");
                    lost.lose();
                }
            },
            Some(OPEN_WITHIN),
        )
    }
}

#[cfg(not(windows))]
impl Loudspeaker for SystemLoudspeaker {
    fn open(&self) -> Result<OpenLoudspeaker, VoiceProblem> {
        Err(VoiceProblem::NoLoudspeaker)
    }
}
