//! Capability hints guessed from a model id.
//!
//! Used only where the provider reported nothing (the value is unknown), and
//! always stored with [`Source::InferredFromName`] so the screen can say
//! "inferred". Only positive hints are produced: a name never proves a model
//! *lacks* something. Prices, quotas and tiers are never inferred.

use crate::types::{Capability, CapabilitySet, CapabilityValue, Source};
use aai_gateway::Support;

/// (capability, id fragments that suggest it).
const HINTS: &[(Capability, &[&str])] = &[
    (Capability::Embeddings, &["embed"]),
    (Capability::Rerank, &["rerank"]),
    (
        Capability::Audio,
        &["whisper", "audio", "tts", "speech", "voxtral"],
    ),
    (
        Capability::Vision,
        &["vision", "-vl", "vl-", "llava", "pixtral", "qvq", "-omni"],
    ),
    (
        Capability::Reasoning,
        &["reason", "thinking", "-r1", "qwq", "magistral"],
    ),
];

/// Capabilities the id suggests, as inferred values.
pub fn from_name(model_id: &str) -> Vec<(Capability, CapabilityValue)> {
    let lower = model_id.to_ascii_lowercase();
    HINTS
        .iter()
        .filter(|(_, frags)| frags.iter().any(|f| lower.contains(f)))
        .map(|(c, _)| {
            (
                *c,
                CapabilityValue::new(Support::Yes, Source::InferredFromName),
            )
        })
        .collect()
}

/// Fill unknown capabilities of `set` from the name; known values are untouched.
pub fn fill_unknown(set: &mut CapabilitySet, model_id: &str) {
    for (c, v) in from_name(model_id) {
        if set.support(c) == Support::Unknown {
            set.set(c, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_positive_hints_only_and_labels_them() {
        let got = from_name("text-embedding-3-large");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, Capability::Embeddings);
        assert!(got[0].1.is_inferred());
        assert!(from_name("gpt-4o").is_empty());
        let r1 = from_name("deepseek-r1");
        assert_eq!(r1[0].0, Capability::Reasoning);
        assert!(
            from_name("Qwen2.5-VL-72B")
                .iter()
                .any(|(c, _)| *c == Capability::Vision)
        );
    }

    #[test]
    fn fill_unknown_never_overrides_a_reported_value() {
        let mut set = CapabilitySet::default();
        set.set(
            Capability::Embeddings,
            CapabilityValue::new(Support::No, Source::ProviderApi),
        );
        fill_unknown(&mut set, "my-embed-model-rerank");
        assert_eq!(set.get(Capability::Embeddings).support, Support::No);
        assert_eq!(set.get(Capability::Rerank).source, Source::InferredFromName);
    }
}
