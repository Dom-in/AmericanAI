//! Redaction and secret scanning, including the measured error rates of the
//! entropy heuristic.
//!
//! Sample credentials are assembled at run time from harmless pieces, so this
//! file contains nothing a secret scanner (ours or anyone's) would flag.

mod documents;
mod entropy;
mod formats;

use crate::redact::{
    Confidence, PATTERNS, Sensitivity, compiled_pattern_count, find_secrets, is_sensitive_name,
    looks_random, redact, redact_json, sensitivity_of_name, shannon_entropy,
};
use crate::secret::REDACTED;
use serde_json::json;

/// Deterministic generator (xorshift64*), so the measured rates are reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
    fn string(&mut self, alphabet: &str, len: usize) -> String {
        let a: Vec<char> = alphabet.chars().collect();
        (0..len).map(|_| a[self.below(a.len())]).collect()
    }
}

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const HEX: &str = "0123456789abcdef";

fn alnum() -> String {
    format!("{LOWER}{UPPER}{DIGITS}")
}

fn sample(prefix: &str, alphabet: &str, len: usize, seed: u64) -> String {
    format!("{prefix}{}", Rng(seed).string(alphabet, len))
}
