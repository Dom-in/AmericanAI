//! Whether somebody is speaking (Silero VAD).

use super::engine;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

/// Samples per decision at 16 kHz: 32 ms.
pub const STEP: usize = 512;
/// The model also wants the end of the step before.
const BEFORE: usize = 64;

pub struct SpeechDetector {
    session: Session,
    state: Vec<f32>,
    before: Vec<f32>,
}

impl SpeechDetector {
    pub fn load(library: &Environment, folder: &Path) -> Result<Self, String> {
        Ok(Self {
            session: engine::model(library, &folder.join("hearing/speech.onnx"), 1)?,
            state: vec![0.0; 256],
            before: vec![0.0; BEFORE],
        })
    }

    pub fn reset(&mut self) {
        self.state.fill(0.0);
        self.before.fill(0.0);
    }

    /// How likely this step holds speech, 0 to 1.
    pub fn step(&mut self, sound: &[f32]) -> Result<f32, String> {
        let mut input = Vec::with_capacity(BEFORE + STEP);
        input.extend_from_slice(&self.before);
        input.extend_from_slice(sound);
        input.resize(BEFORE + STEP, 0.0);
        self.before.copy_from_slice(&input[STEP..]);
        let run = || -> ort::Result<(f32, Vec<f32>)> {
            let outputs = self.session.run(ort::inputs![
                "input" => Tensor::from_array(([1, BEFORE + STEP], input))?,
                "state" => Tensor::from_array(([2usize, 1, 128], self.state.clone()))?,
                "sr" => Tensor::from_array(([1usize], vec![16_000_i64]))?,
            ])?;
            let speech = outputs["output"].try_extract_tensor::<f32>()?.1;
            let state = outputs["stateN"].try_extract_tensor::<f32>()?.1;
            Ok((speech.first().copied().unwrap_or(0.0), state.to_vec()))
        };
        let (speech, state) = run().map_err(|e| e.to_string())?;
        self.state = state;
        Ok(speech)
    }

    /// Whether a recording has speech in it: about a tenth of a second is enough.
    pub fn any(&mut self, sound: &[f32]) -> Result<bool, String> {
        self.reset();
        let mut run = 0;
        for step in sound.chunks(STEP) {
            run = if self.step(step)? > 0.5 { run + 1 } else { 0 };
            if run >= 3 {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
