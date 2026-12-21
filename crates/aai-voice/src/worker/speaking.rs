//! Text to speech with Supertonic: letters, to a length, to a sound in
//! compressed form that is cleaned up from noise in a few steps, to samples.

use super::engine;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

pub const RATE: u32 = 44_100;
pub const VOICES: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];

/// More steps sound cleaner and take longer. At 8, Polish written back to
/// text has 5.3% wrong words; at 5 it has 5.8% and takes two thirds of the time.
const STEPS: usize = 8;
/// Samples and width of one compressed moment.
const MOMENT: usize = 3072;
const WIDTH: usize = 144;
/// Nothing sensible is longer. Protects against a runaway length.
const LONGEST: f32 = 60.0;

struct Style {
    sound: Vec<f32>,
    length: Vec<f32>,
}

pub struct Speaking {
    length: Session,
    text: Session,
    sound: Session,
    vocoder: Session,
    /// Letter number by Unicode code point; negative: unknown.
    letters: Vec<i64>,
    styles: HashMap<String, Style>,
    folder: PathBuf,
}

impl Speaking {
    pub fn load(library: &Environment, folder: &Path) -> Result<Self, String> {
        let folder = folder.join("speaking");
        let at = |name: &str| folder.join(name);
        let letters = std::fs::read(at("letters.json")).map_err(|e| e.to_string())?;
        let threads = engine::threads();
        Ok(Self {
            length: engine::model(library, &at("duration.onnx"), 1)?,
            text: engine::model(library, &at("text.onnx"), threads)?,
            sound: engine::model(library, &at("sound.onnx"), threads)?,
            vocoder: engine::model(library, &at("vocoder.onnx"), threads)?,
            letters: serde_json::from_slice(&letters).map_err(|e| e.to_string())?,
            styles: HashMap::new(),
            folder,
        })
    }

    /// One sentence or a few. Empty when there is nothing to say in it.
    pub fn say(
        &mut self,
        text: &str,
        language: &str,
        voice: &str,
        speed: f32,
    ) -> Result<Vec<f32>, String> {
        let letters = spell(text, language, &self.letters);
        if letters.is_empty() {
            return Ok(Vec::new());
        }
        if !self.styles.contains_key(voice) {
            // Only names from the list become a path.
            let known = VOICES.iter().find(|v| **v == voice);
            let known = known.ok_or("there is no such voice")?;
            let style = read_style(&self.folder.join(format!("{known}.json")))?;
            self.styles.insert(voice.into(), style);
        }
        self.sound_of(letters, voice, speed.clamp(0.5, 2.5))
            .map_err(|e| e.to_string())
    }

    fn sound_of(&mut self, letters: Vec<i64>, voice: &str, speed: f32) -> ort::Result<Vec<f32>> {
        let style = &self.styles[voice];
        let count = letters.len();
        let letters = Tensor::from_array(([1, count], letters))?;
        let used = Tensor::from_array(([1, 1, count], vec![1.0_f32; count]))?;
        let style_length = Tensor::from_array(([1usize, 8, 16], style.length.clone()))?;
        let style_sound = Tensor::from_array(([1usize, 50, 256], style.sound.clone()))?;

        let out = self.length.run(ort::inputs![
            "text_ids" => &letters, "style_dp" => &style_length, "text_mask" => &used,
        ])?;
        let seconds = out[0].try_extract_tensor::<f32>()?.1[0] / speed;
        let samples = (seconds.clamp(0.05, LONGEST) * RATE as f32) as usize;
        let moments = samples.div_ceil(MOMENT);
        let out = self.text.run(ort::inputs![
            "text_ids" => &letters, "style_ttl" => &style_sound, "text_mask" => &used,
        ])?;
        let meaning = &out[0];

        let filled = Tensor::from_array(([1, 1, moments], vec![1.0_f32; moments]))?;
        let steps = Tensor::from_array(([1usize], vec![STEPS as f32]))?;
        let mut sound = noise(WIDTH * moments);
        for step in 0..STEPS {
            let out = self.sound.run(ort::inputs![
                "noisy_latent" => Tensor::from_array(([1, WIDTH, moments], sound))?,
                "text_emb" => meaning,
                "style_ttl" => &style_sound,
                "text_mask" => &used,
                "latent_mask" => &filled,
                "current_step" => Tensor::from_array(([1usize], vec![step as f32]))?,
                "total_step" => &steps,
            ])?;
            sound = out[0].try_extract_tensor::<f32>()?.1.to_vec();
        }
        let out = self.vocoder.run(ort::inputs![
            "latent" => Tensor::from_array(([1, WIDTH, moments], sound))?,
        ])?;
        let mut sound = out[0].try_extract_tensor::<f32>()?.1.to_vec();
        sound.truncate(samples);
        for s in &mut sound {
            *s = if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        Ok(sound)
    }
}

/// The letters' numbers, inside the language's marks. Empty without a letter or digit.
fn spell(text: &str, language: &str, letters: &[i64]) -> Vec<i64> {
    let number = |c: char| letters.get(c as usize).copied().filter(|n| *n >= 0);
    let known: String = text.nfkd().filter(|c| number(*c).is_some()).collect();
    let known = known.trim();
    if !known.chars().any(char::is_alphanumeric) {
        return Vec::new();
    }
    // The model expects an end; without one the last word is cut short.
    let end = if known.ends_with(['.', '!', '?', ',', ':', ';', '…']) {
        ""
    } else {
        "."
    };
    format!("<{language}>{known}{end}</{language}>")
        .chars()
        .filter_map(number)
        .collect()
}

fn read_style(path: &Path) -> Result<Style, String> {
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    let part = |name: &str, size: usize| {
        let mut out = Vec::with_capacity(size);
        flatten(&json[name]["data"], &mut out);
        (out.len() == size)
            .then_some(out)
            .ok_or("the voice file has another shape")
    };
    Ok(Style {
        sound: part("style_ttl", 50 * 256)?,
        length: part("style_dp", 8 * 16)?,
    })
}

fn flatten(json: &serde_json::Value, out: &mut Vec<f32>) {
    match json {
        serde_json::Value::Array(items) => items.iter().for_each(|i| flatten(i, out)),
        other => out.extend(other.as_f64().map(|n| n as f32)),
    }
}

/// Normally distributed numbers, the same every time: the same sentence always sounds the same.
fn noise(count: usize) -> Vec<f32> {
    let mut seed = 0x5EED_u64;
    let mut next = || {
        // SplitMix64
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    };
    let mut out = Vec::with_capacity(count + 1);
    while out.len() < count {
        // Box-Muller
        let far = (-2.0 * (1.0 - next()).ln()).sqrt();
        let angle = std::f64::consts::TAU * next();
        out.extend([(far * angle.cos()) as f32, (far * angle.sin()) as f32]);
    }
    out.truncate(count);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_normally_distributed() {
        let n = noise(100_001);
        assert_eq!(n.len(), 100_001);
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        let spread = n.iter().map(|x| x * x).sum::<f32>() / n.len() as f32;
        assert!(
            mean.abs() < 0.02 && (spread - 1.0).abs() < 0.02,
            "{mean} {spread}"
        );
    }

    #[test]
    fn unknown_letters_are_left_out() {
        let mut letters = vec![-1; 256];
        for (i, c) in "<>/plabc.! ".bytes().enumerate() {
            letters[usize::from(c)] = i as i64;
        }
        let known = |s: &str| {
            s.bytes()
                .map(|c| letters[usize::from(c)])
                .collect::<Vec<_>>()
        };
        assert_eq!(spell("abc 😀", "pl", &letters), known("<pl>abc.</pl>"));
        assert_eq!(spell("ab!", "pl", &letters), known("<pl>ab!</pl>"));
        assert!(spell("😀 ...", "pl", &letters).is_empty());
    }
}
