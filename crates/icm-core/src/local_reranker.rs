//! Local ONNX cross-encoder reranker powered by `fastembed::TextRerank`.
//!
//! Pure helpers (`DEFAULT_RERANKER_MODEL`, `canonical_reranker_model`,
//! `logit_to_prob`, `reorder_scores`) are compiled unconditionally so callers
//! can validate `[recall] reranker = "local:<model>"` configs and test scoring
//! invariants even in builds without the `embeddings` feature.

use crate::error::IcmError;

/// Default local ONNX cross-encoder reranker model (multilingual).
pub const DEFAULT_RERANKER_MODEL: &str = "rozgo/bge-reranker-v2-m3";

/// Resolve a user-supplied local reranker model spec (short alias or
/// HuggingFace model code, ASCII case-insensitive) to its canonical
/// HuggingFace `model_code` recognized by `fastembed`.
pub fn canonical_reranker_model(spec: &str) -> Result<&'static str, IcmError> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "bge-v2-m3"
        | "bge-reranker-v2-m3"
        | "rozgo/bge-reranker-v2-m3"
        | "baai/bge-reranker-v2-m3" => Ok("rozgo/bge-reranker-v2-m3"),
        "bge-base" | "bge-reranker-base" | "baai/bge-reranker-base" => Ok("BAAI/bge-reranker-base"),
        "jina-v2-multilingual"
        | "jina-reranker-v2-base-multilingual"
        | "jinaai/jina-reranker-v2-base-multilingual" => {
            Ok("jinaai/jina-reranker-v2-base-multilingual")
        }
        "jina-v1-turbo" | "jina-reranker-v1-turbo-en" | "jinaai/jina-reranker-v1-turbo-en" => {
            Ok("jinaai/jina-reranker-v1-turbo-en")
        }
        _ => Err(IcmError::Config(format!(
            "unknown local reranker model {spec:?}; supported models: \
             bge-v2-m3 (rozgo/bge-reranker-v2-m3), \
             bge-base (BAAI/bge-reranker-base), \
             jina-v2-multilingual (jinaai/jina-reranker-v2-base-multilingual), \
             jina-v1-turbo (jinaai/jina-reranker-v1-turbo-en)"
        ))),
    }
}

/// Convert a raw cross-encoder logit to a probability in `[0.0, 1.0]` via the
/// logistic sigmoid function. Non-finite inputs never produce `NaN` or values
/// outside `[0.0, 1.0]`.
pub fn logit_to_prob(logit: f32) -> f32 {
    if logit.is_nan() {
        return 0.0;
    }
    if !logit.is_finite() {
        return if logit.is_sign_positive() { 1.0 } else { 0.0 };
    }
    (1.0 / (1.0 + (-logit).exp())).clamp(0.0, 1.0)
}

/// Map `(original_index, raw_logit)` pairs returned by a reranker back into the
/// original document order as sigmoid probabilities in `[0.0, 1.0]`.
///
/// Rejects mismatched counts, out-of-range indices, and duplicate/missing
/// indices so corrupted model output can never silently misalign scores.
pub fn reorder_scores(doc_count: usize, results: &[(usize, f32)]) -> Result<Vec<f32>, IcmError> {
    if results.len() != doc_count {
        return Err(IcmError::Embedding(format!(
            "local reranker returned {} scores for {doc_count} documents",
            results.len()
        )));
    }
    let mut slots: Vec<Option<f32>> = vec![None; doc_count];
    for &(idx, logit) in results {
        let Some(slot) = slots.get_mut(idx) else {
            return Err(IcmError::Embedding(format!(
                "local reranker returned out-of-range index {idx} for {doc_count} documents"
            )));
        };
        if slot.is_some() {
            return Err(IcmError::Embedding(format!(
                "local reranker returned duplicate index {idx}"
            )));
        }
        *slot = Some(logit_to_prob(logit));
    }
    slots
        .into_iter()
        .enumerate()
        .map(|(i, score)| {
            score.ok_or_else(|| {
                IcmError::Embedding(format!("local reranker omitted document index {i}"))
            })
        })
        .collect()
}

#[cfg(feature = "embeddings")]
mod runner {
    use std::fmt;
    use std::sync::Mutex;

    use fastembed::{RerankInitOptions, RerankerModel, TextRerank};

    use super::{DEFAULT_RERANKER_MODEL, canonical_reranker_model, reorder_scores};
    use crate::error::{IcmError, IcmResult};
    use crate::fastembed_embedder::{cache_dir, format_error_chain};

    /// Resolve a canonical HuggingFace `model_code` to fastembed's
    /// `RerankerModel` enum by scanning `TextRerank::list_supported_models()`,
    /// avoiding variant-spelling differences across fastembed versions.
    fn resolve_reranker_model(canonical: &str) -> IcmResult<RerankerModel> {
        TextRerank::list_supported_models()
            .into_iter()
            .find(|info| info.model_code.eq_ignore_ascii_case(canonical))
            .map(|info| info.model)
            .ok_or_else(|| {
                IcmError::Embedding(format!(
                    "fastembed does not support reranker model {canonical:?}"
                ))
            })
    }

    /// Local ONNX cross-encoder reranker backed by `fastembed::TextRerank`.
    ///
    /// Lazily downloads and initializes the model on first `score()` call,
    /// sharing ICM's model cache directory with `FastEmbedder`.
    pub struct LocalReranker {
        model: Mutex<Option<TextRerank>>,
        model_code: &'static str,
    }

    impl fmt::Debug for LocalReranker {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("LocalReranker")
                .field("model_code", &self.model_code)
                .finish()
        }
    }

    impl LocalReranker {
        /// Create a reranker using [`DEFAULT_RERANKER_MODEL`].
        pub fn try_default() -> IcmResult<Self> {
            Self::try_with_model(DEFAULT_RERANKER_MODEL)
        }

        /// Create a reranker for `spec` (short alias or HuggingFace model code),
        /// validating the model name upfront before any download or ONNX init.
        pub fn try_with_model(spec: &str) -> IcmResult<Self> {
            let model_code = canonical_reranker_model(spec)?;
            let _ = resolve_reranker_model(model_code)?;
            Ok(Self {
                model: Mutex::new(None),
                model_code,
            })
        }

        /// Canonical HuggingFace model code selected for this reranker.
        pub fn model_code(&self) -> &'static str {
            self.model_code
        }

        /// Pre-download `spec` into ICM's shared model cache directory.
        ///
        /// Pass `show_progress = false` when invoked from a TUI so `indicatif`
        /// progress bars do not write over the alternate screen.
        pub fn download_model(spec: &str, show_progress: bool) -> IcmResult<()> {
            let model_code = canonical_reranker_model(spec)?;
            let rerank_model = resolve_reranker_model(model_code)?;
            let cache = cache_dir();
            std::fs::create_dir_all(&cache)
                .and_then(|()| cachedir::ensure_tag(&cache))
                .unwrap_or_else(|e| tracing::warn!("could not tag cache dir: {e}"));
            #[cfg(feature = "embeddings-dynamic")]
            if !crate::fastembed_embedder::onnxruntime_dylib_available() {
                return Err(IcmError::Embedding(
                    "onnxruntime runtime not found for this load-dynamic build; \
                     run `icm embeddings download` (or set ORT_DYLIB_PATH) first"
                        .to_string(),
                ));
            }
            let _ = TextRerank::try_new(
                RerankInitOptions::new(rerank_model)
                    .with_cache_dir(cache)
                    .with_show_download_progress(show_progress),
            )
            .map_err(|e| {
                IcmError::Embedding(format!(
                    "failed to download local reranker model {model_code}: {}",
                    format_error_chain(&e)
                ))
            })?;
            Ok(())
        }

        fn with_loaded_model<R>(
            &self,
            f: impl FnOnce(&mut TextRerank) -> IcmResult<R>,
        ) -> IcmResult<R> {
            let mut guard = self
                .model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.is_none() {
                let rerank_model = resolve_reranker_model(self.model_code)?;
                let cache = cache_dir();
                std::fs::create_dir_all(&cache)
                    .and_then(|()| cachedir::ensure_tag(&cache))
                    .unwrap_or_else(|e| tracing::warn!("could not tag cache dir: {e}"));
                #[cfg(feature = "embeddings-dynamic")]
                if !crate::fastembed_embedder::onnxruntime_dylib_available() {
                    return Err(IcmError::Embedding(
                        "onnxruntime runtime not found for this load-dynamic build; \
                         install onnxruntime (or set ORT_DYLIB_PATH), or disable \
                         [recall] reranker"
                            .to_string(),
                    ));
                }
                let model = TextRerank::try_new(
                    RerankInitOptions::new(rerank_model)
                        .with_cache_dir(cache)
                        .with_show_download_progress(true),
                )
                .map_err(|e| {
                    IcmError::Embedding(format!(
                        "failed to init local reranker model {}: {}",
                        self.model_code,
                        format_error_chain(&e)
                    ))
                })?;
                *guard = Some(model);
            }
            let model = guard.as_mut().ok_or_else(|| {
                IcmError::Embedding("local reranker model failed to initialize".to_string())
            })?;
            f(model)
        }

        /// Score `documents` against `query`, returning probabilities in `[0.0, 1.0]`
        /// in the original document order.
        pub fn score(&self, query: &str, documents: &[&str]) -> IcmResult<Vec<f32>> {
            if documents.is_empty() {
                return Ok(Vec::new());
            }
            self.with_loaded_model(|model| {
                let results = model.rerank(query, documents, false, None).map_err(|e| {
                    IcmError::Embedding(format!(
                        "local reranker inference failed: {}",
                        format_error_chain(&e)
                    ))
                })?;
                let pairs: Vec<(usize, f32)> =
                    results.into_iter().map(|r| (r.index, r.score)).collect();
                reorder_scores(documents.len(), &pairs)
            })
        }
    }
}

#[cfg(feature = "embeddings")]
pub use runner::LocalReranker;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_reranker_model_resolves_aliases_and_hf_codes_case_insensitively() {
        let cases = [
            ("bge-v2-m3", "rozgo/bge-reranker-v2-m3"),
            ("BGE-V2-M3", "rozgo/bge-reranker-v2-m3"),
            ("bge-reranker-v2-m3", "rozgo/bge-reranker-v2-m3"),
            ("rozgo/bge-reranker-v2-m3", "rozgo/bge-reranker-v2-m3"),
            ("BAAI/bge-reranker-v2-m3", "rozgo/bge-reranker-v2-m3"),
            ("  baai/bge-reranker-v2-m3  ", "rozgo/bge-reranker-v2-m3"),
            ("bge-base", "BAAI/bge-reranker-base"),
            ("bge-reranker-base", "BAAI/bge-reranker-base"),
            ("BAAI/bge-reranker-base", "BAAI/bge-reranker-base"),
            ("baai/bge-reranker-base", "BAAI/bge-reranker-base"),
            (
                "jina-v2-multilingual",
                "jinaai/jina-reranker-v2-base-multilingual",
            ),
            (
                "jina-reranker-v2-base-multilingual",
                "jinaai/jina-reranker-v2-base-multilingual",
            ),
            (
                "JINAAI/Jina-Reranker-V2-Base-Multilingual",
                "jinaai/jina-reranker-v2-base-multilingual",
            ),
            ("jina-v1-turbo", "jinaai/jina-reranker-v1-turbo-en"),
            (
                "jina-reranker-v1-turbo-en",
                "jinaai/jina-reranker-v1-turbo-en",
            ),
            (
                "jinaai/jina-reranker-v1-turbo-en",
                "jinaai/jina-reranker-v1-turbo-en",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(
                canonical_reranker_model(input).unwrap(),
                expected,
                "input {input:?}"
            );
        }
        assert_eq!(
            canonical_reranker_model(DEFAULT_RERANKER_MODEL).unwrap(),
            DEFAULT_RERANKER_MODEL
        );
    }

    #[test]
    fn canonical_reranker_model_rejects_unknown_spec_with_supported_list() {
        for bad in ["", "unknown-model", "cross-encoder/ms-marco"] {
            let err = canonical_reranker_model(bad).unwrap_err().to_string();
            assert!(err.contains("bge-v2-m3"), "{bad}: {err}");
            assert!(err.contains("bge-base"), "{bad}: {err}");
            assert!(err.contains("jina-v2-multilingual"), "{bad}: {err}");
            assert!(err.contains("jina-v1-turbo"), "{bad}: {err}");
        }
    }

    #[test]
    fn logit_to_prob_handles_zero_extremes_nan_and_is_monotonic() {
        assert!((logit_to_prob(0.0) - 0.5).abs() < 1e-6);
        assert_eq!(logit_to_prob(f32::INFINITY), 1.0);
        assert_eq!(logit_to_prob(f32::NEG_INFINITY), 0.0);

        let nan_prob = logit_to_prob(f32::NAN);
        assert!(nan_prob.is_finite());
        assert!((0.0..=1.0).contains(&nan_prob));
        let neg_nan_prob = logit_to_prob(-f32::NAN);
        assert!(neg_nan_prob.is_finite());
        assert!((0.0..=1.0).contains(&neg_nan_prob));

        let samples = [-100.0_f32, -10.0, -2.0, -0.5, 0.0, 0.5, 2.0, 10.0, 100.0];
        let probs: Vec<f32> = samples.iter().map(|&x| logit_to_prob(x)).collect();
        for &p in &probs {
            assert!(p.is_finite() && (0.0..=1.0).contains(&p), "prob={p}");
        }
        for window in probs.windows(2) {
            assert!(
                window[0] <= window[1],
                "expected monotonic sigmoid: {} > {}",
                window[0],
                window[1]
            );
        }
        assert!(logit_to_prob(-2.0) < logit_to_prob(0.0));
        assert!(logit_to_prob(0.0) < logit_to_prob(2.0));
    }

    #[test]
    fn reorder_scores_restores_document_order_with_probabilities() {
        // Empty input succeeds with empty output.
        assert!(reorder_scores(0, &[]).unwrap().is_empty());

        // Typical fastembed output: sorted descending by logit, indices out of order.
        let scores = reorder_scores(3, &[(2, 4.0), (0, 0.0), (1, -4.0)]).unwrap();
        assert_eq!(scores.len(), 3);
        assert!((scores[0] - 0.5).abs() < 1e-6);
        assert!(scores[2] > scores[0]);
        assert!(scores[0] > scores[1]);
        assert!((scores[2] - logit_to_prob(4.0)).abs() < 1e-6);
        assert!((scores[1] - logit_to_prob(-4.0)).abs() < 1e-6);
    }

    #[test]
    fn reorder_scores_rejects_mismatched_out_of_range_and_duplicate_indices() {
        // Missing index / short count.
        assert!(reorder_scores(2, &[(0, 1.0)]).is_err());
        // Extra count.
        assert!(reorder_scores(1, &[(0, 1.0), (1, 0.5)]).is_err());
        // Duplicate index (which also leaves index 1 missing).
        assert!(reorder_scores(2, &[(0, 1.0), (0, 2.0)]).is_err());
        // Out-of-range index.
        assert!(reorder_scores(2, &[(0, 1.0), (2, 0.5)]).is_err());
    }

    #[cfg(feature = "embeddings")]
    #[test]
    fn local_reranker_validates_models_and_handles_empty_docs_without_loading() {
        let default_reranker = LocalReranker::try_default().unwrap();
        assert_eq!(default_reranker.model_code(), DEFAULT_RERANKER_MODEL);
        assert!(default_reranker.score("query", &[]).unwrap().is_empty());

        for (alias, expected) in [
            ("bge-v2-m3", "rozgo/bge-reranker-v2-m3"),
            ("bge-base", "BAAI/bge-reranker-base"),
            (
                "jina-v2-multilingual",
                "jinaai/jina-reranker-v2-base-multilingual",
            ),
            ("jina-v1-turbo", "jinaai/jina-reranker-v1-turbo-en"),
        ] {
            let r = LocalReranker::try_with_model(alias).unwrap();
            assert_eq!(r.model_code(), expected);
        }

        assert!(LocalReranker::try_with_model("does-not-exist").is_err());
    }
}
