//! Changing the sample rate, for example from a microphone's 48 kHz to the
//! models' 16 kHz: a low-pass filter evaluated only where it is needed.

/// Filter length to each side, in periods of the lower rate.
const REACH: f64 = 16.0;

pub struct Resampler {
    /// Output samples per `step` input samples, after shortening the ratio.
    up: usize,
    step: usize,
    /// One filter for each position between two input samples.
    filters: Vec<Vec<f32>>,
    /// Input the filter still needs.
    held: Vec<f32>,
    /// Position of the next output: `held` index of its first tap, and phase.
    at: usize,
    phase: usize,
    half: usize,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let (from, to) = (from.max(1) as usize, to.max(1) as usize);
        let shared = gcd(from, to);
        let (up, step) = (to / shared, from / shared);
        let cutoff = (to as f64 / from as f64).min(1.0) * 0.94;
        let half = (REACH / cutoff).ceil() as usize;
        let filters = (0..up)
            .map(|phase| {
                let offset = phase as f64 / up as f64;
                let taps: Vec<f64> = (0..2 * half)
                    .map(|i| {
                        let x = i as f64 - (half as f64 - 1.0) - offset;
                        let window = 0.5 + 0.5 * (std::f64::consts::PI * x / half as f64).cos();
                        sinc(x * cutoff) * window.max(0.0)
                    })
                    .collect();
                let sum: f64 = taps.iter().sum();
                taps.iter().map(|t| (t / sum) as f32).collect()
            })
            .collect();
        Self {
            up,
            step,
            filters,
            held: vec![0.0; half - 1],
            at: 0,
            phase: 0,
            half,
        }
    }

    /// Feed input; get what can be computed so far.
    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if self.up == self.step {
            return input.to_vec();
        }
        self.held.extend_from_slice(input);
        let taps = 2 * self.half;
        let mut out = Vec::with_capacity(input.len() * self.up / self.step + 1);
        while self.at + taps <= self.held.len() {
            let window = &self.held[self.at..self.at + taps];
            out.push(
                window
                    .iter()
                    .zip(&self.filters[self.phase])
                    .map(|(a, b)| a * b)
                    .sum(),
            );
            self.phase += self.step;
            self.at += self.phase / self.up;
            self.phase %= self.up;
        }
        let used = self.at.min(self.held.len());
        self.held.drain(..used);
        self.at -= used;
        out
    }

    /// The end of the sound.
    pub fn finish(mut self) -> Vec<f32> {
        if self.up == self.step {
            return Vec::new();
        }
        let silence = vec![0.0; self.half];
        self.push(&silence)
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn sinc(x: f64) -> f64 {
    let x = x * std::f64::consts::PI;
    if x.abs() < 1e-9 { 1.0 } else { x.sin() / x }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin())
            .collect()
    }

    fn convert(from: u32, to: u32, input: &[f32], piece: usize) -> Vec<f32> {
        let mut r = Resampler::new(from, to);
        let mut out: Vec<f32> = input.chunks(piece).flat_map(|c| r.push(c)).collect();
        out.extend(r.finish());
        out
    }

    #[test]
    fn a_tone_keeps_its_pitch_place_and_loudness() {
        for (from, to) in [
            (48_000, 16_000),
            (44_100, 16_000),
            (22_050, 48_000),
            (8_000, 16_000),
        ] {
            let out = convert(from, to, &tone(from, 440.0, 1.0), 480);
            let wanted = tone(to, 440.0, 1.0);
            assert!(
                out.len().abs_diff(wanted.len()) <= 1,
                "{from}->{to}: {}",
                out.len()
            );
            for i in 200..wanted.len() - 200 {
                assert!(
                    (out[i] - wanted[i]).abs() < 0.01,
                    "{from}->{to} at {i}: {} {}",
                    out[i],
                    wanted[i]
                );
            }
        }
    }

    #[test]
    fn what_the_lower_rate_cannot_hold_is_removed_not_folded_back() {
        let out = convert(48_000, 16_000, &tone(48_000, 10_000.0, 0.5), 512);
        assert!(out[200..out.len() - 200].iter().all(|s| s.abs() < 0.02));
    }

    #[test]
    fn the_size_of_the_pieces_makes_no_difference() {
        let input = tone(44_100, 300.0, 0.3);
        assert_eq!(
            convert(44_100, 16_000, &input, 7),
            convert(44_100, 16_000, &input, 5000)
        );
    }
}
