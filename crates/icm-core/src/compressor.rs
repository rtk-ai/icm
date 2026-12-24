//! Extractive context compressor: LLMLingua-2 ONNX token-classification model
//! with a zero-dependency heuristic fallback.
//!
//! Pure helpers ([`DEFAULT_COMPRESSOR_MODEL`], [`CompressorModelSpec`],
//! [`canonical_compressor_model`], [`CompressionOptions`], [`CompressionStats`],
//! [`CompressionOutput`], [`HeuristicCompressor`], [`softmax_keep_prob`],
//! [`select_words_by_scores`]) compile unconditionally so every build — including
//! musl / `--no-embeddings` — supports extractive compression and validates
//! `[compression]` configuration.
//!
//! When built with `embeddings`, [`OnnxCompressor`] runs a local LLMLingua-2
//! ONNX token-classification model via `ort` + `tokenizers` + `hf-hub`,
//! sharing ICM's model cache directory with `FastEmbedder` and degrading
//! gracefully to [`HeuristicCompressor`] via [`OnnxCompressor::compress_or_fallback`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::budget::estimate_tokens;
use crate::error::{IcmError, IcmResult};
use crate::local_reranker::logit_to_prob;

/// Default local LLMLingua-2 ONNX extractive compressor model (multilingual
/// mBERT, trained on MeetingBank, standard INT8 quantized ONNX).
pub const DEFAULT_COMPRESSOR_MODEL: &str =
    "atjsh/llmlingua-2-js-bert-base-multilingual-cased-meetingbank-onnx-v4";

/// Resolved target for [`OnnxCompressor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompressorModelSpec {
    /// HuggingFace repository ID (e.g. `owner/repo`).
    HuggingFace(String),
    /// Local directory containing `tokenizer.json` and an ONNX model file.
    LocalDir(PathBuf),
}

impl CompressorModelSpec {
    /// Human-readable display identifier for logging and diagnostics.
    pub fn display_name(&self) -> String {
        match self {
            Self::HuggingFace(id) => id.clone(),
            Self::LocalDir(path) => format!("local:{}", path.display()),
        }
    }
}

/// Resolve a user-supplied compressor model spec (short alias, HuggingFace
/// `owner/repo`, or `local:<dir>`) to a canonical [`CompressorModelSpec`].
pub fn canonical_compressor_model(spec: &str) -> IcmResult<CompressorModelSpec> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(IcmError::Config(format!(
            "empty compressor model spec; supported aliases: \
             llmlingua-2 ({DEFAULT_COMPRESSOR_MODEL}), \
             llmlingua-2-xlm-roberta, prompt-compressor-small, tinybert, \
             or `local:<dir>` / `<owner>/<repo>`"
        )));
    }

    if let Some(local_path) = trimmed
        .strip_prefix("local:")
        .or_else(|| trimmed.strip_prefix("LOCAL:"))
    {
        let path = local_path.trim();
        if path.is_empty() {
            return Err(IcmError::Config(
                "local compressor model spec requires a directory path (`local:<dir>`)".to_string(),
            ));
        }
        return Ok(CompressorModelSpec::LocalDir(PathBuf::from(path)));
    }

    match trimmed.to_ascii_lowercase().as_str() {
        "llmlingua-2"
        | "llmlingua-2-mbert"
        | "mbert"
        | "bert"
        | "atjsh/llmlingua-2-js-bert-base-multilingual-cased-meetingbank-onnx-v4" => Ok(
            CompressorModelSpec::HuggingFace(DEFAULT_COMPRESSOR_MODEL.to_string()),
        ),
        "llmlingua-2-xlm-roberta"
        | "xlm-roberta"
        | "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4" => {
            Ok(CompressorModelSpec::HuggingFace(
                "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4".to_string(),
            ))
        }
        "prompt-compressor-small" | "tamarillo/prompt-compressor-small" => Ok(
            CompressorModelSpec::HuggingFace("Tamarillo/prompt-compressor-small".to_string()),
        ),
        "tinybert" | "llmlingua-2-tinybert" | "atjsh/llmlingua-2-js-tinybert-meetingbank" => {
            Ok(CompressorModelSpec::HuggingFace(
                "atjsh/llmlingua-2-js-tinybert-meetingbank".to_string(),
            ))
        }
        _ => {
            if is_valid_hf_repo_id(trimmed) {
                Ok(CompressorModelSpec::HuggingFace(trimmed.to_string()))
            } else {
                Err(IcmError::Config(format!(
                    "unknown compressor model {spec:?}; supported aliases: \
                     llmlingua-2 ({DEFAULT_COMPRESSOR_MODEL}), \
                     llmlingua-2-xlm-roberta, prompt-compressor-small, tinybert, \
                     or `local:<dir>` / `<owner>/<repo>`"
                )))
            }
        }
    }
}

fn is_valid_hf_repo_id(s: &str) -> bool {
    let mut parts = s.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid_seg = |seg: &str| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && !seg.contains("..")
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    valid_seg(owner) && valid_seg(repo)
}

/// Options controlling extractive compression behavior.
#[derive(Debug, Clone)]
pub struct CompressionOptions {
    /// Fraction of tokens to keep in `[0.1, 1.0]` (default: `0.5`).
    pub target_ratio: f32,
    /// Keep fenced code blocks (` ``` `) verbatim (default: `true`).
    pub preserve_code_blocks: bool,
    /// Keep headings, error/panic lines, stack frames, and diff headers
    /// verbatim (default: `true`).
    pub preserve_structured_lines: bool,
    /// Inputs shorter than this many characters bypass compression unchanged
    /// (default: `400`).
    pub min_chars: usize,
}

impl Default for CompressionOptions {
    fn default() -> Self {
        Self {
            target_ratio: 0.5,
            preserve_code_blocks: true,
            preserve_structured_lines: true,
            min_chars: 400,
        }
    }
}

impl CompressionOptions {
    /// Effective target ratio clamped to `[0.1, 1.0]`, handling `NaN` safely.
    pub fn effective_ratio(&self) -> f32 {
        if self.target_ratio.is_nan() {
            0.5
        } else {
            self.target_ratio.clamp(0.1, 1.0)
        }
    }
}

/// Summary statistics for a single compression run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionStats {
    pub input_chars: usize,
    pub output_chars: usize,
    pub input_tokens_est: usize,
    pub output_tokens_est: usize,
    pub backend: &'static str,
}

impl CompressionStats {
    /// Fraction of characters removed in `[0.0, 1.0]` (or `0.0` if output
    /// didn't shrink or input was empty).
    pub fn saved_ratio(&self) -> f32 {
        if self.input_chars == 0 || self.output_chars >= self.input_chars {
            0.0
        } else {
            1.0 - (self.output_chars as f32 / self.input_chars as f32)
        }
    }

    pub(crate) fn compute(input: &str, output: &str, backend: &'static str) -> Self {
        Self {
            input_chars: input.chars().count(),
            output_chars: output.chars().count(),
            input_tokens_est: estimate_tokens(input),
            output_tokens_est: estimate_tokens(output),
            backend,
        }
    }
}

/// Compressed text alongside its summary metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionOutput {
    pub text: String,
    pub stats: CompressionStats,
}

/// Numerically stable 2-class softmax probability `P(class 1 = KEEP)` from
/// `(drop_logit, keep_logit)`.
///
/// `softmax([d, k])[1] = exp(k) / (exp(d) + exp(k)) = 1 / (1 + exp(d - k))`
/// which equals `sigmoid(k - d)`. Non-finite inputs never return `NaN`.
pub fn softmax_keep_prob(drop_logit: f32, keep_logit: f32) -> f32 {
    if drop_logit.is_nan() || keep_logit.is_nan() {
        return 0.5;
    }
    if drop_logit == keep_logit {
        return 0.5;
    }
    logit_to_prob(keep_logit - drop_logit)
}

/// Select words according to their `keep_probs` to meet `target_ratio`,
/// keeping every `protected[i]` word unconditionally and preserving original
/// word order.
pub fn select_words_by_scores(
    words: &[&str],
    keep_probs: &[f32],
    target_ratio: f32,
    protected: &[bool],
) -> String {
    if words.is_empty() {
        return String::new();
    }
    let ratio = if target_ratio.is_nan() {
        0.5
    } else {
        target_ratio.clamp(0.1, 1.0)
    };
    if ratio >= 0.999 {
        return words.join(" ");
    }

    let n = words.len();
    let target_count = ((n as f32) * ratio).ceil().max(1.0) as usize;
    let mut keep = vec![false; n];
    let mut kept_count = 0usize;

    for (i, slot) in keep.iter_mut().enumerate() {
        if protected.get(i).copied().unwrap_or(false) {
            *slot = true;
            kept_count += 1;
        }
    }

    if kept_count < target_count {
        let mut candidates: Vec<(usize, f32)> = (0..n)
            .filter(|&i| !keep[i])
            .map(|i| {
                let p = keep_probs.get(i).copied().unwrap_or(0.0);
                let safe_p = if p.is_nan() { 0.0 } else { p };
                (i, safe_p)
            })
            .collect();

        // Sort descending by keep probability, tie-breaking by original index
        // for deterministic output.
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let remaining = target_count - kept_count;
        for (idx, _) in candidates.into_iter().take(remaining) {
            keep[idx] = true;
        }
    }

    let mut out = String::new();
    for (i, &w) in words.iter().enumerate() {
        if keep[i] {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(w);
        }
    }
    out
}

/// Returns `true` when `tok` carries high-precision technical or semantic
/// information (paths, flags, identifiers, numbers, inline code, negations)
/// that extractive compression must never drop.
pub fn is_protected_token(tok: &str) -> bool {
    let stripped = tok.trim_matches([',', ';', '(', ')', '[', ']', '"']);
    if stripped.is_empty() {
        return false;
    }

    // Inline code (`foo`)
    if stripped.starts_with('`') || stripped.ends_with('`') {
        return true;
    }

    // CLI flags (--foo, -x)
    if stripped.starts_with("--") && stripped.len() > 2 {
        return true;
    }
    if stripped.starts_with('-')
        && stripped.len() == 2
        && stripped.as_bytes()[1].is_ascii_alphabetic()
    {
        return true;
    }

    // Any digit (versions, ports, error codes, line numbers, commit hashes)
    if stripped.bytes().any(|b| b.is_ascii_digit()) {
        return true;
    }

    // Paths, URLs, scoped identifiers, snake_case, issue refs (#123), mentions (@user)
    if stripped.contains('/')
        || stripped.contains('\\')
        || stripped.contains("::")
        || stripped.contains("->")
        || stripped.contains("=>")
        || stripped.contains('_')
        || stripped.starts_with('@')
        || stripped.starts_with('#')
    {
        return true;
    }

    // Dotted filenames / extensions (.rs, .toml, .py, .ts, .json, etc.)
    if let Some((_, ext)) = stripped.rsplit_once('.')
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "py"
                | "go"
                | "toml"
                | "json"
                | "yaml"
                | "yml"
                | "md"
                | "sql"
                | "sh"
                | "onnx"
                | "db"
                | "lock"
        )
    {
        return true;
    }

    // Preserve negation words so compression never flips polarity.
    matches!(
        stripped
            .trim_end_matches(['.', ':', '!', '?'])
            .to_ascii_lowercase()
            .as_str(),
        "not"
            | "never"
            | "no"
            | "none"
            | "without"
            | "don't"
            | "doesn't"
            | "didn't"
            | "won't"
            | "wouldn't"
            | "can't"
            | "cannot"
            | "mustn't"
            | "shouldn't"
            | "pas"
            | "jamais"
            | "sans"
            | "aucun"
            | "aucune"
            | "non"
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Segment {
    Verbatim(String),
    Compressible(String),
}

fn is_structured_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return true;
    }
    // Markdown headings, diff headers, stack traces, compiler/runtime errors.
    if trimmed.starts_with('#')
        || trimmed.starts_with("+++")
        || trimmed.starts_with("---")
        || trimmed.starts_with("@@")
        || trimmed.starts_with("diff --git")
        || trimmed.starts_with("at ")
        || trimmed.starts_with("Caused by:")
        || trimmed.starts_with("Traceback")
        || trimmed.starts_with("thread '")
        || trimmed.starts_with("error[")
        || trimmed.starts_with("error:")
        || trimmed.starts_with("Error:")
        || trimmed.starts_with("ERROR")
        || trimmed.starts_with("PANIC")
        || trimmed.starts_with("panic!")
        || trimmed.starts_with("FATAL")
        || trimmed.starts_with("warning:")
        || trimmed.starts_with("Warning:")
    {
        return true;
    }
    false
}

/// Split `text` into verbatim (protected) and compressible segments while
/// pruning repeated non-empty log lines.
fn split_segments(text: &str, opts: &CompressionOptions) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut in_fence = false;
    let mut fence_buf = String::new();
    let mut seen_long_lines: HashSet<String> = HashSet::new();

    for line in text.lines() {
        let trimmed = line.trim_start();
        if opts.preserve_code_blocks && trimmed.starts_with("```") {
            if !in_fence {
                in_fence = true;
                fence_buf.clear();
                fence_buf.push_str(line);
            } else {
                fence_buf.push('\n');
                fence_buf.push_str(line);
                segments.push(Segment::Verbatim(std::mem::take(&mut fence_buf)));
                in_fence = false;
            }
            continue;
        }

        if in_fence {
            fence_buf.push('\n');
            fence_buf.push_str(line);
            continue;
        }

        // Deduplicate repeated long log lines (>= 24 chars when normalized).
        let normalized = trimmed.to_string();
        if normalized.len() >= 24 && !seen_long_lines.insert(normalized) {
            continue;
        }

        if opts.preserve_structured_lines && is_structured_line(line) {
            segments.push(Segment::Verbatim(line.to_string()));
        } else {
            segments.push(Segment::Compressible(line.to_string()));
        }
    }

    // Unclosed fence at EOF: preserve verbatim rather than losing code.
    if in_fence && !fence_buf.is_empty() {
        segments.push(Segment::Verbatim(fence_buf));
    }

    segments
}

fn is_stopword(word: &str) -> bool {
    let clean = word
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_ascii_lowercase();
    matches!(
        clean.as_str(),
        // English filler / function words
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "if"
            | "then"
            | "else"
            | "of"
            | "in"
            | "on"
            | "at"
            | "to"
            | "for"
            | "with"
            | "by"
            | "from"
            | "as"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "this"
            | "that"
            | "these"
            | "those"
            | "it"
            | "its"
            | "we"
            | "our"
            | "you"
            | "your"
            | "they"
            | "their"
            | "he"
            | "she"
            | "very"
            | "really"
            | "just"
            | "actually"
            | "basically"
            | "simply"
            | "quite"
            | "some"
            | "any"
            | "so"
            | "into"
            | "about"
            | "also"
            | "well"
            | "please"
            // French filler / function words
            | "le"
            | "la"
            | "les"
            | "un"
            | "une"
            | "des"
            | "du"
            | "de"
            | "d"
            | "et"
            | "ou"
            | "mais"
            | "donc"
            | "car"
            | "dans"
            | "sur"
            | "sous"
            | "pour"
            | "par"
            | "avec"
            | "est"
            | "sont"
            | "ete"
            | "etre"
            | "avoir"
            | "ce"
            | "cet"
            | "cette"
            | "ces"
            | "qui"
            | "que"
            | "quoi"
            | "il"
            | "elle"
            | "nous"
            | "vous"
            | "ils"
            | "elles"
            | "très"
            | "tres"
            | "aussi"
            | "alors"
            | "enfin"
    )
}

fn heuristic_word_scores(words: &[&str], global_freq: &HashMap<String, usize>) -> Vec<f32> {
    words
        .iter()
        .map(|&w| {
            if is_protected_token(w) {
                return 1.0;
            }
            if is_stopword(w) {
                return 0.05;
            }
            let clean = w
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase();
            if clean.is_empty() {
                return 0.15;
            }
            let len_score = ((clean.chars().count().min(12)) as f32) / 12.0 * 0.45;
            let freq = global_freq.get(&clean).copied().unwrap_or(1) as f32;
            let rarity_score = (1.0 / freq.sqrt()) * 0.35;
            let camel_or_upper_bonus = if w.chars().skip(1).any(|c| c.is_uppercase())
                || (w.len() >= 2 && w.chars().all(|c| !c.is_lowercase()))
            {
                0.15
            } else {
                0.0
            };
            (0.10 + len_score + rarity_score + camel_or_upper_bonus).clamp(0.1, 0.95)
        })
        .collect()
}

fn passthrough_output(text: &str) -> CompressionOutput {
    CompressionOutput {
        text: text.to_string(),
        stats: CompressionStats::compute(text, text, "passthrough"),
    }
}

fn should_bypass(text: &str, opts: &CompressionOptions) -> bool {
    text.trim().is_empty()
        || text.chars().count() < opts.min_chars
        || opts.effective_ratio() >= 0.999
}

fn compress_segments_with<F>(
    text: &str,
    opts: &CompressionOptions,
    backend: &'static str,
    mut score_words: F,
) -> IcmResult<CompressionOutput>
where
    F: FnMut(&[&str]) -> IcmResult<Vec<f32>>,
{
    if should_bypass(text, opts) {
        return Ok(passthrough_output(text));
    }

    let segments = split_segments(text, opts);
    let ratio = opts.effective_ratio();
    let mut rendered: Vec<String> = Vec::with_capacity(segments.len());

    for seg in segments {
        match seg {
            Segment::Verbatim(s) => rendered.push(s),
            Segment::Compressible(line) => {
                let words: Vec<&str> = line.split_whitespace().collect();
                if words.is_empty() {
                    rendered.push(String::new());
                    continue;
                }
                let protected: Vec<bool> = words.iter().map(|w| is_protected_token(w)).collect();
                let scores = score_words(&words)?;
                // Preserve leading indentation for readability (e.g. bullets).
                let indent_len = line.len() - line.trim_start().len();
                let indent = &line[..indent_len];
                let kept = select_words_by_scores(&words, &scores, ratio, &protected);
                if indent.is_empty() {
                    rendered.push(kept);
                } else {
                    rendered.push(format!("{indent}{kept}"));
                }
            }
        }
    }

    let mut out = rendered.join("\n");
    if text.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    let stats = CompressionStats::compute(text, &out, backend);
    Ok(CompressionOutput { text: out, stats })
}

/// Zero-dependency heuristic extractive compressor.
///
/// Works on every platform (including musl and `--no-embeddings` builds) with
/// sub-millisecond latency: prunes duplicate log lines, protects fenced code
/// blocks / errors / flags / paths / numbers / negations, and drops low-density
/// filler words to meet `target_ratio`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicCompressor;

impl HeuristicCompressor {
    /// Compress `text` according to `opts`. Never fails.
    pub fn compress(&self, text: &str, opts: &CompressionOptions) -> CompressionOutput {
        if should_bypass(text, opts) {
            return passthrough_output(text);
        }

        let mut global_freq: HashMap<String, usize> = HashMap::new();
        for w in text.split_whitespace() {
            let clean = w
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase();
            if !clean.is_empty() {
                *global_freq.entry(clean).or_insert(0) += 1;
            }
        }

        // `score_words` never returns `Err`, so `unwrap_or_else` is unreachable
        // in practice while still honoring the zero-panic rule.
        compress_segments_with(text, opts, "heuristic", |words| {
            Ok(heuristic_word_scores(words, &global_freq))
        })
        .unwrap_or_else(|_| passthrough_output(text))
    }
}

#[cfg(feature = "embeddings")]
mod onnx {
    use std::fmt;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use hf_hub::api::sync::ApiBuilder;
    use ort::session::{Session, SessionInputValue};
    use ort::value::Tensor;
    use tokenizers::Tokenizer;

    use super::{
        CompressionOptions, CompressionOutput, CompressorModelSpec, DEFAULT_COMPRESSOR_MODEL,
        HeuristicCompressor, canonical_compressor_model, compress_segments_with, softmax_keep_prob,
    };
    use crate::error::{IcmError, IcmResult};
    use crate::fastembed_embedder::{cache_dir, format_error_chain};

    /// Maximum sequence length accepted by BERT / XLM-RoBERTa LLMLingua-2
    /// token-classification models.
    const MAX_SEQ_LEN: usize = 512;

    /// Initial word window size before checking subword expansion against
    /// [`MAX_SEQ_LEN`].
    const INITIAL_WORD_CHUNK: usize = 200;

    /// Candidate ONNX model paths inside a HuggingFace repo or local dir,
    /// ordered to prefer standard INT8 quantized weights first for faster CPU
    /// inference, then FP32/FP16/FP8 fallbacks for community exports.
    const ONNX_CANDIDATES: &[&str] = &[
        "onnx/model_quantized.onnx",
        "onnx/model_int8.onnx",
        "onnx/model.onnx",
        "onnx/model_fp16.onnx",
        "onnx/model_q4f16.onnx",
        "onnx/model_fp8.onnx",
        "model_quantized.onnx",
        "model_int8.onnx",
        "model.onnx",
    ];

    struct LoadedOnnxCompressor {
        session: Session,
        tokenizer: Tokenizer,
        has_token_type_ids: bool,
    }

    /// Local LLMLingua-2 ONNX extractive compressor backed by `ort` +
    /// `tokenizers` + `hf-hub`.
    ///
    /// Lazily downloads and loads the ONNX model and `tokenizer.json` on the
    /// first `compress()` call, sharing ICM's model cache directory with
    /// `FastEmbedder`.
    pub struct OnnxCompressor {
        spec: CompressorModelSpec,
        loaded: Mutex<Option<LoadedOnnxCompressor>>,
    }

    impl fmt::Debug for OnnxCompressor {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("OnnxCompressor")
                .field("spec", &self.spec)
                .finish()
        }
    }

    impl OnnxCompressor {
        /// Create a compressor using [`DEFAULT_COMPRESSOR_MODEL`].
        pub fn try_default() -> IcmResult<Self> {
            Self::try_with_model(DEFAULT_COMPRESSOR_MODEL)
        }

        /// Create a compressor for `spec` (short alias, HuggingFace
        /// `owner/repo`, or `local:<dir>`), validating the spec upfront before
        /// any download or ONNX session initialization.
        pub fn try_with_model(spec: &str) -> IcmResult<Self> {
            let resolved = canonical_compressor_model(spec)?;
            Ok(Self {
                spec: resolved,
                loaded: Mutex::new(None),
            })
        }

        /// Resolved model specification for this compressor.
        pub fn spec(&self) -> &CompressorModelSpec {
            &self.spec
        }

        /// Pre-download `spec` (`tokenizer.json` + ONNX weights) into ICM's
        /// shared model cache directory without initializing an ONNX session.
        ///
        /// Pass `show_progress = false` when invoked from a TUI so `indicatif`
        /// progress bars do not write over the alternate screen.
        pub fn download_model(spec: &str, show_progress: bool) -> IcmResult<()> {
            let resolved = canonical_compressor_model(spec)?;
            let _ = resolve_model_files(&resolved, show_progress)?;
            Ok(())
        }

        /// Compress `text` using the ONNX token-classification model.
        pub fn compress(
            &self,
            text: &str,
            opts: &CompressionOptions,
        ) -> IcmResult<CompressionOutput> {
            if super::should_bypass(text, opts) {
                return Ok(super::passthrough_output(text));
            }
            self.with_loaded(|loaded| {
                compress_segments_with(text, opts, "onnx", |words| loaded.score_words(words))
            })
        }

        /// Compress `text` using ONNX, falling back to [`HeuristicCompressor`]
        /// if the runtime, model download, or inference fails.
        pub fn compress_or_fallback(
            &self,
            text: &str,
            opts: &CompressionOptions,
        ) -> CompressionOutput {
            match self.compress(text, opts) {
                Ok(out) => out,
                Err(err) => {
                    tracing::warn!(
                        "ONNX compressor ({}) failed, falling back to heuristic: {err}",
                        self.spec.display_name()
                    );
                    let mut fallback = HeuristicCompressor.compress(text, opts);
                    if fallback.stats.backend == "heuristic" {
                        fallback.stats.backend = "heuristic-fallback";
                    }
                    fallback
                }
            }
        }

        fn with_loaded<R>(
            &self,
            f: impl FnOnce(&mut LoadedOnnxCompressor) -> IcmResult<R>,
        ) -> IcmResult<R> {
            let mut guard = self
                .loaded
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.is_none() {
                #[cfg(feature = "embeddings-dynamic")]
                if !crate::fastembed_embedder::onnxruntime_dylib_available() {
                    return Err(IcmError::Embedding(
                        "onnxruntime runtime not found for this load-dynamic build; \
                         install onnxruntime (or set ORT_DYLIB_PATH), or use \
                         [compression] mode = \"heuristic\""
                            .to_string(),
                    ));
                }

                let (tokenizer_path, model_path) = resolve_model_files(&self.spec, true)?;
                let tokenizer = Tokenizer::from_file(&tokenizer_path).map_err(|e| {
                    IcmError::Embedding(format!(
                        "failed to load compressor tokenizer {}: {e}",
                        tokenizer_path.display()
                    ))
                })?;

                let session = Session::builder()
                    .and_then(|mut b| b.commit_from_file(&model_path))
                    .map_err(|e| {
                        IcmError::Embedding(format!(
                            "failed to init ONNX compressor session from {}: {}",
                            model_path.display(),
                            format_error_chain(&e)
                        ))
                    })?;

                let has_token_type_ids = session
                    .inputs()
                    .iter()
                    .any(|input| input.name() == "token_type_ids");

                *guard = Some(LoadedOnnxCompressor {
                    session,
                    tokenizer,
                    has_token_type_ids,
                });
            }

            let loaded = guard.as_mut().ok_or_else(|| {
                IcmError::Embedding("ONNX compressor failed to initialize".to_string())
            })?;
            f(loaded)
        }
    }

    fn resolve_model_files(
        spec: &CompressorModelSpec,
        show_progress: bool,
    ) -> IcmResult<(PathBuf, PathBuf)> {
        match spec {
            CompressorModelSpec::LocalDir(dir) => resolve_local_files(dir),
            CompressorModelSpec::HuggingFace(repo_id) => resolve_hf_files(repo_id, show_progress),
        }
    }

    fn resolve_local_files(dir: &Path) -> IcmResult<(PathBuf, PathBuf)> {
        let tokenizer_path = dir.join("tokenizer.json");
        if !tokenizer_path.is_file() {
            return Err(IcmError::Embedding(format!(
                "compressor tokenizer.json not found in {}",
                dir.display()
            )));
        }
        for candidate in ONNX_CANDIDATES {
            let p = dir.join(candidate);
            if p.is_file() {
                return Ok((tokenizer_path, p));
            }
        }
        Err(IcmError::Embedding(format!(
            "no ONNX model found in {} (checked {})",
            dir.display(),
            ONNX_CANDIDATES.join(", ")
        )))
    }

    fn resolve_hf_files(repo_id: &str, show_progress: bool) -> IcmResult<(PathBuf, PathBuf)> {
        let cache = cache_dir();
        std::fs::create_dir_all(&cache)
            .and_then(|()| cachedir::ensure_tag(&cache))
            .unwrap_or_else(|e| tracing::warn!("could not tag cache dir: {e}"));

        let api = ApiBuilder::new()
            .with_cache_dir(cache)
            .with_progress(show_progress)
            .build()
            .map_err(|e| {
                IcmError::Embedding(format!(
                    "failed to build hf-hub client for compressor {repo_id}: {}",
                    format_error_chain(&e)
                ))
            })?;
        let repo = api.model(repo_id.to_string());

        let tokenizer_path = repo.get("tokenizer.json").map_err(|e| {
            IcmError::Embedding(format!(
                "failed to fetch tokenizer.json for compressor {repo_id}: {}",
                format_error_chain(&e)
            ))
        })?;

        let mut last_err: Option<String> = None;
        for candidate in ONNX_CANDIDATES {
            match repo.get(candidate) {
                Ok(model_path) => return Ok((tokenizer_path, model_path)),
                Err(e) => {
                    last_err = Some(format!("{candidate}: {}", format_error_chain(&e)));
                }
            }
        }

        Err(IcmError::Embedding(format!(
            "failed to fetch ONNX weights for compressor {repo_id} (last error: {})",
            last_err.unwrap_or_else(|| "unknown error".to_string())
        )))
    }

    impl LoadedOnnxCompressor {
        fn score_words(&mut self, words: &[&str]) -> IcmResult<Vec<f32>> {
            if words.is_empty() {
                return Ok(Vec::new());
            }
            let mut all_scores = Vec::with_capacity(words.len());
            let mut start = 0usize;

            while start < words.len() {
                let mut chunk_len = (words.len() - start).min(INITIAL_WORD_CHUNK);
                let encoding = loop {
                    let slice = &words[start..start + chunk_len];
                    let enc = self.tokenizer.encode(slice, true).map_err(|e| {
                        IcmError::Embedding(format!("compressor tokenization failed: {e}"))
                    })?;
                    if enc.len() <= MAX_SEQ_LEN || chunk_len == 1 {
                        break enc;
                    }
                    chunk_len = (chunk_len / 2).max(1);
                };

                let chunk_scores = self.run_window(&encoding, chunk_len)?;
                all_scores.extend(chunk_scores);
                start += chunk_len;
            }

            Ok(all_scores)
        }

        fn run_window(
            &mut self,
            encoding: &tokenizers::Encoding,
            word_count: usize,
        ) -> IcmResult<Vec<f32>> {
            let seq_len = encoding.len().min(MAX_SEQ_LEN);
            if seq_len == 0 {
                return Ok(vec![0.5; word_count]);
            }

            let input_ids: Vec<i64> = encoding.get_ids()[..seq_len]
                .iter()
                .map(|&id| i64::from(id))
                .collect();
            let attention_mask: Vec<i64> = encoding.get_attention_mask()[..seq_len]
                .iter()
                .map(|&m| i64::from(m))
                .collect();

            let mut inputs: Vec<(&str, SessionInputValue<'_>)> = Vec::with_capacity(3);
            let ids_tensor = Tensor::from_array(([1usize, seq_len], input_ids)).map_err(|e| {
                IcmError::Embedding(format!("failed to build input_ids tensor: {e}"))
            })?;
            let mask_tensor =
                Tensor::from_array(([1usize, seq_len], attention_mask)).map_err(|e| {
                    IcmError::Embedding(format!("failed to build attention_mask tensor: {e}"))
                })?;
            inputs.push(("input_ids", ids_tensor.into()));
            inputs.push(("attention_mask", mask_tensor.into()));

            if self.has_token_type_ids {
                let type_ids: Vec<i64> = encoding.get_type_ids()[..seq_len]
                    .iter()
                    .map(|&t| i64::from(t))
                    .collect();
                let type_tensor =
                    Tensor::from_array(([1usize, seq_len], type_ids)).map_err(|e| {
                        IcmError::Embedding(format!("failed to build token_type_ids tensor: {e}"))
                    })?;
                inputs.push(("token_type_ids", type_tensor.into()));
            }

            let outputs = self.session.run(inputs).map_err(|e| {
                IcmError::Embedding(format!(
                    "ONNX compressor inference failed: {}",
                    format_error_chain(&e)
                ))
            })?;

            let first_output;
            let logits_val = if let Some(v) = outputs.get("logits") {
                v
            } else {
                first_output = outputs.iter().next().map(|(_, v)| v).ok_or_else(|| {
                    IcmError::Embedding("ONNX compressor returned no output tensors".to_string())
                })?;
                &*first_output
            };

            let (shape, data) = logits_val.try_extract_tensor::<f32>().map_err(|e| {
                IcmError::Embedding(format!("failed to extract compressor logits: {e}"))
            })?;

            if shape.len() != 3 || shape[0] < 1 || shape[2] < 2 {
                return Err(IcmError::Embedding(format!(
                    "unexpected compressor logits shape {shape:?}; expected [1, seq_len, >=2]"
                )));
            }
            let out_seq = usize::try_from(shape[1]).unwrap_or(0).min(seq_len);
            let num_classes = usize::try_from(shape[2]).unwrap_or(2);

            let mut sums = vec![0.0_f32; word_count];
            let mut counts = vec![0usize; word_count];
            let word_ids = encoding.get_word_ids();

            for (tok_idx, word_id_opt) in word_ids.iter().take(out_seq).enumerate() {
                let Some(word_id) = word_id_opt else {
                    continue;
                };
                let w = *word_id as usize;
                if w >= word_count {
                    continue;
                }
                let base = tok_idx * num_classes;
                let (Some(&drop_logit), Some(&keep_logit)) = (data.get(base), data.get(base + 1))
                else {
                    continue;
                };
                sums[w] += softmax_keep_prob(drop_logit, keep_logit);
                counts[w] += 1;
            }

            Ok(sums
                .into_iter()
                .zip(counts)
                .map(|(sum, count)| if count > 0 { sum / count as f32 } else { 0.5 })
                .collect())
        }
    }
}

#[cfg(feature = "embeddings")]
pub use onnx::OnnxCompressor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_compressor_model_resolves_aliases_custom_and_local() {
        assert_eq!(
            canonical_compressor_model("llmlingua-2").unwrap(),
            CompressorModelSpec::HuggingFace(DEFAULT_COMPRESSOR_MODEL.to_string())
        );
        assert_eq!(
            canonical_compressor_model("  MBERT ").unwrap(),
            CompressorModelSpec::HuggingFace(DEFAULT_COMPRESSOR_MODEL.to_string())
        );
        assert_eq!(
            canonical_compressor_model("xlm-roberta").unwrap(),
            CompressorModelSpec::HuggingFace(
                "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4".to_string()
            )
        );
        assert_eq!(
            canonical_compressor_model("prompt-compressor-small").unwrap(),
            CompressorModelSpec::HuggingFace("Tamarillo/prompt-compressor-small".to_string())
        );
        assert_eq!(
            canonical_compressor_model("tinybert").unwrap(),
            CompressorModelSpec::HuggingFace(
                "atjsh/llmlingua-2-js-tinybert-meetingbank".to_string()
            )
        );
        assert_eq!(
            canonical_compressor_model("my-org/custom-compressor-onnx").unwrap(),
            CompressorModelSpec::HuggingFace("my-org/custom-compressor-onnx".to_string())
        );
        assert_eq!(
            canonical_compressor_model("local:/opt/models/llmlingua2").unwrap(),
            CompressorModelSpec::LocalDir(PathBuf::from("/opt/models/llmlingua2"))
        );
    }

    #[test]
    fn canonical_compressor_model_rejects_invalid_specs() {
        for bad in [
            "",
            "   ",
            "local:",
            "invalid-single-token",
            "../evil/repo",
            "a/b/c",
        ] {
            assert!(
                canonical_compressor_model(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn softmax_keep_prob_is_stable_and_bounded() {
        assert!((softmax_keep_prob(0.0, 0.0) - 0.5).abs() < 1e-6);
        assert!(softmax_keep_prob(-5.0, 5.0) > 0.99);
        assert!(softmax_keep_prob(5.0, -5.0) < 0.01);
        assert!((softmax_keep_prob(1000.0, 1000.0) - 0.5).abs() < 1e-6);
        assert!((softmax_keep_prob(f32::NAN, 1.0) - 0.5).abs() < 1e-6);
        assert!((softmax_keep_prob(1.0, f32::NAN) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn select_words_by_scores_preserves_order_and_protected_words() {
        let words = ["the", "user", "must", "not", "edit", "Cargo.toml", "today"];
        let probs = [0.05, 0.4, 0.2, 0.1, 0.8, 0.1, 0.3];
        let protected = [false, false, false, true, false, true, false];

        // 7 * 0.5 = 3.5 -> ceil = 4 words: 2 protected ("not", "Cargo.toml") + top 2 ("edit", "user")
        let kept = select_words_by_scores(&words, &probs, 0.5, &protected);
        assert_eq!(kept, "user not edit Cargo.toml");
    }

    #[test]
    fn heuristic_compressor_preserves_code_blocks_errors_flags_and_shrinks_prose() {
        let input = "\
# Build investigation
We basically really just wanted to investigate why the build was failing very slowly on the developer machine when running the test suite.
error[E0308]: mismatched types in crates/icm-core/src/compressor.rs:42
```rust
fn must_stay_intact() -> usize {
    42
}
```
Please do not remove --no-default-features or crates/icm-cli/Cargo.toml from the verification step because it is really very important for the local environment.
Repeating log line from cargo test worker output...
Repeating log line from cargo test worker output...
Repeating log line from cargo test worker output...
";
        let opts = CompressionOptions {
            target_ratio: 0.5,
            preserve_code_blocks: true,
            preserve_structured_lines: true,
            min_chars: 100,
        };
        let out = HeuristicCompressor.compress(input, &opts);
        assert_eq!(out.stats.backend, "heuristic");
        assert!(
            out.stats.output_chars < out.stats.input_chars,
            "expected shrink: {} -> {}",
            out.stats.input_chars,
            out.stats.output_chars
        );
        assert!(out.text.contains("# Build investigation"));
        assert!(out.text.contains("error[E0308]: mismatched types"));
        assert!(
            out.text
                .contains("fn must_stay_intact() -> usize {\n    42\n}")
        );
        assert!(out.text.contains("not"));
        assert!(out.text.contains("--no-default-features"));
        assert!(out.text.contains("crates/icm-cli/Cargo.toml"));
        // Repeated log line is deduplicated to a single surviving line before word selection.
        assert_eq!(out.text.matches("worker").count(), 1);
        assert!(out.text.lines().count() < input.lines().count());
    }

    #[test]
    fn short_text_bypasses_compression() {
        let short = "Short note.";
        let out = HeuristicCompressor.compress(short, &CompressionOptions::default());
        assert_eq!(out.text, short);
        assert_eq!(out.stats.backend, "passthrough");
        assert_eq!(out.stats.saved_ratio(), 0.0);
    }

    #[cfg(feature = "embeddings")]
    #[test]
    fn onnx_compressor_validates_specs_and_bypasses_short_text_without_loading() {
        let comp = OnnxCompressor::try_default().unwrap();
        assert_eq!(
            comp.spec(),
            &CompressorModelSpec::HuggingFace(DEFAULT_COMPRESSOR_MODEL.to_string())
        );
        let short = OnnxCompressor::try_with_model("tinybert")
            .unwrap()
            .compress("too short", &CompressionOptions::default())
            .unwrap();
        assert_eq!(short.stats.backend, "passthrough");
        assert!(OnnxCompressor::try_with_model("bad-model-name").is_err());

        // Missing local dir gracefully falls back to heuristic when using compress_or_fallback.
        let missing =
            OnnxCompressor::try_with_model("local:/nonexistent/icm-compressor-dir").unwrap();
        let long_text = "This is a deliberately verbose sentence with many filler words that should definitely be compressed down by the fallback heuristic compressor when the local ONNX model directory does not exist on disk at all.";
        let fallback = missing.compress_or_fallback(
            long_text,
            &CompressionOptions {
                min_chars: 50,
                target_ratio: 0.5,
                ..CompressionOptions::default()
            },
        );
        assert_eq!(fallback.stats.backend, "heuristic-fallback");
        assert!(fallback.stats.output_chars < fallback.stats.input_chars);
    }
}
