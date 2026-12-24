//! CLI wrapper and compaction hook integration for [`icm_core::compressor`].
//!
//! Keeps mode resolution, stdin reading, and graceful fallback logic separate
//! from `main.rs`. Every error path returns `Result` (never panics), and the
//! hook helper [`compress_for_compact`] always degrades to the original text
//! so a misconfigured or unavailable model can never break `icm hook compact`.

use std::borrow::Cow;
use std::io::Read;

use anyhow::{Context, Result, bail};
use icm_core::{
    CompressionOptions, CompressionOutput, HeuristicCompressor, canonical_compressor_model,
};

use crate::config::CompressionConfig;

/// Parsed `[compression] mode` / `--mode` directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompressionMode {
    /// Disabled (passthrough).
    Off,
    /// Zero-dependency heuristic extractive compressor.
    Heuristic,
    /// Local LLMLingua-2 ONNX token-classification model (optional model spec,
    /// `None` = [`icm_core::DEFAULT_COMPRESSOR_MODEL`]).
    Onnx(Option<String>),
    /// Prefer local ONNX when compiled with `embeddings` (degrading gracefully
    /// to heuristic on failure), otherwise run heuristic directly.
    Auto,
}

/// Parse a user-supplied mode string (`"off"`, `"heuristic"`, `"auto"`,
/// `"onnx"`, or `"onnx:<model>"`), validating any explicit ONNX model spec
/// upfront via [`canonical_compressor_model`].
pub fn parse_mode(raw: &str) -> Result<CompressionMode> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty() || lower == "off" || lower == "none" {
        return Ok(CompressionMode::Off);
    }
    if lower == "heuristic" || lower == "fast" {
        return Ok(CompressionMode::Heuristic);
    }
    if lower == "auto" {
        return Ok(CompressionMode::Auto);
    }
    if lower == "onnx" || lower == "local" {
        return Ok(CompressionMode::Onnx(None));
    }
    if let Some(rest) = trimmed
        .strip_prefix("onnx:")
        .or_else(|| trimmed.strip_prefix("ONNX:"))
        .or_else(|| trimmed.strip_prefix("local:"))
        .or_else(|| trimmed.strip_prefix("LOCAL:"))
    {
        let model = rest.trim();
        let _ = canonical_compressor_model(model).map_err(|e| anyhow::anyhow!("{e}"))?;
        return Ok(CompressionMode::Onnx(Some(model.to_string())));
    }
    bail!(
        "unknown compression mode {raw:?}; expected \"off\", \"heuristic\", \"auto\", \
         \"onnx\", or \"onnx:<model>\""
    );
}

/// Build [`CompressionOptions`] from `[compression]` config plus optional CLI
/// overrides.
pub fn options_from_config(
    cfg: &CompressionConfig,
    ratio_override: Option<f32>,
    min_chars_override: Option<usize>,
) -> CompressionOptions {
    CompressionOptions {
        target_ratio: ratio_override.unwrap_or(cfg.target_ratio),
        preserve_code_blocks: cfg.preserve_code_blocks,
        preserve_structured_lines: cfg.preserve_structured_lines,
        min_chars: min_chars_override.unwrap_or(cfg.min_chars),
    }
}

/// Run extractive compression on `text` according to `mode_spec` and `opts`.
pub fn compress_text(
    text: &str,
    mode_spec: &str,
    opts: &CompressionOptions,
) -> Result<CompressionOutput> {
    match parse_mode(mode_spec)? {
        CompressionMode::Off => Ok(CompressionOutput {
            text: text.to_string(),
            stats: icm_core::CompressionStats {
                input_chars: text.chars().count(),
                output_chars: text.chars().count(),
                input_tokens_est: icm_core::estimate_tokens(text),
                output_tokens_est: icm_core::estimate_tokens(text),
                backend: "passthrough",
            },
        }),
        CompressionMode::Heuristic => Ok(HeuristicCompressor.compress(text, opts)),
        CompressionMode::Onnx(model_opt) => run_onnx_or_fallback(text, model_opt.as_deref(), opts),
        CompressionMode::Auto => {
            #[cfg(feature = "embeddings")]
            {
                run_onnx_or_fallback(text, None, opts)
            }
            #[cfg(not(feature = "embeddings"))]
            {
                Ok(HeuristicCompressor.compress(text, opts))
            }
        }
    }
}

fn run_onnx_or_fallback(
    text: &str,
    model: Option<&str>,
    opts: &CompressionOptions,
) -> Result<CompressionOutput> {
    #[cfg(feature = "embeddings")]
    {
        let comp = match model {
            Some(spec) => icm_core::OnnxCompressor::try_with_model(spec),
            None => icm_core::OnnxCompressor::try_default(),
        }
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(comp.compress_or_fallback(text, opts))
    }
    #[cfg(not(feature = "embeddings"))]
    {
        let _ = model;
        tracing::warn!(
            "icm was built without the `embeddings` feature; falling back to heuristic compressor"
        );
        let mut out = HeuristicCompressor.compress(text, opts);
        if out.stats.backend == "heuristic" {
            out.stats.backend = "heuristic-fallback";
        }
        Ok(out)
    }
}

/// Optional compression hook called by `icm hook compact` (PreCompact).
///
/// No-op when `[compression] mode = "off"` or `apply_on_compact = false`.
/// Never fails: any misconfiguration or runtime error logs a warning to stderr
/// and returns the original text untouched.
pub fn compress_for_compact<'a>(text: &'a str, cfg: &CompressionConfig) -> Cow<'a, str> {
    if !cfg.apply_on_compact {
        return Cow::Borrowed(text);
    }
    let trimmed_mode = cfg.mode.trim();
    if trimmed_mode.is_empty()
        || trimmed_mode.eq_ignore_ascii_case("off")
        || trimmed_mode.eq_ignore_ascii_case("none")
    {
        return Cow::Borrowed(text);
    }
    let opts = options_from_config(cfg, None, None);
    match compress_text(text, trimmed_mode, &opts) {
        Ok(out) if out.stats.backend != "passthrough" => Cow::Owned(out.text),
        Ok(_) => Cow::Borrowed(text),
        Err(e) => {
            eprintln!("[icm] pre-compact: compression skipped ({e})");
            Cow::Borrowed(text)
        }
    }
}

/// Execute `icm compress [TEXT] [--ratio R] [--mode M] [--min-chars N] [--stats]`.
pub fn cmd_compress(
    text: Option<String>,
    ratio: Option<f32>,
    mode: Option<String>,
    min_chars: Option<usize>,
    stats: bool,
    cfg: &CompressionConfig,
) -> Result<()> {
    let input = match text {
        Some(t) => t,
        None => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .context("reading stdin for `icm compress`")?;
            buf
        }
    };

    // Explicit `icm compress` invocation defaults to "auto" when config is "off"
    // so running the command works out of the box without editing config.toml.
    let effective_mode = match mode {
        Some(m) => m,
        None => {
            let cfg_mode = cfg.mode.trim();
            if cfg_mode.is_empty()
                || cfg_mode.eq_ignore_ascii_case("off")
                || cfg_mode.eq_ignore_ascii_case("none")
            {
                "auto".to_string()
            } else {
                cfg_mode.to_string()
            }
        }
    };

    // Direct CLI invocation defaults min_chars to 0 unless explicitly requested
    // so short snippets passed on the command line are still compressed.
    let effective_min_chars = min_chars.unwrap_or(0);
    let opts = options_from_config(cfg, ratio, Some(effective_min_chars));
    let out = compress_text(&input, &effective_mode, &opts)?;

    if out.text.ends_with('\n') {
        print!("{}", out.text);
    } else if !out.text.is_empty() {
        println!("{}", out.text);
    }

    if stats {
        let saved_pct = out.stats.saved_ratio() * 100.0;
        eprintln!(
            "[icm compress] backend={} chars={}->{} (-{:.1}%) tokens_est={}->{}",
            out.stats.backend,
            out.stats.input_chars,
            out.stats.output_chars,
            saved_pct,
            out.stats.input_tokens_est,
            out.stats.output_tokens_est
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mode_accepts_all_valid_variants_and_rejects_unknown() {
        assert_eq!(parse_mode("").unwrap(), CompressionMode::Off);
        assert_eq!(parse_mode("off").unwrap(), CompressionMode::Off);
        assert_eq!(parse_mode("heuristic").unwrap(), CompressionMode::Heuristic);
        assert_eq!(parse_mode("auto").unwrap(), CompressionMode::Auto);
        assert_eq!(parse_mode("onnx").unwrap(), CompressionMode::Onnx(None));
        assert_eq!(
            parse_mode("onnx:tinybert").unwrap(),
            CompressionMode::Onnx(Some("tinybert".to_string()))
        );
        assert_eq!(
            parse_mode("onnx:local:/tmp/llmlingua2").unwrap(),
            CompressionMode::Onnx(Some("local:/tmp/llmlingua2".to_string()))
        );
        assert!(parse_mode("onnx:not-a-valid-model").is_err());
        assert!(parse_mode("bogus").is_err());
    }

    #[test]
    fn compress_for_compact_is_noop_by_default_and_compresses_when_enabled() {
        let input = "We basically really just wanted to investigate why the build was failing very slowly on the developer machine when running the full test suite against crates/icm-core/src/compressor.rs and --no-default-features.";
        let default_cfg = CompressionConfig::default();
        assert_eq!(compress_for_compact(input, &default_cfg), input);

        let enabled_cfg = CompressionConfig {
            mode: "heuristic".into(),
            target_ratio: 0.5,
            min_chars: 50,
            apply_on_compact: true,
            ..CompressionConfig::default()
        };
        let compressed = compress_for_compact(input, &enabled_cfg);
        assert!(compressed.len() < input.len());
        assert!(compressed.contains("crates/icm-core/src/compressor.rs"));
        assert!(compressed.contains("--no-default-features"));
    }

    #[test]
    fn compress_for_compact_degrades_gracefully_on_bad_mode() {
        let input = "Keep this intact even if config is invalid.";
        let bad_cfg = CompressionConfig {
            mode: "invalid-mode".into(),
            min_chars: 1,
            apply_on_compact: true,
            ..CompressionConfig::default()
        };
        assert_eq!(compress_for_compact(input, &bad_cfg), input);
    }
}
