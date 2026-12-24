//! Local ONNX model catalog, cache inspector, CLI (`icm models`), and
//! interactive TUI manager (both standalone `icm models --tui` and the
//! `Models` tab in `icm dashboard`).
//!
//! Covers all three local model families used by ICM:
//! - **Embeddings** (`FastEmbedder`, `[embeddings] model`)
//! - **Rerankers** (`LocalReranker`, `[recall] reranker = "local:<alias>"`)
//! - **Compressors** (`OnnxCompressor`, `[compression] mode = "onnx:<alias>"`)

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use directories::ProjectDirs;

use crate::config::{self, Config};

/// Subcommands under `icm models`.
#[derive(Subcommand, Debug, Clone)]
pub enum ModelsAction {
    /// List available and locally downloaded models across all categories.
    List {
        /// Filter by category: embeddings | reranker | compressor.
        #[arg(long)]
        category: Option<String>,
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download a model into ICM's local cache by alias or HuggingFace repo ID.
    Download {
        /// Model alias (e.g. `llmlingua-2`, `bge-v2-m3`, `e5-large`) or HF repo ID.
        model: String,
    },
    /// Set a model as active in `config.toml` (and optionally download it first).
    Use {
        /// Model alias or HuggingFace repo ID.
        model: String,
        /// Also download the model immediately if not cached yet.
        #[arg(long)]
        download: bool,
    },
    /// Remove a cached model directory from disk to reclaim space.
    Remove {
        /// Model alias or HuggingFace repo ID.
        model: String,
    },
}

/// Functional category of a local ONNX model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelCategory {
    Embedding,
    Reranker,
    Compressor,
    Other,
}

impl ModelCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Embedding => "Embedding",
            Self::Reranker => "Reranker",
            Self::Compressor => "Compressor",
            Self::Other => "Cached",
        }
    }

    pub fn parse_filter(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "embedding" | "embeddings" | "embed" => Ok(Self::Embedding),
            "reranker" | "rerankers" | "rerank" => Ok(Self::Reranker),
            "compressor" | "compressors" | "compress" | "compression" => Ok(Self::Compressor),
            _ => bail!(
                "unknown model category {raw:?}; expected \"embeddings\", \"reranker\", or \"compressor\""
            ),
        }
    }
}

/// On-disk status of a model in ICM's cache directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum ModelStatus {
    /// At least one `.onnx` weight file exists in the cached snapshot.
    Installed { bytes: u64 },
    /// Cache folder exists (e.g. only `tokenizer.json` or interrupted transfer),
    /// but no `.onnx` file was found.
    Partial { bytes: u64 },
    /// Not present in the local cache directory.
    Available,
}

impl ModelStatus {
    pub fn is_installed(self) -> bool {
        matches!(self, Self::Installed { .. })
    }

    pub fn bytes_on_disk(self) -> u64 {
        match self {
            Self::Installed { bytes } | Self::Partial { bytes } => bytes,
            Self::Available => 0,
        }
    }
}

/// Hardware / execution profile for a local ONNX model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareProfile {
    /// Runs very fast on any CPU (< 30ms typical).
    CpuFast,
    /// Comfortable on modern CPUs (Apple Silicon / x86 AVX2).
    CpuOk,
    /// Usable on CPU, noticeably faster with GPU (CoreML / CUDA).
    CpuOrGpu,
    /// Heavy model (~2 GB+); GPU strongly recommended for low latency.
    GpuRecommended,
}

impl HardwareProfile {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::CpuFast => "CPU fast",
            Self::CpuOk => "CPU ok",
            Self::CpuOrGpu => "CPU/GPU",
            Self::GpuRecommended => "GPU rec.",
        }
    }

    pub fn detail_label(self) -> &'static str {
        match self {
            Self::CpuFast => "CPU: fast (any machine) | GPU: optional",
            Self::CpuOk => "CPU: good (M-series / AVX2) | GPU: optional",
            Self::CpuOrGpu => "CPU: moderate | GPU: recommended (CoreML/CUDA)",
            Self::GpuRecommended => "CPU: slow | GPU: strongly recommended",
        }
    }
}

/// Format a 1..=5 quality rating as stars (`★★★★☆`).
pub fn format_quality_stars(rating: u8) -> String {
    let clamped = rating.min(5) as usize;
    format!("{}{}", "★".repeat(clamped), "☆".repeat(5 - clamped))
}

/// A catalog entry enriched with live cache status and active-config state.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelEntry {
    pub category: ModelCategory,
    pub alias: String,
    pub repo_id: String,
    pub description: String,
    pub approx_size: String,
    /// Relative quality rating from 1 to 5 (0 = unknown / uncatalogued).
    pub quality: u8,
    /// CPU vs GPU execution guidance.
    pub hardware: HardwareProfile,
    /// Typical RAM footprint during inference (e.g. `"~400 MB"`).
    pub ram_est: String,
    /// Supported languages (e.g. `"Multilingual"`, `"EN"`, `"EN/ZH"`).
    pub languages: String,
    pub status: ModelStatus,
    pub active: bool,
    pub is_default: bool,
}

struct CatalogSpec {
    category: ModelCategory,
    alias: &'static str,
    repo_id: &'static str,
    description: &'static str,
    approx_size: &'static str,
    quality: u8,
    hardware: HardwareProfile,
    ram_est: &'static str,
    languages: &'static str,
    is_default: bool,
}

const CURATED_CATALOG: &[CatalogSpec] = &[
    // --- Embeddings ---
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-large",
        repo_id: "Qdrant/multilingual-e5-large-onnx",
        description: "Default multilingual 1024d embedder (strong on short dialogue turns)",
        approx_size: "~570 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        ram_est: "~1.1 GB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-base",
        repo_id: "intfloat/multilingual-e5-base",
        description: "Balanced multilingual 768d embedder",
        approx_size: "~470 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~750 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-small",
        repo_id: "intfloat/multilingual-e5-small",
        description: "Fast lightweight multilingual 384d embedder",
        approx_size: "~120 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        ram_est: "~300 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-m3",
        repo_id: "BAAI/bge-m3",
        description: "Multilingual 1024d embedder tuned for long documents (8k context)",
        approx_size: "~2.2 GB",
        quality: 5,
        hardware: HardwareProfile::GpuRecommended,
        ram_est: "~2.8 GB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-small-en",
        repo_id: "BAAI/bge-small-en-v1.5",
        description: "Ultra-light English 384d embedder",
        approx_size: "~67 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        ram_est: "~200 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "minilm-l6",
        repo_id: "sentence-transformers/all-MiniLM-L6-v2",
        description: "Classic fast English 384d embedder",
        approx_size: "~90 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        ram_est: "~220 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "nomic-v1.5",
        repo_id: "nomic-ai/nomic-embed-text-v1.5",
        description: "English 768d long-context (8k) embedder",
        approx_size: "~137 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~400 MB",
        languages: "EN",
        is_default: false,
    },
    // --- Rerankers (Phase 1) ---
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "bge-v2-m3",
        repo_id: icm_core::DEFAULT_RERANKER_MODEL,
        description: "Default multilingual ONNX cross-encoder reranker",
        approx_size: "~570 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        ram_est: "~1.1 GB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "bge-base",
        repo_id: "BAAI/bge-reranker-base",
        description: "Lighter cross-encoder reranker (EN/ZH)",
        approx_size: "~280 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~600 MB",
        languages: "EN/ZH",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "jina-v2-multilingual",
        repo_id: "jinaai/jina-reranker-v2-base-multilingual",
        description: "Multilingual Jina v2 cross-encoder reranker",
        approx_size: "~280 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~650 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "jina-v1-turbo",
        repo_id: "jinaai/jina-reranker-v1-turbo-en",
        description: "Ultra-fast English cross-encoder reranker",
        approx_size: "~38 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        ram_est: "~150 MB",
        languages: "EN",
        is_default: false,
    },
    // --- Compressors (Phase 2) ---
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "llmlingua-2",
        repo_id: icm_core::DEFAULT_COMPRESSOR_MODEL,
        description: "Default multilingual LLMLingua-2 mBERT INT8 extractive compressor",
        approx_size: "~178 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~420 MB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "tinybert",
        repo_id: "atjsh/llmlingua-2-js-tinybert-meetingbank",
        description: "Ultra-fast lightweight LLMLingua-2 TinyBERT compressor",
        approx_size: "~57 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        ram_est: "~180 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "prompt-compressor-small",
        repo_id: "Tamarillo/prompt-compressor-small",
        description: "INT8 quantized prompt compressor trained for coding/agent contexts",
        approx_size: "~268 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        ram_est: "~550 MB",
        languages: "EN/Code",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "llmlingua-2-xlm-roberta",
        repo_id: "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4",
        description: "High-accuracy multilingual XLM-RoBERTa Large INT8 compressor",
        approx_size: "~560 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        ram_est: "~1.2 GB",
        languages: "Multilingual",
        is_default: false,
    },
];

/// Shared model cache directory (matches `icm_core::fastembed_embedder::cache_dir`).
pub fn model_cache_dir() -> PathBuf {
    ProjectDirs::from("dev", "icm", "icm")
        .map(|dirs| dirs.cache_dir().join("models"))
        .unwrap_or_else(|| {
            let home = std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home)
                .join(".cache")
                .join("icm")
                .join("models")
        })
}

/// Normalize a HuggingFace `owner/repo` ID into `hf-hub`'s cache folder name
/// (`models--owner--repo`).
pub fn hf_cache_folder_name(repo_id: &str) -> String {
    format!("models--{}", repo_id.trim().replace('/', "--"))
}

/// Inspect `cache_root` for `repo_id` and return its on-disk status and byte size.
pub fn inspect_repo_cache(cache_root: &Path, repo_id: &str) -> ModelStatus {
    let dir = cache_root.join(hf_cache_folder_name(repo_id));
    if !dir.is_dir() {
        return ModelStatus::Available;
    }
    let bytes = measure_cache_dir_bytes(&dir);
    let has_onnx = dir_contains_onnx(&dir.join("snapshots")) || dir_contains_onnx(&dir);
    if has_onnx {
        ModelStatus::Installed { bytes }
    } else {
        ModelStatus::Partial { bytes }
    }
}

fn measure_cache_dir_bytes(repo_dir: &Path) -> u64 {
    let blobs = repo_dir.join("blobs");
    if blobs.is_dir() {
        return sum_real_file_bytes(&blobs, false);
    }
    sum_real_file_bytes(repo_dir, false)
}

fn sum_real_file_bytes(dir: &Path, follow_links: bool) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = if follow_links {
            std::fs::metadata(&path)
        } else {
            std::fs::symlink_metadata(&path)
        };
        let Ok(meta) = meta else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            total = total.saturating_add(sum_real_file_bytes(&path, follow_links));
        } else if meta.is_file() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !name_str.ends_with(".lock") {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn dir_contains_onnx(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if dir_contains_onnx(&path) {
                return true;
            }
        } else if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
        {
            return true;
        }
    }
    false
}

/// Resolve the active reranker canonical repo ID from `[recall] reranker`, if local.
fn active_local_reranker_repo(cfg: &Config) -> Option<String> {
    let raw = cfg.recall.reranker.trim();
    if raw.eq_ignore_ascii_case("local") {
        return Some(icm_core::DEFAULT_RERANKER_MODEL.to_string());
    }
    let rest = raw
        .strip_prefix("local:")
        .or_else(|| raw.strip_prefix("LOCAL:"))?;
    icm_core::canonical_reranker_model(rest)
        .ok()
        .map(str::to_string)
}

/// Resolve the active ONNX compressor canonical repo ID from `[compression] mode`, if ONNX/auto.
fn active_onnx_compressor_repo(cfg: &Config) -> Option<String> {
    let raw = cfg.compression.mode.trim();
    let lower = raw.to_ascii_lowercase();
    if lower == "onnx" || lower == "local" || lower == "auto" {
        return Some(icm_core::DEFAULT_COMPRESSOR_MODEL.to_string());
    }
    let rest = raw
        .strip_prefix("onnx:")
        .or_else(|| raw.strip_prefix("ONNX:"))
        .or_else(|| raw.strip_prefix("local:"))
        .or_else(|| raw.strip_prefix("LOCAL:"))?;
    match icm_core::canonical_compressor_model(rest).ok()? {
        icm_core::CompressorModelSpec::HuggingFace(repo) => Some(repo),
        icm_core::CompressorModelSpec::LocalDir(_) => None,
    }
}

/// Scan the curated catalog + active config + any extra cached `models--*`
/// directories under `cache_root`.
pub fn scan_catalog(cache_root: &Path, cfg: &Config) -> Vec<ModelEntry> {
    let active_emb = cfg.embeddings.enabled.then(|| cfg.embeddings.model.trim());
    let active_rerank = active_local_reranker_repo(cfg);
    let active_comp = active_onnx_compressor_repo(cfg);

    let mut seen_folders: HashSet<String> = HashSet::new();
    let mut entries: Vec<ModelEntry> = Vec::with_capacity(CURATED_CATALOG.len() + 4);

    for spec in CURATED_CATALOG {
        let folder = hf_cache_folder_name(spec.repo_id);
        seen_folders.insert(folder.to_ascii_lowercase());
        let active = match spec.category {
            ModelCategory::Embedding => {
                active_emb.is_some_and(|m| m.eq_ignore_ascii_case(spec.repo_id))
            }
            ModelCategory::Reranker => active_rerank
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(spec.repo_id)),
            ModelCategory::Compressor => active_comp
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(spec.repo_id)),
            ModelCategory::Other => false,
        };
        entries.push(ModelEntry {
            category: spec.category,
            alias: spec.alias.to_string(),
            repo_id: spec.repo_id.to_string(),
            description: spec.description.to_string(),
            approx_size: spec.approx_size.to_string(),
            quality: spec.quality,
            hardware: spec.hardware,
            ram_est: spec.ram_est.to_string(),
            languages: spec.languages.to_string(),
            status: inspect_repo_cache(cache_root, spec.repo_id),
            active,
            is_default: spec.is_default,
        });
    }

    // Surface any custom active embedding or compressor model not in the curated list.
    if let Some(emb) = active_emb
        && !emb.is_empty()
        && !seen_folders.contains(&hf_cache_folder_name(emb).to_ascii_lowercase())
    {
        seen_folders.insert(hf_cache_folder_name(emb).to_ascii_lowercase());
        entries.push(ModelEntry {
            category: ModelCategory::Embedding,
            alias: emb.to_string(),
            repo_id: emb.to_string(),
            description: "Custom configured embedding model".to_string(),
            approx_size: "—".to_string(),
            quality: 0,
            hardware: HardwareProfile::CpuOk,
            ram_est: "—".to_string(),
            languages: "—".to_string(),
            status: inspect_repo_cache(cache_root, emb),
            active: true,
            is_default: false,
        });
    }
    if let Some(comp) = active_comp.as_deref()
        && !seen_folders.contains(&hf_cache_folder_name(comp).to_ascii_lowercase())
    {
        seen_folders.insert(hf_cache_folder_name(comp).to_ascii_lowercase());
        entries.push(ModelEntry {
            category: ModelCategory::Compressor,
            alias: comp.to_string(),
            repo_id: comp.to_string(),
            description: "Custom configured ONNX compressor model".to_string(),
            approx_size: "—".to_string(),
            quality: 0,
            hardware: HardwareProfile::CpuOk,
            ram_est: "—".to_string(),
            languages: "—".to_string(),
            status: inspect_repo_cache(cache_root, comp),
            active: true,
            is_default: false,
        });
    }

    // Surface any extra `models--*` folders already sitting on disk so the user
    // has full visibility and can reclaim disk space from old models.
    if let Ok(read_dir) = std::fs::read_dir(cache_root) {
        let mut extras: Vec<ModelEntry> = Vec::new();
        for dir_entry in read_dir.flatten() {
            let path = dir_entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = dir_entry.file_name().to_string_lossy().to_string();
            let Some(stripped) = name.strip_prefix("models--") else {
                continue;
            };
            if seen_folders.contains(&name.to_ascii_lowercase()) {
                continue;
            }
            let repo_id = stripped.replacen("--", "/", 1);
            let status = inspect_repo_cache(cache_root, &repo_id);
            extras.push(ModelEntry {
                category: ModelCategory::Other,
                alias: repo_id
                    .rsplit_once('/')
                    .map(|(_, r)| r)
                    .unwrap_or(&repo_id)
                    .to_string(),
                repo_id,
                description: "Cached HuggingFace model on disk (not in curated catalog)"
                    .to_string(),
                approx_size: "—".to_string(),
                quality: 0,
                hardware: HardwareProfile::CpuOk,
                ram_est: "—".to_string(),
                languages: "—".to_string(),
                status,
                active: false,
                is_default: false,
            });
        }
        extras.sort_by(|a, b| a.repo_id.cmp(&b.repo_id));
        entries.extend(extras);
    }

    entries
}

/// Find a model entry by alias or HuggingFace repo ID (case-insensitive).
pub fn find_entry<'a>(entries: &'a [ModelEntry], query: &str) -> Option<&'a ModelEntry> {
    let q = query.trim();
    entries
        .iter()
        .find(|e| e.alias.eq_ignore_ascii_case(q) || e.repo_id.eq_ignore_ascii_case(q))
}

/// Format a byte count into a concise human-readable string (`178.1 MB`, `1.2 GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Download `entry` into ICM's shared model cache directory.
pub fn download_model_entry(entry: &ModelEntry, show_progress: bool) -> Result<()> {
    #[cfg(feature = "embeddings")]
    {
        match entry.category {
            ModelCategory::Embedding => {
                icm_core::FastEmbedder::download_model(&entry.repo_id, show_progress)
                    .map_err(|e| anyhow::anyhow!("{e}"))
            }
            ModelCategory::Reranker => {
                icm_core::LocalReranker::download_model(&entry.repo_id, show_progress)
                    .map_err(|e| anyhow::anyhow!("{e}"))
            }
            ModelCategory::Compressor => {
                icm_core::OnnxCompressor::download_model(&entry.repo_id, show_progress)
                    .map_err(|e| anyhow::anyhow!("{e}"))
            }
            ModelCategory::Other => {
                bail!(
                    "cannot infer download backend for uncatalogued model {}; \
                     specify a curated alias or configure it directly",
                    entry.repo_id
                )
            }
        }
    }
    #[cfg(not(feature = "embeddings"))]
    {
        let _ = (entry, show_progress);
        bail!(
            "this icm binary was compiled without the `embeddings` feature; \
             ONNX model downloads require an embeddings-enabled build"
        );
    }
}

/// Set `entry` as the active model for its category in the user's `config.toml`.
pub fn activate_model_entry(entry: &ModelEntry) -> Result<String> {
    match entry.category {
        ModelCategory::Embedding => {
            let escaped = toml::Value::String(entry.repo_id.clone()).to_string();
            let path = config::set_user_config_value("embeddings", "model", &escaped)?;
            let _ = config::set_user_config_value("embeddings", "enabled", "true")?;
            Ok(format!(
                "[embeddings] model = {} written to {}",
                escaped,
                path.display()
            ))
        }
        ModelCategory::Reranker => {
            let val = format!("local:{}", entry.alias);
            let escaped = toml::Value::String(val).to_string();
            let path = config::set_user_config_value("recall", "reranker", &escaped)?;
            Ok(format!(
                "[recall] reranker = {} written to {}",
                escaped,
                path.display()
            ))
        }
        ModelCategory::Compressor => {
            let val = format!("onnx:{}", entry.alias);
            let escaped = toml::Value::String(val).to_string();
            let path = config::set_user_config_value("compression", "mode", &escaped)?;
            Ok(format!(
                "[compression] mode = {} written to {}",
                escaped,
                path.display()
            ))
        }
        ModelCategory::Other => {
            bail!(
                "cannot auto-activate uncatalogued cached model {}; set it manually in config.toml",
                entry.repo_id
            );
        }
    }
}

/// Safely delete the cached directory for `repo_id` inside `cache_root`.
///
/// Validates that the computed folder name starts with `models--`, contains no
/// path separators or traversal segments, and resolves directly under `cache_root`.
pub fn remove_cached_model(cache_root: &Path, repo_id: &str) -> Result<u64> {
    let folder = hf_cache_folder_name(repo_id);
    if !folder.starts_with("models--")
        || folder == "models--"
        || folder.contains('/')
        || folder.contains('\\')
        || folder.contains("..")
    {
        bail!("refusing to remove unsafe cache folder name for {repo_id:?}");
    }
    let target = cache_root.join(&folder);
    if target.parent() != Some(cache_root) {
        bail!("refusing to remove path outside model cache directory");
    }
    if !target.exists() {
        bail!("model {repo_id} is not cached in {}", cache_root.display());
    }
    let bytes = measure_cache_dir_bytes(&target);
    std::fs::remove_dir_all(&target)
        .with_context(|| format!("removing cached model {}", target.display()))?;
    Ok(bytes)
}

/// Entrypoint for `icm models [--tui] [ACTION]`.
pub fn cmd_models(tui: bool, action: Option<ModelsAction>, cfg: &Config) -> Result<()> {
    if tui && action.is_none() {
        #[cfg(feature = "tui")]
        {
            return tui_view::run_models_tui(cfg);
        }
        #[cfg(not(feature = "tui"))]
        {
            bail!("this icm binary was built without the `tui` feature");
        }
    }

    let cache_root = model_cache_dir();
    match action {
        None => print_models_table(&cache_root, cfg, None, false),
        Some(ModelsAction::List { category, json }) => {
            let filter = category
                .as_deref()
                .map(ModelCategory::parse_filter)
                .transpose()?;
            print_models_table(&cache_root, cfg, filter, json)
        }
        Some(ModelsAction::Download { model }) => {
            let entries = scan_catalog(&cache_root, cfg);
            let entry = find_entry(&entries, &model).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown model {model:?}; run `icm models` to see supported aliases"
                )
            })?;
            eprintln!(
                "Downloading {} ({}) into {}...",
                entry.alias,
                entry.repo_id,
                cache_root.display()
            );
            download_model_entry(&entry, true)?;
            let status = inspect_repo_cache(&cache_root, &entry.repo_id);
            println!(
                "Downloaded {} ({}, {})",
                entry.alias,
                entry.repo_id,
                format_bytes(status.bytes_on_disk())
            );
            Ok(())
        }
        Some(ModelsAction::Use { model, download }) => {
            let entries = scan_catalog(&cache_root, cfg);
            let entry = find_entry(&entries, &model).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown model {model:?}; run `icm models` to see supported aliases"
                )
            })?;
            if download && !entry.status.is_installed() {
                eprintln!(
                    "Downloading {} ({}) into {}...",
                    entry.alias,
                    entry.repo_id,
                    cache_root.display()
                );
                download_model_entry(&entry, true)?;
            }
            let msg = activate_model_entry(&entry)?;
            println!("{msg}");
            if !entry.status.is_installed() && !download {
                println!(
                    "Note: {} is not downloaded yet; it will download on first use or via `icm models download {}`.",
                    entry.alias, entry.alias
                );
            }
            Ok(())
        }
        Some(ModelsAction::Remove { model }) => {
            let entries = scan_catalog(&cache_root, cfg);
            let repo_id = find_entry(&entries, &model)
                .map(|e| e.repo_id.clone())
                .unwrap_or(model);
            let freed = remove_cached_model(&cache_root, &repo_id)?;
            println!(
                "Removed {repo_id} from cache (freed {})",
                format_bytes(freed)
            );
            Ok(())
        }
    }
}

fn print_models_table(
    cache_root: &Path,
    cfg: &Config,
    filter: Option<ModelCategory>,
    json: bool,
) -> Result<()> {
    let entries: Vec<ModelEntry> = scan_catalog(cache_root, cfg)
        .into_iter()
        .filter(|e| filter.is_none_or(|f| e.category == f))
        .collect();

    if json {
        let payload = serde_json::json!({
            "cache_dir": cache_root.display().to_string(),
            "models": entries,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    let installed_count = entries.iter().filter(|e| e.status.is_installed()).count();
    let total_bytes: u64 = entries.iter().map(|e| e.status.bytes_on_disk()).sum();

    println!("Model cache: {}", cache_root.display());
    println!(
        "Installed:   {}/{} ({} on disk)",
        installed_count,
        entries.len(),
        format_bytes(total_bytes)
    );
    println!();
    println!(
        "{:<11} {:<24} {:<7} {:<10} {:<10} {:<10} {:<6} MODEL",
        "CATEGORY", "ALIAS", "QUALITY", "CPU/GPU", "STATUS", "SIZE", "ACTIVE"
    );
    println!("{}", "-".repeat(120));
    for e in &entries {
        let (status_str, size_str) = match e.status {
            ModelStatus::Installed { bytes } => ("installed", format_bytes(bytes)),
            ModelStatus::Partial { bytes } => ("partial", format_bytes(bytes)),
            ModelStatus::Available => ("available", e.approx_size.clone()),
        };
        let quality_str = if e.quality > 0 {
            format_quality_stars(e.quality)
        } else {
            "—".to_string()
        };
        let active_str = if e.active { "*" } else { "" };
        println!(
            "{:<11} {:<24} {:<7} {:<10} {:<10} {:<10} {:<6} {}",
            e.category.label(),
            e.alias,
            quality_str,
            e.hardware.short_label(),
            status_str,
            size_str,
            active_str,
            e.repo_id
        );
    }
    println!();
    println!("Tip: run `icm models --tui` for interactive download/activate/remove,");
    println!("     or `icm models download <alias>` / `icm models use <alias>`.");
    Ok(())
}

// ---------------------------------------------------------------------------
// Interactive TUI view (shared between `icm models --tui` and `icm dashboard`)
// ---------------------------------------------------------------------------

#[cfg(feature = "tui")]
pub(crate) mod tui_view {
    use std::io;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, TryRecvError};
    use std::time::{Duration, Instant};

    use anyhow::Result;
    use crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    };
    use ratatui::{
        Frame, Terminal,
        layout::{Constraint, Direction, Layout, Rect},
        prelude::CrosstermBackend,
        style::{Color, Modifier, Style},
        text::{Line, Span},
        widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap},
    };

    use super::{
        HardwareProfile, ModelCategory, ModelEntry, ModelStatus, activate_model_entry,
        download_model_entry, format_bytes, format_quality_stars, model_cache_dir,
        remove_cached_model, scan_catalog,
    };
    use crate::config::{self, Config};

    struct DownloadOutcome {
        alias: String,
        result: Result<(), String>,
    }

    /// Reusable state for the Models TUI view (embedded as a tab in
    /// `icm dashboard` or run standalone via `icm models --tui`).
    pub struct ModelsViewState {
        pub entries: Vec<ModelEntry>,
        pub filter: Option<ModelCategory>,
        pub table_state: TableState,
        pub cache_dir: PathBuf,
        pub downloading_repo: Option<String>,
        download_rx: Option<Receiver<DownloadOutcome>>,
    }

    impl ModelsViewState {
        pub fn new(cfg: &Config) -> Self {
            let cache_dir = model_cache_dir();
            let entries = scan_catalog(&cache_dir, cfg);
            let mut table_state = TableState::default();
            if !entries.is_empty() {
                table_state.select(Some(0));
            }
            Self {
                entries,
                filter: None,
                table_state,
                cache_dir,
                downloading_repo: None,
                download_rx: None,
            }
        }

        pub fn refresh(&mut self, cfg: &Config) {
            let prev_repo = self.selected_entry().map(|e| e.repo_id.clone());
            self.entries = scan_catalog(&self.cache_dir, cfg);
            let visible_len = self.visible_indices().len();
            if visible_len == 0 {
                self.table_state.select(None);
                return;
            }
            if let Some(repo) = prev_repo
                && let Some(pos) = self
                    .visible_indices()
                    .iter()
                    .position(|&idx| self.entries[idx].repo_id == repo)
            {
                self.table_state.select(Some(pos));
                return;
            }
            let clamped = self
                .table_state
                .selected()
                .unwrap_or(0)
                .min(visible_len - 1);
            self.table_state.select(Some(clamped));
        }

        pub fn refresh_from_disk_config(&mut self) {
            let cfg = config::load_config().unwrap_or_default();
            self.refresh(&cfg);
        }

        pub fn visible_indices(&self) -> Vec<usize> {
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| self.filter.is_none_or(|f| e.category == f))
                .map(|(i, _)| i)
                .collect()
        }

        pub fn selected_entry(&self) -> Option<&ModelEntry> {
            let visible = self.visible_indices();
            let pos = self.table_state.selected()?;
            let &idx = visible.get(pos)?;
            self.entries.get(idx)
        }

        pub fn select_next(&mut self) {
            let len = self.visible_indices().len();
            if len == 0 {
                self.table_state.select(None);
                return;
            }
            let next = self
                .table_state
                .selected()
                .map_or(0, |i| (i + 1).min(len - 1));
            self.table_state.select(Some(next));
        }

        pub fn select_prev(&mut self) {
            let len = self.visible_indices().len();
            if len == 0 {
                self.table_state.select(None);
                return;
            }
            let prev = self
                .table_state
                .selected()
                .map_or(0, |i| i.saturating_sub(1));
            self.table_state.select(Some(prev));
        }

        pub fn select_first(&mut self) {
            if !self.visible_indices().is_empty() {
                self.table_state.select(Some(0));
            }
        }

        pub fn select_last(&mut self) {
            let len = self.visible_indices().len();
            if len > 0 {
                self.table_state.select(Some(len - 1));
            }
        }

        pub fn cycle_filter(&mut self) {
            self.filter = match self.filter {
                None => Some(ModelCategory::Embedding),
                Some(ModelCategory::Embedding) => Some(ModelCategory::Reranker),
                Some(ModelCategory::Reranker) => Some(ModelCategory::Compressor),
                Some(ModelCategory::Compressor | ModelCategory::Other) => None,
            };
            let len = self.visible_indices().len();
            self.table_state
                .select(if len > 0 { Some(0) } else { None });
        }

        pub fn filter_label(&self) -> &'static str {
            match self.filter {
                None => "All",
                Some(c) => c.label(),
            }
        }

        /// Start downloading the currently selected model on a background thread.
        pub fn start_download_selected(&mut self) -> Result<String, String> {
            if let Some(active) = &self.downloading_repo {
                return Err(format!("Already downloading {active}..."));
            }
            let Some(entry) = self.selected_entry().cloned() else {
                return Err("No model selected".to_string());
            };
            if entry.status.is_installed() {
                return Ok(format!("{} is already installed", entry.alias));
            }
            let (tx, rx) = mpsc::channel();
            let alias = entry.alias.clone();
            let repo = entry.repo_id.clone();
            self.downloading_repo = Some(repo.clone());
            self.download_rx = Some(rx);

            std::thread::spawn(move || {
                let res = download_model_entry(&entry, false).map_err(|e| e.to_string());
                let _ = tx.send(DownloadOutcome {
                    alias: entry.alias,
                    result: res,
                });
            });

            Ok(format!("Downloading {alias} ({repo}) in background..."))
        }

        /// Poll the background download thread without blocking.
        pub fn poll_download(&mut self) -> Option<Result<String, String>> {
            let rx = self.download_rx.as_ref()?;
            match rx.try_recv() {
                Ok(outcome) => {
                    self.downloading_repo = None;
                    self.download_rx = None;
                    self.refresh_from_disk_config();
                    match outcome.result {
                        Ok(()) => Some(Ok(format!("Downloaded {}", outcome.alias))),
                        Err(e) => Some(Err(format!("Download failed ({}): {e}", outcome.alias))),
                    }
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.downloading_repo = None;
                    self.download_rx = None;
                    Some(Err("Download worker terminated unexpectedly".to_string()))
                }
            }
        }

        /// Activate the currently selected model in `config.toml` and refresh.
        pub fn activate_selected(&mut self) -> Result<String, String> {
            let Some(entry) = self.selected_entry().cloned() else {
                return Err("No model selected".to_string());
            };
            let msg = activate_model_entry(&entry).map_err(|e| e.to_string())?;
            self.refresh_from_disk_config();
            Ok(msg)
        }

        /// Delete a cached model directory by repo ID and refresh.
        pub fn remove_repo(&mut self, repo_id: &str) -> Result<String, String> {
            let freed = remove_cached_model(&self.cache_dir, repo_id).map_err(|e| e.to_string())?;
            self.refresh_from_disk_config();
            Ok(format!("Removed {repo_id} (freed {})", format_bytes(freed)))
        }
    }

    /// Render the Models manager inside `area` (used by both `icm dashboard`
    /// Tab 7 and standalone `icm models --tui`).
    pub fn draw_models_view(f: &mut Frame, state: &mut ModelsViewState, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Summary header
                Constraint::Min(6),    // Model table
                Constraint::Length(6), // Selected model details (quality, CPU/GPU, RAM, config)
            ])
            .split(area);

        // 1. Summary bar
        let installed_count = state
            .entries
            .iter()
            .filter(|e| e.status.is_installed())
            .count();
        let total_bytes: u64 = state.entries.iter().map(|e| e.status.bytes_on_disk()).sum();
        let mut header_spans = vec![
            Span::styled(" Cache: ", Style::default().fg(Color::DarkGray)),
            Span::raw(state.cache_dir.display().to_string()),
            Span::styled("  |  Installed: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("{installed_count}/{}", state.entries.len()),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(" ({})", format_bytes(total_bytes))),
            Span::styled("  |  Filter: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                state.filter_label(),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if let Some(repo) = &state.downloading_repo {
            header_spans.push(Span::styled(
                format!("  |  Downloading {repo}..."),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        let header = Paragraph::new(Line::from(header_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Local ONNX Models "),
        );
        f.render_widget(header, chunks[0]);

        // 2. Models table
        let visible = state.visible_indices();
        let rows: Vec<Row> = visible
            .iter()
            .filter_map(|&idx| state.entries.get(idx))
            .map(|e| {
                let is_downloading = state
                    .downloading_repo
                    .as_deref()
                    .is_some_and(|r| r == e.repo_id);
                let (status_text, status_style, size_text) = if is_downloading {
                    (
                        "downloading",
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                        e.approx_size.clone(),
                    )
                } else {
                    match e.status {
                        ModelStatus::Installed { bytes } => (
                            "installed",
                            Style::default().fg(Color::Green),
                            format_bytes(bytes),
                        ),
                        ModelStatus::Partial { bytes } => (
                            "partial",
                            Style::default().fg(Color::Yellow),
                            format_bytes(bytes),
                        ),
                        ModelStatus::Available => (
                            "available",
                            Style::default().fg(Color::DarkGray),
                            e.approx_size.clone(),
                        ),
                    }
                };

                let cat_color = match e.category {
                    ModelCategory::Embedding => Color::Blue,
                    ModelCategory::Reranker => Color::Magenta,
                    ModelCategory::Compressor => Color::Cyan,
                    ModelCategory::Other => Color::DarkGray,
                };
                let active_cell = if e.active {
                    Cell::from("★ active").style(
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )
                } else if e.is_default {
                    Cell::from("default").style(Style::default().fg(Color::DarkGray))
                } else {
                    Cell::from("")
                };

                let quality_cell = if e.quality > 0 {
                    let q_color = match e.quality {
                        5 => Color::Yellow,
                        4 => Color::Green,
                        _ => Color::Gray,
                    };
                    Cell::from(format_quality_stars(e.quality)).style(Style::default().fg(q_color))
                } else {
                    Cell::from("—").style(Style::default().fg(Color::DarkGray))
                };

                let hw_color = match e.hardware {
                    HardwareProfile::CpuFast => Color::Green,
                    HardwareProfile::CpuOk => Color::Cyan,
                    HardwareProfile::CpuOrGpu => Color::Yellow,
                    HardwareProfile::GpuRecommended => Color::Magenta,
                };

                Row::new(vec![
                    Cell::from(e.category.label()).style(Style::default().fg(cat_color)),
                    Cell::from(e.alias.clone())
                        .style(Style::default().add_modifier(Modifier::BOLD)),
                    quality_cell,
                    Cell::from(e.hardware.short_label()).style(Style::default().fg(hw_color)),
                    Cell::from(status_text).style(status_style),
                    Cell::from(size_text),
                    active_cell,
                    Cell::from(e.repo_id.clone()),
                ])
            })
            .collect();

        let table_header = Row::new(vec![
            "Category", "Alias", "Quality", "CPU/GPU", "Status", "Size", "Active", "Model",
        ])
        .style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

        let table = Table::new(
            rows,
            [
                Constraint::Length(10),
                Constraint::Length(23),
                Constraint::Length(7),
                Constraint::Length(9),
                Constraint::Length(11),
                Constraint::Length(9),
                Constraint::Length(8),
                Constraint::Min(20),
            ],
        )
        .header(table_header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Catalog ({}) ", visible.len())),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

        f.render_stateful_widget(table, chunks[1], &mut state.table_state);

        // 3. Selected model details
        let detail_lines = if let Some(sel) = state.selected_entry() {
            let config_hint = match sel.category {
                ModelCategory::Embedding => {
                    format!("[embeddings] model = \"{}\"", sel.repo_id)
                }
                ModelCategory::Reranker => {
                    format!("[recall] reranker = \"local:{}\"", sel.alias)
                }
                ModelCategory::Compressor => {
                    format!("[compression] mode = \"onnx:{}\"", sel.alias)
                }
                ModelCategory::Other => "Manual configuration".to_string(),
            };
            let quality_summary = if sel.quality > 0 {
                format!("{} ({}/5)", format_quality_stars(sel.quality), sel.quality)
            } else {
                "Uncatalogued".to_string()
            };
            vec![
                Line::from(vec![
                    Span::styled(" Description: ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.description.clone()),
                    Span::styled("  [", Style::default().fg(Color::DarkGray)),
                    Span::styled(sel.languages.clone(), Style::default().fg(Color::White)),
                    Span::styled("]", Style::default().fg(Color::DarkGray)),
                ]),
                Line::from(vec![
                    Span::styled(" Quality:     ", Style::default().fg(Color::DarkGray)),
                    Span::styled(quality_summary, Style::default().fg(Color::Yellow)),
                    Span::styled("  |  ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.hardware.detail_label()),
                    Span::styled("  |  RAM: ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.ram_est.clone()),
                ]),
                Line::from(vec![
                    Span::styled(" Config key:  ", Style::default().fg(Color::DarkGray)),
                    Span::styled(config_hint, Style::default().fg(Color::Cyan)),
                ]),
                Line::from(vec![
                    Span::styled(" Actions:     ", Style::default().fg(Color::DarkGray)),
                    Span::raw(
                        "d: download  |  Enter/u: activate in config.toml  |  x: remove  |  f: filter",
                    ),
                ]),
            ]
        } else {
            vec![Line::from(" No models in this category.")]
        };

        let detail = Paragraph::new(detail_lines)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(" Details "));
        f.render_widget(detail, chunks[2]);
    }

    fn restore_terminal() {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }

    struct TerminalRestoreGuard;

    impl Drop for TerminalRestoreGuard {
        fn drop(&mut self) {
            restore_terminal();
        }
    }

    /// Run the standalone `icm models --tui` interactive manager (no DB needed).
    pub fn run_models_tui(cfg: &Config) -> Result<()> {
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous_hook(info);
        }));

        enable_raw_mode()?;
        let _guard = TerminalRestoreGuard;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        let mut state = ModelsViewState::new(cfg);
        let mut confirm_remove: Option<(String, String)> = None;
        let mut status_msg: Option<(String, Style, Instant)> = None;

        let set_status =
            |slot: &mut Option<(String, Style, Instant)>, text: String, color: Color| {
                *slot = Some((
                    text,
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                    Instant::now() + Duration::from_secs(5),
                ));
            };

        loop {
            if let Some(outcome) = state.poll_download() {
                match outcome {
                    Ok(msg) => set_status(&mut status_msg, msg, Color::Green),
                    Err(msg) => set_status(&mut status_msg, msg, Color::Red),
                }
            }

            terminal.draw(|f| {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Min(0), Constraint::Length(1)])
                    .split(f.area());

                draw_models_view(f, &mut state, chunks[0]);

                let active_status = status_msg
                    .as_ref()
                    .filter(|(_, _, exp)| Instant::now() < *exp);
                if let Some((text, style, _)) = active_status {
                    f.render_widget(Paragraph::new(format!(" {text}")).style(*style), chunks[1]);
                } else {
                    f.render_widget(
                        Paragraph::new(
                            " q: quit | j/k: nav | f: filter | d: download | Enter/u: activate | x: remove | r: refresh",
                        )
                        .style(Style::default().fg(Color::DarkGray).bg(Color::Black)),
                        chunks[1],
                    );
                }

                if let Some((alias, repo)) = &confirm_remove {
                    let area = f.area();
                    let w = 64u16.min(area.width.saturating_sub(4));
                    let h = 6u16.min(area.height.saturating_sub(2));
                    let rect = Rect::new(
                        area.x + area.width.saturating_sub(w) / 2,
                        area.y + area.height.saturating_sub(h) / 2,
                        w,
                        h,
                    );
                    f.render_widget(Clear, rect);
                    let dialog = Paragraph::new(vec![
                        Line::from(""),
                        Line::from(format!("Remove cached model {alias} ({repo})?")),
                        Line::from(""),
                        Line::from(Span::styled(
                            "Press 'y' to confirm, any other key to cancel",
                            Style::default().fg(Color::Yellow),
                        )),
                    ])
                    .wrap(Wrap { trim: true })
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_style(Style::default().fg(Color::Red))
                            .title(" Confirm Remove "),
                    );
                    f.render_widget(dialog, rect);
                }
            })?;

            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
            {
                if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                    continue;
                }
                if let Some((_, repo)) = confirm_remove.take() {
                    if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                        match state.remove_repo(&repo) {
                            Ok(msg) => set_status(&mut status_msg, msg, Color::Green),
                            Err(msg) => set_status(&mut status_msg, msg, Color::Red),
                        }
                    } else {
                        set_status(&mut status_msg, "Cancelled".to_string(), Color::DarkGray);
                    }
                    continue;
                }

                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                    KeyCode::Down | KeyCode::Char('j') => state.select_next(),
                    KeyCode::Up | KeyCode::Char('k') => state.select_prev(),
                    KeyCode::Char('g') => state.select_first(),
                    KeyCode::Char('G') => state.select_last(),
                    KeyCode::Char('f') => state.cycle_filter(),
                    KeyCode::Char('r') => {
                        state.refresh_from_disk_config();
                        set_status(&mut status_msg, "Refreshed cache".to_string(), Color::Green);
                    }
                    KeyCode::Char('d') => match state.start_download_selected() {
                        Ok(msg) => set_status(&mut status_msg, msg, Color::Cyan),
                        Err(msg) => set_status(&mut status_msg, msg, Color::Red),
                    },
                    KeyCode::Enter | KeyCode::Char('u') => match state.activate_selected() {
                        Ok(msg) => set_status(&mut status_msg, msg, Color::Green),
                        Err(msg) => set_status(&mut status_msg, msg, Color::Red),
                    },
                    KeyCode::Char('x') | KeyCode::Delete => {
                        if let Some(sel) = state.selected_entry() {
                            if sel.status == ModelStatus::Available {
                                set_status(
                                    &mut status_msg,
                                    format!("{} is not cached on disk", sel.alias),
                                    Color::Yellow,
                                );
                            } else {
                                confirm_remove = Some((sel.alias.clone(), sel.repo_id.clone()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hf_cache_folder_name_matches_hf_hub_convention() {
        assert_eq!(
            hf_cache_folder_name("Qdrant/multilingual-e5-large-onnx"),
            "models--Qdrant--multilingual-e5-large-onnx"
        );
        assert_eq!(
            hf_cache_folder_name("rozgo/bge-reranker-v2-m3"),
            "models--rozgo--bge-reranker-v2-m3"
        );
    }

    #[test]
    fn inspect_repo_cache_distinguishes_available_partial_and_installed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = "atjsh/llmlingua-2-js-tinybert-meetingbank";

        assert_eq!(inspect_repo_cache(dir.path(), repo), ModelStatus::Available);

        // Partial: folder exists with tokenizer.json only (no .onnx).
        let snap = dir
            .path()
            .join(hf_cache_folder_name(repo))
            .join("snapshots/rev1");
        let blobs = dir.path().join(hf_cache_folder_name(repo)).join("blobs");
        std::fs::create_dir_all(&snap).unwrap();
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(snap.join("tokenizer.json"), b"{}").unwrap();
        std::fs::write(blobs.join("blob1"), vec![0u8; 512]).unwrap();
        assert_eq!(
            inspect_repo_cache(dir.path(), repo),
            ModelStatus::Partial { bytes: 512 }
        );

        // Installed: add an .onnx file in snapshots/rev1/onnx/.
        let onnx_dir = snap.join("onnx");
        std::fs::create_dir_all(&onnx_dir).unwrap();
        std::fs::write(onnx_dir.join("model.onnx"), b"onnx").unwrap();
        std::fs::write(blobs.join("blob2"), vec![0u8; 2048]).unwrap();
        assert_eq!(
            inspect_repo_cache(dir.path(), repo),
            ModelStatus::Installed { bytes: 2560 }
        );
    }

    #[test]
    fn scan_catalog_marks_active_models_and_discovers_extra_cached_folders() {
        let dir = tempfile::tempdir().unwrap();
        let extra_snap = dir
            .path()
            .join("models--custom-org--extra-model/snapshots/main");
        std::fs::create_dir_all(&extra_snap).unwrap();
        std::fs::write(extra_snap.join("model.onnx"), b"weights").unwrap();

        let mut cfg = Config::default();
        cfg.recall.reranker = "local:bge-base".into();
        cfg.compression.mode = "onnx:tinybert".into();

        let entries = scan_catalog(dir.path(), &cfg);
        assert!(find_entry(&entries, "bge-base").unwrap().active);
        assert!(find_entry(&entries, "tinybert").unwrap().active);
        assert!(!find_entry(&entries, "llmlingua-2").unwrap().active);

        let extra = find_entry(&entries, "custom-org/extra-model").unwrap();
        assert_eq!(extra.category, ModelCategory::Other);
        assert!(extra.status.is_installed());
    }

    #[test]
    fn remove_cached_model_deletes_only_valid_models_folder() {
        let dir = tempfile::tempdir().unwrap();
        let repo = "atjsh/llmlingua-2-js-tinybert-meetingbank";
        let folder = dir.path().join(hf_cache_folder_name(repo));
        std::fs::create_dir_all(folder.join("blobs")).unwrap();
        std::fs::write(folder.join("blobs/abc"), vec![0u8; 1024]).unwrap();

        let freed = remove_cached_model(dir.path(), repo).unwrap();
        assert_eq!(freed, 1024);
        assert!(!folder.exists());

        // Traversal attempt is rejected.
        assert!(remove_cached_model(dir.path(), "../escape").is_err());
    }

    #[test]
    fn format_bytes_formats_scales_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(4096), "4 KB");
        assert_eq!(format_bytes(178 * 1024 * 1024), "178.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn quality_stars_and_catalog_ratings_are_valid() {
        assert_eq!(format_quality_stars(5), "★★★★★");
        assert_eq!(format_quality_stars(4), "★★★★☆");
        assert_eq!(format_quality_stars(3), "★★★☆☆");
        assert_eq!(format_quality_stars(9), "★★★★★");
        for spec in CURATED_CATALOG {
            assert!(
                (1..=5).contains(&spec.quality),
                "bad rating for {}",
                spec.alias
            );
            assert!(!spec.ram_est.is_empty());
            assert!(!spec.languages.is_empty());
        }
    }
}
