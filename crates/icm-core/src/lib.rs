// The `embeddings` feature carries only the embedder code + model download; an
// onnxruntime backend must be selected explicitly (issue #345). Enabling bare
// `embeddings` would build `fastembed` with no ort backend — a confusing link
// error or a runtime with no way to load onnxruntime — so fail loudly here.
#[cfg(all(
    feature = "embeddings",
    not(any(feature = "embeddings-static", feature = "embeddings-dynamic"))
))]
compile_error!(
    "the `embeddings` feature needs an onnxruntime backend: enable \
     `embeddings-static` (build-time download) or `embeddings-dynamic` \
     (runtime load-dynamic), not bare `embeddings`. See issue #345."
);

pub mod auto_link;
pub mod budget;
pub mod compressor;
pub mod concept_context;
pub mod context_snapshot;
pub mod embedder;
pub mod embedding_policy;
pub mod error;
pub mod facts;
pub mod facts_store;
#[cfg(feature = "embeddings")]
pub mod fastembed_embedder;
pub mod feedback;
pub mod feedback_store;
pub mod fusion;
pub mod learn;
pub mod local_reranker;
pub mod memoir;
pub mod memoir_store;
pub mod memory;
pub mod project;
pub mod store;
pub mod temporal;
pub mod transcript;
pub mod transcript_store;
pub mod wake_up;

/// Default embedding vector dimensions (used when no embedder is configured).
pub const DEFAULT_EMBEDDING_DIMS: usize = 384;

pub use auto_link::{AutoLinkOptions, add_backrefs, auto_link_memory};
pub use budget::{BudgetSelection, ITEM_OVERHEAD_TOKENS, estimate_tokens, select_within_budget};
#[cfg(feature = "embeddings")]
pub use compressor::OnnxCompressor;
pub use compressor::{
    CompressionOptions, CompressionOutput, CompressionStats, CompressorModelSpec,
    DEFAULT_COMPRESSOR_MODEL, HeuristicCompressor, canonical_compressor_model,
};
pub use concept_context::{ConceptContext, concept_context, format_concept_context};
pub use context_snapshot::{
    ContextSnapshot, ContextSnapshotOptions, SNAPSHOT_HEADER, SnapshotFormat, SnapshotSection,
    build_context_snapshot, build_context_snapshot_from_memories,
};
pub use embedder::Embedder;
pub use embedding_policy::{EmbeddingDecision, EmbeddingState, META_EMBEDDING_MODEL, decide};
pub use error::{IcmError, IcmResult};
pub use facts::{Fact, FactsStats};
pub use facts_store::{FactsStore, concept_facts};
#[cfg(feature = "embeddings")]
pub use fastembed_embedder::{DEFAULT_MODEL as DEFAULT_EMBEDDING_MODEL, FastEmbedder};
pub use feedback::{Feedback, FeedbackStats};
pub use feedback_store::FeedbackStore;
pub use fusion::{
    ARM_K, ARM_RANK_SHARE, FusedHit, RRF_K, RankedHit, RankedList, RankedQuery, RawRelevance,
    ScoredList, fuse_arms, rrf_fuse,
};
#[cfg(feature = "embeddings")]
pub use local_reranker::LocalReranker;
pub use local_reranker::{DEFAULT_RERANKER_MODEL, canonical_reranker_model};
pub use memoir::{
    Concept, ConceptLink, ENTITY_NAMESPACE, Label, Memoir, MemoirStats, Ontology, Relation,
    RelationRule, TYPE_NAMESPACE, concept_type, ontology_violations,
};
pub use memoir_store::MemoirStore;
pub use memory::{
    Importance, Memory, MemorySource, PatternCluster, Scope, StoreStats, TopicHealth,
    max_importance,
};
pub use store::{Consolidated, ReadMemory};
pub use store::{
    DEDUP_SIMILARITY_THRESHOLD, MemoryStore, find_similar_memory, merge_summaries, union_keywords,
};
pub use temporal::{TimeWindow, parse_instant, parse_query_window};
pub use transcript::{Message, Role, Session, TranscriptHit, TranscriptStats};
pub use transcript_store::TranscriptStore;
pub use wake_up::{
    EMPTY_PACK_HEADER, WakeUpFormat, WakeUpOptions, build_wake_up, build_wake_up_from_memories,
    is_preference_topic, project_matches,
};

pub use learn::{LearnResult, learn_project};

pub mod time_fmt;
pub use time_fmt::format_local;

/// Common message for empty search results.
pub const MSG_NO_MEMORIES: &str = "No memories found.";

/// Check if a memory's topic matches a filter.
/// Matching is case-insensitive and bidirectional: the filter can be a
/// substring of the topic or vice-versa. This allows `"pi-api"` to match
/// `"context-pi-api"` and `"context-pi-api"` to match `"pi-api"`.
pub fn topic_matches(memory_topic: &str, filter: &str) -> bool {
    let topic = memory_topic.to_lowercase();
    let f = filter.to_lowercase();
    topic == f || topic.contains(&f) || f.contains(&topic)
}

/// Check if any keyword contains the filter string.
pub fn keyword_matches(keywords: &[String], filter: &str) -> bool {
    keywords.iter().any(|k| k.contains(filter))
}

/// Lowercase hexadecimal of `bytes`, two digits per byte: how ICM writes a
/// content hash or a file checksum. sha2 0.11 digests no longer format
/// with `{:x}`, so every hash goes through this one function.
pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod to_hex_tests {
    use super::to_hex;

    #[test]
    fn writes_two_lowercase_digits_per_byte() {
        assert_eq!(to_hex(&[]), "");
        assert_eq!(to_hex(&[0x00, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }
}
