//! Speech to text with Parakeet: sound, to features, to an encoding, to words.

use super::engine;
use super::speech::{STEP, SpeechDetector};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

const RATE: usize = crate::audio::RATE as usize;
/// Longer recordings are cut at a quiet place, to bound the memory needed.
const LONGEST: usize = 40 * RATE;
const EARLIEST_CUT: usize = 25 * RATE;
/// Shorter sound is padded with silence.
const SHORTEST: usize = RATE;
/// Words the model may write for one moment of sound before it has to move on.
const MOST_PER_MOMENT: usize = 10;
const LAYERS: usize = 2;
const WIDTH: usize = 640;

pub struct Hearing {
    features: Session,
    encoder: Session,
    decoder: Session,
    speech: SpeechDetector,
    /// For a microphone that stays open: it remembers what came before.
    open: SpeechDetector,
    words: Vec<String>,
    /// The token for "nothing new here".
    blank: usize,
}

impl Hearing {
    pub fn load(library: &Environment, folder: &Path) -> Result<Self, String> {
        let at = |name: &str| folder.join("hearing").join(name);
        let vocab = std::fs::read_to_string(at("vocab.txt")).map_err(|e| e.to_string())?;
        let words = read_vocab(&vocab)?;
        let blank = words
            .iter()
            .position(|w| w == "<blk>")
            .ok_or("the word list has no blank")?;
        Ok(Self {
            features: engine::model(library, &at("features.onnx"), 1)?,
            encoder: engine::model(library, &at("encoder.onnx"), engine::threads())?,
            decoder: engine::model(library, &at("decoder.onnx"), 1)?,
            speech: SpeechDetector::load(library, folder)?,
            open: SpeechDetector::load(library, folder)?,
            words,
            blank,
        })
    }

    /// How likely each next step of an open microphone holds speech.
    pub fn watch(&mut self, sound: &[f32]) -> Result<Vec<f32>, String> {
        sound.chunks(STEP).map(|s| self.open.step(s)).collect()
    }

    /// `None` when nobody spoke.
    pub fn transcribe(&mut self, sound: &[f32]) -> Result<Option<String>, String> {
        if !self.speech.any(sound)? {
            return Ok(None);
        }
        let mut parts = Vec::new();
        let mut rest = sound;
        while !rest.is_empty() {
            let (now, later) = rest.split_at(cut_at(rest));
            let text = self.piece(now).map_err(|e| e.to_string())?;
            if !text.is_empty() {
                parts.push(text);
            }
            rest = later;
        }
        let text = parts.join(" ");
        Ok(text.chars().any(char::is_alphanumeric).then_some(text))
    }

    fn piece(&mut self, sound: &[f32]) -> ort::Result<String> {
        let mut sound = sound.to_vec();
        if sound.len() < SHORTEST {
            sound.resize(SHORTEST, 0.0);
        }
        let len = sound.len();
        let features = self.features.run(ort::inputs![
            "waveforms" => Tensor::from_array(([1, len], sound))?,
            "waveforms_lens" => Tensor::from_array(([1usize], vec![len as i64]))?,
        ])?;
        let encoded = self.encoder.run(ort::inputs![
            "audio_signal" => &features["features"],
            "length" => &features["features_lens"],
        ])?;
        let (shape, encoding) = encoded["outputs"].try_extract_tensor::<f32>()?;
        let (width, stride) = (shape[1] as usize, shape[2] as usize);
        let moments = encoded["encoded_lengths"].try_extract_tensor::<i64>()?.1[0] as usize;

        let mut state = [vec![0.0_f32; LAYERS * WIDTH], vec![0.0_f32; LAYERS * WIDTH]];
        let mut last = self.blank;
        let mut written = Vec::new();
        let (mut at, mut here) = (0, 0);
        while at < moments.min(stride) {
            let moment: Vec<f32> = (0..width).map(|w| encoding[w * stride + at]).collect();
            let out = self.decoder.run(ort::inputs![
                "encoder_outputs" => Tensor::from_array(([1, width, 1], moment))?,
                "targets" => Tensor::from_array(([1usize, 1], vec![last as i32]))?,
                "target_length" => Tensor::from_array(([1usize], vec![1_i32]))?,
                "input_states_1" => Tensor::from_array(([LAYERS, 1, WIDTH], state[0].clone()))?,
                "input_states_2" => Tensor::from_array(([LAYERS, 1, WIDTH], state[1].clone()))?,
            ])?;
            let scores = out["outputs"].try_extract_tensor::<f32>()?.1;
            let (tokens, steps) = scores.split_at(self.words.len().min(scores.len()));
            let token = best(tokens);
            let mut forward = best(steps);
            if token != self.blank {
                written.push(token);
                last = token;
                here += 1;
                for (kept, name) in state.iter_mut().zip(["output_states_1", "output_states_2"]) {
                    *kept = out[name].try_extract_tensor::<f32>()?.1.to_vec();
                }
            }
            if forward == 0 && (token == self.blank || here >= MOST_PER_MOMENT) {
                forward = 1;
            }
            if forward > 0 {
                at += forward;
                here = 0;
            }
        }
        Ok(spell(&self.words, &written))
    }
}

fn best(scores: &[f32]) -> usize {
    scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |(i, _)| i)
}

/// Lines of "token id".
fn read_vocab(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let (word, id) = line
            .rsplit_once(' ')
            .ok_or("the word list cannot be read")?;
        if id.parse() != Ok(words.len()) {
            return Err("the word list is out of order".into());
        }
        words.push(word.to_string());
    }
    Ok(words)
}

/// `▁` starts a word; `<...>` are marks, not text.
fn spell(words: &[String], tokens: &[usize]) -> String {
    let text: String = tokens
        .iter()
        .filter_map(|t| words.get(*t))
        .filter(|w| !(w.starts_with('<') && w.ends_with('>')))
        .map(String::as_str)
        .collect();
    text.replace('▁', " ").trim().to_string()
}

/// Where to cut a long recording: the quietest tenth of a second between 25 and 40 seconds.
fn cut_at(sound: &[f32]) -> usize {
    if sound.len() <= LONGEST {
        return sound.len();
    }
    let tenth = RATE / 10;
    (EARLIEST_CUT..LONGEST - tenth)
        .step_by(tenth / 2)
        .min_by(|a, b| {
            let loud = |at: usize| sound[at..at + tenth].iter().map(|s| s * s).sum::<f32>();
            loud(*a).total_cmp(&loud(*b))
        })
        .map_or(LONGEST, |quiet| quiet + tenth / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_recordings_are_cut_in_a_pause() {
        let mut sound = vec![0.5; 60 * RATE];
        sound[30 * RATE..30 * RATE + 4000].fill(0.0);
        let cut = cut_at(&sound);
        assert!((30 * RATE..30 * RATE + 4000).contains(&cut));
        assert_eq!(cut_at(&sound[..LONGEST]), LONGEST);
        // Without any pause it still ends.
        assert!(cut_at(&vec![0.5; 60 * RATE]) <= LONGEST);
    }

    #[test]
    fn tokens_become_text() {
        let words = read_vocab("<unk> 0\n▁Dzień 1\n▁do 2\nbry 3\n. 4\n<blk> 5\n").unwrap();
        assert_eq!(spell(&words, &[1, 2, 3, 4, 0]), "Dzień dobry.");
        assert!(read_vocab("a 0\nb 2").is_err());
    }
}
