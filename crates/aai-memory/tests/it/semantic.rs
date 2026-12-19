//! Semantic search: embedders, vector compatibility and degradation to keywords.

use crate::{count, create, employee, note, service};
use aai_memory::embed::Embedder;
use aai_memory::{
    HashingEmbedder, Kind, MemoryError, MemoryResult, MemoryService, Query, SemanticStatus,
};
use async_trait::async_trait;
use std::sync::Arc;

/// Maps every text to the same unit vector: if its vectors were ever compared
/// with anything, everything would look identical (cosine 1).
struct ConstantEmbedder {
    id: &'static str,
    dims: usize,
}

#[async_trait]
impl Embedder for ConstantEmbedder {
    fn id(&self) -> &str {
        self.id
    }
    fn dimensions(&self) -> usize {
        self.dims
    }
    async fn embed(&self, texts: &[String]) -> MemoryResult<Vec<Vec<f32>>> {
        let mut v = vec![0.0; self.dims];
        v[0] = 1.0;
        Ok(texts.iter().map(|_| v.clone()).collect())
    }
}

#[tokio::test]
async fn vectors_from_a_different_embedder_are_never_compared() {
    let (db, svc_a) = service().await;
    let scope = employee();
    let dims = HashingEmbedder::DEFAULT_DIMENSIONS;
    let m = create(
        &svc_a,
        note(
            scope,
            Kind::Fact,
            "Latency budgets are tracked per endpoint in the dashboard.",
        ),
    )
    .await;

    // Same dimensions, different embedder id.
    let svc_b = MemoryService::new(&db).with_embedder(Arc::new(ConstantEmbedder {
        id: "constant-b",
        dims,
    }));
    let r = svc_b
        .search(Query::new("latency budgets", [scope]))
        .await
        .unwrap();
    assert_eq!(r.semantic, SemanticStatus::Used("constant-b".into()));
    assert_eq!(r.hits.len(), 1, "found by keyword");
    assert_eq!(
        r.hits[0].breakdown.cosine, None,
        "no vector from embedder b exists, so nothing is compared"
    );
    assert_eq!(r.hits[0].breakdown.semantic, 0.0);
    let r = svc_b
        .search(Query::new("completely unrelated words", [scope]))
        .await
        .unwrap();
    assert!(
        r.hits.is_empty(),
        "embedder a's vectors must not produce semantic matches for embedder b"
    );

    // After reindexing with b, its (degenerate) vectors are used - proving the
    // isolation above came from the embedder id and not from missing code paths.
    let report = svc_b
        .reindex(&ConstantEmbedder {
            id: "constant-b",
            dims,
        })
        .await
        .unwrap();
    assert_eq!((report.embedded, report.already_current), (1, 0));
    let r = svc_b
        .search(Query::new("completely unrelated words", [scope]))
        .await
        .unwrap();
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].breakdown.cosine, Some(1.0));

    // Embedder a still sees only its own vectors.
    let r = svc_a
        .search(Query::new("completely unrelated words", [scope]))
        .await
        .unwrap();
    assert!(r.hits.is_empty());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 2);
    assert_eq!(
        svc_a
            .prune_vectors(HashingEmbedder::default().id())
            .await
            .unwrap(),
        1
    );
    assert_eq!(svc_a.get(m.id).await.unwrap().unwrap().id, m.id);
}

#[tokio::test]
async fn semantic_similarity_finds_what_keywords_miss_and_reindex_backfills() {
    let (db, _) = service().await;
    let keyword_only = MemoryService::new(&db).without_embedder();
    let scope = employee();
    let m = create(
        &keyword_only,
        note(
            scope,
            Kind::Fact,
            "Deployments are orchestrated by the releaser daemon.",
        ),
    )
    .await;
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 0);

    // "deployment orchestration" shares no exact FTS token with the memory
    // after stemming ("deploy" vs "deployment", "orchestr" matches) - use a
    // misspelling that only character n-grams can bridge.
    let query = "deploymints orkestrated releasr";
    let r = keyword_only
        .search(Query::new(query, [scope]))
        .await
        .unwrap();
    assert_eq!(r.semantic, SemanticStatus::NotConfigured);
    assert!(r.hits.is_empty());

    let hybrid = MemoryService::new(&db);
    assert!(
        hybrid
            .search(Query::new(query, [scope]))
            .await
            .unwrap()
            .hits
            .is_empty(),
        "no vectors yet"
    );
    let report = hybrid.reindex(&HashingEmbedder::default()).await.unwrap();
    assert_eq!((report.embedded, report.already_current), (1, 0));
    let again = hybrid.reindex(&HashingEmbedder::default()).await.unwrap();
    assert_eq!((again.embedded, again.already_current), (0, 1));

    let r = hybrid.search(Query::new(query, [scope])).await.unwrap();
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].memory.id, m.id);
    assert_eq!(r.hits[0].breakdown.bm25, None);
    assert!(
        r.hits[0]
            .breakdown
            .cosine
            .is_some_and(|c| c >= hybrid.config().min_semantic_similarity)
    );
}

struct BrokenEmbedder;

#[async_trait]
impl Embedder for BrokenEmbedder {
    fn id(&self) -> &str {
        "broken"
    }
    fn dimensions(&self) -> usize {
        8
    }
    async fn embed(&self, _texts: &[String]) -> MemoryResult<Vec<Vec<f32>>> {
        Err(MemoryError::Embedding("provider unavailable".into()))
    }
}

struct WrongShapeEmbedder;

#[async_trait]
impl Embedder for WrongShapeEmbedder {
    fn id(&self) -> &str {
        "wrong-shape"
    }
    fn dimensions(&self) -> usize {
        8
    }
    async fn embed(&self, texts: &[String]) -> MemoryResult<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|_| vec![1.0; 3]).collect())
    }
}

#[tokio::test]
async fn embedder_failure_degrades_to_keyword_search_and_is_reported() {
    let (db, _) = service().await;
    let scope = employee();
    for embedder in [
        Arc::new(BrokenEmbedder) as Arc<dyn Embedder>,
        Arc::new(WrongShapeEmbedder),
    ] {
        let svc = MemoryService::new(&db).with_embedder(embedder.clone());
        let content = format!(
            "Knowledge survives an outage of embedder {}.",
            embedder.id()
        );
        let m = create(&svc, note(scope, Kind::Fact, &content)).await;
        let r = svc
            .search(Query::new(format!("outage {}", embedder.id()), [scope]))
            .await
            .unwrap();
        assert!(
            matches!(r.semantic, SemanticStatus::Failed(_)),
            "{:?}",
            r.semantic
        );
        assert_eq!(r.hits[0].memory.id, m.id);
        assert!(matches!(
            svc.reindex(embedder.as_ref()).await,
            Err(MemoryError::Embedding(_))
        ));
    }
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM memory_vectors").await,
        0,
        "malformed vectors are never stored"
    );
}
