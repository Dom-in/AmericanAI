//! Provider-independent embeddings.
//!
//! The application implements [`Embedder`] on top of whatever it has - a
//! provider embeddings endpoint through the gateway, or a local model. This
//! crate never talks to a provider. Vectors are stored as little-endian `f32`
//! BLOBs tagged with the embedder id, and similarity is brute-force cosine over
//! the candidate set of a query (the memories of the scopes being searched).
//! That is comfortably fast up to tens of thousands of memories per query; an
//! approximate index (for example the `sqlite-vec` extension, or an in-process
//! HNSW) would replace `Store::vectors_for` + [`cosine`] in `search.rs` without
//! touching the rest of the system.

use crate::error::{MemoryError, MemoryResult};
use crate::text;
use async_trait::async_trait;

/// Turns texts into vectors.
#[async_trait]
pub trait Embedder: Send + Sync {
    /// Stable identifier of the embedding space, e.g. `"openai:text-embedding-3-small"`.
    /// Two embedders with the same id must produce comparable vectors. Change
    /// the id whenever the model or its configuration changes.
    fn id(&self) -> &str;

    /// Length of every vector this embedder returns.
    fn dimensions(&self) -> usize;

    /// One vector per input text, in order.
    async fn embed(&self, texts: &[String]) -> MemoryResult<Vec<Vec<f32>>>;
}

/// Call the embedder and verify the shape of what came back, so a misbehaving
/// implementation cannot store vectors that would later be compared wrongly.
pub(crate) async fn embed_checked(
    embedder: &dyn Embedder,
    texts: &[String],
) -> MemoryResult<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let vectors = embedder.embed(texts).await?;
    if vectors.len() != texts.len() {
        return Err(MemoryError::Embedding(format!(
            "embedder {} returned {} vectors for {} texts",
            embedder.id(),
            vectors.len(),
            texts.len()
        )));
    }
    let dims = embedder.dimensions();
    for v in &vectors {
        if v.len() != dims {
            return Err(MemoryError::Embedding(format!(
                "embedder {} returned a vector of length {}, expected {dims}",
                embedder.id(),
                v.len()
            )));
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(MemoryError::Embedding(format!(
                "embedder {} returned a non-finite value",
                embedder.id()
            )));
        }
    }
    Ok(vectors)
}

/// Cosine similarity. Vectors of different length, or zero vectors, have similarity 0.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= f32::EPSILON || nb <= f32::EPSILON {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// Encode as little-endian `f32` bytes.
pub fn vector_to_blob(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

/// Decode little-endian `f32` bytes. `None` when the length is not a multiple of four.
pub fn blob_to_vector(blob: &[u8]) -> Option<Vec<f32>> {
    let (chunks, rest) = blob.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    Some(chunks.iter().map(|c| f32::from_le_bytes(*c)).collect())
}

/// A deterministic, local, model-free embedder based on feature hashing.
///
/// **This is a lexical approximation, not a semantic model.** It hashes word
/// unigrams, word bigrams and character trigrams into a fixed number of
/// buckets (the "hashing trick") with sub-linear term weighting and L2
/// normalisation. Texts that share words, word order or word fragments
/// (plurals, typos, inflections, compound identifiers) get similar vectors;
/// synonyms and paraphrases with no shared surface form do **not**. It exists
/// so hybrid search works with no model and no network, and so tests are
/// deterministic. Replace it with a real embedding model for semantic recall,
/// then call `MemoryService::reindex`.
#[derive(Debug, Clone)]
pub struct HashingEmbedder {
    dimensions: usize,
    id: String,
}

impl HashingEmbedder {
    pub const DEFAULT_DIMENSIONS: usize = 384;

    /// `dimensions` is clamped to at least 16. The id encodes the algorithm
    /// version and the dimension count.
    pub fn new(dimensions: usize) -> Self {
        let dimensions = dimensions.max(16);
        Self {
            dimensions,
            id: format!("aai-hashing-v1:{dimensions}"),
        }
    }

    /// Synchronous embedding of one text; the trait method delegates here.
    pub fn embed_one(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0.0f32; self.dimensions];
        let words = text::tokens(text);
        for w in &words {
            self.add(&mut v, w.as_bytes(), 1, 1.0);
            let chars: Vec<char> = format!("^{w}$").chars().collect();
            if chars.len() > 3 {
                for tri in chars.windows(3) {
                    let s: String = tri.iter().collect();
                    self.add(&mut v, s.as_bytes(), 2, 0.35);
                }
            }
        }
        for pair in words.windows(2) {
            let s = format!("{} {}", pair[0], pair[1]);
            self.add(&mut v, s.as_bytes(), 3, 0.5);
        }
        // Sub-linear scaling dampens words repeated many times.
        for x in &mut v {
            *x = x.signum() * x.abs().ln_1p();
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > f32::EPSILON {
            for x in &mut v {
                *x /= norm;
            }
        }
        v
    }

    /// Add a feature to its bucket with a hash-derived sign, which keeps
    /// colliding features from systematically inflating similarity.
    fn add(&self, v: &mut [f32], feature: &[u8], namespace: u64, weight: f32) {
        let h = text::fnv1a64(feature, namespace);
        let bucket = (h % self.dimensions as u64) as usize;
        let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
        v[bucket] += sign * weight;
    }
}

impl Default for HashingEmbedder {
    fn default() -> Self {
        Self::new(Self::DEFAULT_DIMENSIONS)
    }
}

#[async_trait]
impl Embedder for HashingEmbedder {
    fn id(&self) -> &str {
        &self.id
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    async fn embed(&self, texts: &[String]) -> MemoryResult<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|t| self.embed_one(t)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blobs_roundtrip() {
        let v = vec![0.0, -1.5, 3.25, f32::MIN_POSITIVE];
        assert_eq!(blob_to_vector(&vector_to_blob(&v)), Some(v));
        assert_eq!(blob_to_vector(&[1, 2, 3]), None);
    }

    #[test]
    fn cosine_handles_degenerate_input() {
        assert_eq!(cosine(&[1.0, 0.0], &[1.0, 0.0, 0.0]), 0.0);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert!((cosine(&[1.0, 2.0], &[2.0, 4.0]) - 1.0).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn hashing_embedder_is_deterministic_and_lexically_sensible() {
        let e = HashingEmbedder::default();
        let a = e.embed_one("The database connection pool uses eight connections");
        assert_eq!(
            a,
            e.embed_one("The database connection pool uses eight connections")
        );
        assert_eq!(a.len(), e.dimensions());
        let near = e.embed_one("database connections pool uses 8 connection");
        let far = e.embed_one("Marketing prefers a blue logo on the landing page");
        assert!(cosine(&a, &near) > cosine(&a, &far) + 0.2);
        let norm = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
        assert!(e.embed_one("").iter().all(|x| *x == 0.0));
    }

    #[test]
    fn embedder_id_encodes_dimensions() {
        assert_ne!(
            HashingEmbedder::new(64).id(),
            HashingEmbedder::new(128).id()
        );
    }
}
