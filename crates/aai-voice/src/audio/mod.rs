//! Sound in memory, the microphone it comes from, and the loudspeaker it goes to.

mod device;
mod player;
mod resample;

pub use device::{SystemMicrophone, privacy_allows};
pub use player::{Loudspeaker, OpenLoudspeaker, Queue, SystemLoudspeaker};
pub use resample::Resampler;

use crate::VoiceProblem;
use tokio::sync::mpsc;

/// The rate the models work with.
pub const RATE: u32 = 16_000;

/// An open microphone. Dropping it closes the microphone.
pub struct OpenMicrophone {
    pub rate: u32,
    /// Mono samples between -1 and 1. Ends when the device goes away.
    pub sound: mpsc::UnboundedReceiver<Vec<f32>>,
    /// Closes the device when dropped.
    pub device: Box<dyn Send + Sync>,
}

/// Where sound comes from. Tests play a file instead.
pub trait Microphone: Send + Sync {
    fn open(&self) -> Result<OpenMicrophone, VoiceProblem>;

    /// Windows is locked: whoever is in the room now is not the owner at work.
    fn is_locked_away(&self) -> bool {
        false
    }
}

/// Loudness for the meter on the screen, 0 to 1. Quiet speech is around 0.3.
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    // -60 dB (a quiet room) is 0, -10 dB (loud speech) is 1.
    ((10.0 * power.max(1e-10).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}
