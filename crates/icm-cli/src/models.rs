//! Local ONNX model catalog, per-platform performance ratings (x86 CPU,
//! macOS Apple Silicon, NVIDIA GPU), hardware-aware recommendations, live
//! local benchmarking (`icm models bench` / `b` in TUI), and interactive TUI
//! manager (`icm models --tui` + Tab 7 in `icm dashboard`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use directories::ProjectDirs;

use crate::config::{self, Config};
use crate::hardware::{self, DetectedHardware};

/// Subcommands under `icm models`.
#[derive(Subcommand, Debug, Clone)]
pub enum ModelsAction {
    /// List available and locally downloaded models across all categories.
    List {
        /// Filter by category: embeddings | reranker | compressor.
        #[arg(long)]
        category: Option<String>,
        /// Output machine-readable JSON (includes detected hardware & ratings).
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
    /// Run a real timed load + inference benchmark on this machine.
    Bench {
        /// Model alias or HuggingFace repo ID (must be installed unless `--download` is passed).
        model: String,
        /// Download the model first if it is not yet in the local cache.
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
    /// Runs very fast on any CPU.
    CpuFast,
    /// Comfortable on modern CPUs (Apple Silicon / x86 AVX2).
    CpuOk,
    /// Usable on CPU, noticeably faster on Apple Silicon / NVIDIA GPU.
    CpuOrGpu,
    /// Heavy model (~2 GB+); GPU / 16 GB+ RAM strongly recommended.
    GpuRecommended,
}

impl HardwareProfile {
    #[cfg(feature = "tui")]
    pub fn short_label(self) -> &'static str {
        match self {
            Self::CpuFast => "CPU fast",
            Self::CpuOk => "CPU ok",
            Self::CpuOrGpu => "CPU/GPU",
            Self::GpuRecommended => "GPU rec.",
        }
    }
}

/// Reference single-item latency estimates across major hardware platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PlatformBench {
    /// Typical warm latency on modern x86_64 AVX2 CPU.
    pub cpu_x86: &'static str,
    /// Typical warm latency on macOS Apple Silicon (M1–M4).
    pub macos_m: &'static str,
    /// Typical warm latency on NVIDIA CUDA GPU (RTX class).
    pub nvidia_gpu: &'static str,
}

/// Real benchmark measurement recorded on the user's own machine.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MeasuredBench {
    pub load_ms: u64,
    pub infer_ms: f64,
    pub detail: String,
}

/// Format a 1..=5 quality rating as stars (`★★★★☆`).
pub fn format_quality_stars(rating: u8) -> String {
    let clamped = rating.min(5) as usize;
    format!("{}{}", "★".repeat(clamped), "☆".repeat(5 - clamped))
}

/// A catalog entry enriched with live cache status, hardware ratings, and
/// active / recommended flags.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelEntry {
    pub category: ModelCategory,
    pub alias: String,
    /// Exact model identifier passed to `FastEmbedder` / `LocalReranker` /
    /// `OnnxCompressor` and written to `config.toml` (may be a `fastembed`
    /// variant name such as `EmbeddingGemma300MQ4` when a repo hosts multiple
    /// quantizations).
    pub model_id: String,
    /// HuggingFace `owner/repo` used for cache inspection (`models--owner--repo`).
    pub repo_id: String,
    pub description: String,
    pub approx_size: String,
    /// Relative quality rating from 1 to 5 (0 = unknown / uncatalogued).
    pub quality: u8,
    /// Coarse CPU vs GPU execution class.
    pub hardware: HardwareProfile,
    /// Reference latency estimates across x86 CPU, macOS Apple Silicon, and NVIDIA GPU.
    pub bench: PlatformBench,
    /// Typical RAM footprint during inference (e.g. `"~400 MB"`).
    pub ram_est: String,
    /// Supported languages / domain (e.g. `"Multilingual"`, `"EN"`, `"Code/EN"`).
    pub languages: String,
    pub status: ModelStatus,
    pub active: bool,
    pub recommended: bool,
    pub is_default: bool,
}

struct CatalogSpec {
    category: ModelCategory,
    alias: &'static str,
    /// Identifier resolved by the backend (`fastembed` `model_code` or variant name).
    model_id: &'static str,
    /// HuggingFace repository ID for cache folder inspection.
    repo_id: &'static str,
    description: &'static str,
    approx_size: &'static str,
    quality: u8,
    hardware: HardwareProfile,
    bench: PlatformBench,
    ram_est: &'static str,
    languages: &'static str,
    is_default: bool,
}

const UNKNOWN_BENCH: PlatformBench = PlatformBench {
    cpu_x86: "—",
    macos_m: "—",
    nvidia_gpu: "—",
};

/// Complete curated catalog of all practical text-embedding, reranker, and
/// extractive-compressor ONNX models supported by ICM.
///
/// Every Embedding and Reranker `model_id` is verified against `fastembed 7.1.1`
/// by `tests::every_curated_model_resolves_in_backend`.
const CURATED_CATALOG: &[CatalogSpec] = &[
    // =========================== EMBEDDINGS (29) ===========================
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-large",
        model_id: "Qdrant/multilingual-e5-large-onnx",
        repo_id: "Qdrant/multilingual-e5-large-onnx",
        description: "Default multilingual 1024d embedder (strong on short dialogue turns)",
        approx_size: "~570 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        bench: PlatformBench {
            cpu_x86: "~95ms",
            macos_m: "~32ms",
            nvidia_gpu: "~6ms",
        },
        ram_est: "~1.1 GB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-base",
        model_id: "intfloat/multilingual-e5-base",
        repo_id: "intfloat/multilingual-e5-base",
        description: "Balanced multilingual 768d embedder",
        approx_size: "~470 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~45ms",
            macos_m: "~18ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~750 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "e5-small",
        model_id: "intfloat/multilingual-e5-small",
        repo_id: "intfloat/multilingual-e5-small",
        description: "Fast lightweight multilingual 384d embedder",
        approx_size: "~120 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~18ms",
            macos_m: "~8ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~300 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-m3",
        model_id: "BAAI/bge-m3",
        repo_id: "BAAI/bge-m3",
        description: "Multilingual 1024d embedder for long documents (8k context, 100+ langs)",
        approx_size: "~2.2 GB",
        quality: 5,
        hardware: HardwareProfile::GpuRecommended,
        bench: PlatformBench {
            cpu_x86: "~220ms",
            macos_m: "~75ms",
            nvidia_gpu: "~10ms",
        },
        ram_est: "~2.8 GB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gemma-300m",
        model_id: "EmbeddingGemma300M",
        repo_id: "onnx-community/embeddinggemma-300m-ONNX",
        description: "Google EmbeddingGemma 300M FP32 (768d, strong multilingual retrieval)",
        approx_size: "~1.2 GB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        bench: PlatformBench {
            cpu_x86: "~140ms",
            macos_m: "~48ms",
            nvidia_gpu: "~7ms",
        },
        ram_est: "~1.5 GB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gemma-300m-q",
        model_id: "EmbeddingGemma300MQ",
        repo_id: "onnx-community/embeddinggemma-300m-ONNX",
        description: "Google EmbeddingGemma 300M INT8 quantized (768d, fast multilingual)",
        approx_size: "~310 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~55ms",
            macos_m: "~22ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~550 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gemma-300m-q4",
        model_id: "EmbeddingGemma300MQ4",
        repo_id: "onnx-community/embeddinggemma-300m-ONNX",
        description: "Google EmbeddingGemma 300M Q4 quantized (768d, ultra-compact)",
        approx_size: "~195 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~35ms",
            macos_m: "~14ms",
            nvidia_gpu: "~3ms",
        },
        ram_est: "~380 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "modernbert-large",
        model_id: "lightonai/modernbert-embed-large",
        repo_id: "lightonai/modernbert-embed-large",
        description: "LightOn ModernBERT Large 1024d embedder (8k context)",
        approx_size: "~1.5 GB",
        quality: 5,
        hardware: HardwareProfile::GpuRecommended,
        bench: PlatformBench {
            cpu_x86: "~180ms",
            macos_m: "~60ms",
            nvidia_gpu: "~8ms",
        },
        ram_est: "~2.0 GB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "jina-code-v2",
        model_id: "jinaai/jina-embeddings-v2-base-code",
        repo_id: "jinaai/jina-embeddings-v2-base-code",
        description: "Jina v2 768d code & technical docs embedder (8k context, 30 langs)",
        approx_size: "~640 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~65ms",
            macos_m: "~24ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~900 MB",
        languages: "Code/EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "jina-en-v2",
        model_id: "jinaai/jina-embeddings-v2-base-en",
        repo_id: "jinaai/jina-embeddings-v2-base-en",
        description: "Jina v2 768d English long-context (8k) embedder",
        approx_size: "~550 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~55ms",
            macos_m: "~20ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~800 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "nomic-v1.5",
        model_id: "NomicEmbedTextV15",
        repo_id: "nomic-ai/nomic-embed-text-v1.5",
        description: "Nomic v1.5 768d long-context (8k) Matryoshka embedder",
        approx_size: "~545 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~50ms",
            macos_m: "~19ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~750 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "nomic-v1.5-q",
        model_id: "NomicEmbedTextV15Q",
        repo_id: "nomic-ai/nomic-embed-text-v1.5",
        description: "Nomic v1.5 INT8 quantized 768d long-context (8k) embedder",
        approx_size: "~137 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~22ms",
            macos_m: "~10ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~320 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gte-large",
        model_id: "GTELargeENV15",
        repo_id: "Alibaba-NLP/gte-large-en-v1.5",
        description: "Alibaba GTE-Large v1.5 1024d English embedder (8k context)",
        approx_size: "~1.7 GB",
        quality: 5,
        hardware: HardwareProfile::GpuRecommended,
        bench: PlatformBench {
            cpu_x86: "~170ms",
            macos_m: "~55ms",
            nvidia_gpu: "~7ms",
        },
        ram_est: "~2.1 GB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gte-large-q",
        model_id: "GTELargeENV15Q",
        repo_id: "Alibaba-NLP/gte-large-en-v1.5",
        description: "Alibaba GTE-Large v1.5 INT8 quantized 1024d embedder (8k)",
        approx_size: "~435 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~65ms",
            macos_m: "~25ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~700 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gte-base",
        model_id: "GTEBaseENV15",
        repo_id: "Alibaba-NLP/gte-base-en-v1.5",
        description: "Alibaba GTE-Base v1.5 768d English embedder (8k context)",
        approx_size: "~545 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~48ms",
            macos_m: "~18ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~750 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "gte-base-q",
        model_id: "GTEBaseENV15Q",
        repo_id: "Alibaba-NLP/gte-base-en-v1.5",
        description: "Alibaba GTE-Base v1.5 INT8 quantized 768d embedder (8k)",
        approx_size: "~138 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~22ms",
            macos_m: "~9ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~320 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "mxbai-large",
        model_id: "MxbaiEmbedLargeV1",
        repo_id: "mixedbread-ai/mxbai-embed-large-v1",
        description: "Mixedbread Large v1 1024d high-precision English embedder",
        approx_size: "~1.3 GB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        bench: PlatformBench {
            cpu_x86: "~130ms",
            macos_m: "~42ms",
            nvidia_gpu: "~6ms",
        },
        ram_est: "~1.6 GB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "mxbai-large-q",
        model_id: "MxbaiEmbedLargeV1Q",
        repo_id: "mixedbread-ai/mxbai-embed-large-v1",
        description: "Mixedbread Large v1 INT8 quantized 1024d English embedder",
        approx_size: "~335 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~52ms",
            macos_m: "~20ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~600 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "arctic-l-q",
        model_id: "SnowflakeArcticEmbedLQ",
        repo_id: "snowflake/snowflake-arctic-embed-l",
        description: "Snowflake Arctic Embed L INT8 quantized (1024d, strong RAG)",
        approx_size: "~335 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~50ms",
            macos_m: "~20ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~600 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "arctic-m-long-q",
        model_id: "SnowflakeArcticEmbedMLongQ",
        repo_id: "snowflake/snowflake-arctic-embed-m-long",
        description: "Snowflake Arctic Embed M-Long INT8 (768d, 2048 context)",
        approx_size: "~138 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~22ms",
            macos_m: "~9ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~320 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "arctic-s-q",
        model_id: "SnowflakeArcticEmbedSQ",
        repo_id: "snowflake/snowflake-arctic-embed-s",
        description: "Snowflake Arctic Embed S INT8 quantized (384d, fast RAG)",
        approx_size: "~34 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~10ms",
            macos_m: "~4ms",
            nvidia_gpu: "~1ms",
        },
        ram_est: "~140 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "arctic-xs-q",
        model_id: "SnowflakeArcticEmbedXSQ",
        repo_id: "snowflake/snowflake-arctic-embed-xs",
        description: "Snowflake Arctic Embed XS INT8 quantized (384d, ultra-tiny)",
        approx_size: "~23 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~7ms",
            macos_m: "~3ms",
            nvidia_gpu: "~1ms",
        },
        ram_est: "~110 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-large-en-q",
        model_id: "Qdrant/bge-large-en-v1.5-onnx-Q",
        repo_id: "Qdrant/bge-large-en-v1.5-onnx-Q",
        description: "BAAI BGE-Large EN v1.5 INT8 quantized (1024d)",
        approx_size: "~335 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~52ms",
            macos_m: "~20ms",
            nvidia_gpu: "~4ms",
        },
        ram_est: "~600 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-base-en-q",
        model_id: "Qdrant/bge-base-en-v1.5-onnx-Q",
        repo_id: "Qdrant/bge-base-en-v1.5-onnx-Q",
        description: "BAAI BGE-Base EN v1.5 INT8 quantized (768d)",
        approx_size: "~110 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~20ms",
            macos_m: "~8ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~260 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-small-en",
        model_id: "Xenova/bge-small-en-v1.5",
        repo_id: "Xenova/bge-small-en-v1.5",
        description: "BAAI BGE-Small EN v1.5 FP32 (384d)",
        approx_size: "~133 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~14ms",
            macos_m: "~6ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~240 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "bge-small-en-q",
        model_id: "Qdrant/bge-small-en-v1.5-onnx-Q",
        repo_id: "Qdrant/bge-small-en-v1.5-onnx-Q",
        description: "BAAI BGE-Small EN v1.5 INT8 quantized (384d, ultra-fast)",
        approx_size: "~34 MB",
        quality: 4,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~9ms",
            macos_m: "~4ms",
            nvidia_gpu: "~1ms",
        },
        ram_est: "~140 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "minilm-l6",
        model_id: "Qdrant/all-MiniLM-L6-v2-onnx",
        repo_id: "Qdrant/all-MiniLM-L6-v2-onnx",
        description: "Classic fast English 384d sentence embedder",
        approx_size: "~90 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~9ms",
            macos_m: "~4ms",
            nvidia_gpu: "~1ms",
        },
        ram_est: "~200 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "minilm-l12-ml-q",
        model_id: "Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q",
        repo_id: "Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q",
        description: "Quantized multilingual 384d embedder (50+ languages)",
        approx_size: "~118 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~16ms",
            macos_m: "~7ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~260 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Embedding,
        alias: "mpnet-base",
        model_id: "Xenova/all-mpnet-base-v2",
        repo_id: "Xenova/all-mpnet-base-v2",
        description: "Classic English 768d MPNet sentence embedder",
        approx_size: "~435 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~40ms",
            macos_m: "~16ms",
            nvidia_gpu: "~3ms",
        },
        ram_est: "~650 MB",
        languages: "EN",
        is_default: false,
    },
    // =========================== RERANKERS (4/4) ===========================
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "bge-v2-m3",
        model_id: icm_core::DEFAULT_RERANKER_MODEL,
        repo_id: icm_core::DEFAULT_RERANKER_MODEL,
        description: "Default multilingual ONNX cross-encoder reranker (top recall)",
        approx_size: "~570 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        bench: PlatformBench {
            cpu_x86: "~180ms",
            macos_m: "~65ms",
            nvidia_gpu: "~12ms",
        },
        ram_est: "~1.1 GB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "bge-base",
        model_id: "BAAI/bge-reranker-base",
        repo_id: "BAAI/bge-reranker-base",
        description: "Lighter BGE cross-encoder reranker (EN/ZH)",
        approx_size: "~280 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~85ms",
            macos_m: "~32ms",
            nvidia_gpu: "~6ms",
        },
        ram_est: "~600 MB",
        languages: "EN/ZH",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "jina-v2-multilingual",
        model_id: "jinaai/jina-reranker-v2-base-multilingual",
        repo_id: "jinaai/jina-reranker-v2-base-multilingual",
        description: "Multilingual Jina v2 cross-encoder reranker (balanced speed/quality)",
        approx_size: "~280 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~90ms",
            macos_m: "~34ms",
            nvidia_gpu: "~6ms",
        },
        ram_est: "~650 MB",
        languages: "Multilingual",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Reranker,
        alias: "jina-v1-turbo",
        model_id: "jinaai/jina-reranker-v1-turbo-en",
        repo_id: "jinaai/jina-reranker-v1-turbo-en",
        description: "Ultra-fast English cross-encoder reranker",
        approx_size: "~38 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~20ms",
            macos_m: "~8ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~150 MB",
        languages: "EN",
        is_default: false,
    },
    // =========================== COMPRESSORS (4/4) =========================
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "llmlingua-2",
        model_id: icm_core::DEFAULT_COMPRESSOR_MODEL,
        repo_id: icm_core::DEFAULT_COMPRESSOR_MODEL,
        description: "Default multilingual LLMLingua-2 mBERT INT8 extractive compressor",
        approx_size: "~178 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~65ms",
            macos_m: "~26ms",
            nvidia_gpu: "~6ms",
        },
        ram_est: "~420 MB",
        languages: "Multilingual",
        is_default: true,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "tinybert",
        model_id: "atjsh/llmlingua-2-js-tinybert-meetingbank",
        repo_id: "atjsh/llmlingua-2-js-tinybert-meetingbank",
        description: "Ultra-fast lightweight LLMLingua-2 TinyBERT compressor",
        approx_size: "~57 MB",
        quality: 3,
        hardware: HardwareProfile::CpuFast,
        bench: PlatformBench {
            cpu_x86: "~18ms",
            macos_m: "~8ms",
            nvidia_gpu: "~2ms",
        },
        ram_est: "~180 MB",
        languages: "EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "prompt-compressor-small",
        model_id: "Tamarillo/prompt-compressor-small",
        repo_id: "Tamarillo/prompt-compressor-small",
        description: "INT8 quantized prompt compressor trained for coding/agent contexts",
        approx_size: "~268 MB",
        quality: 4,
        hardware: HardwareProfile::CpuOk,
        bench: PlatformBench {
            cpu_x86: "~75ms",
            macos_m: "~30ms",
            nvidia_gpu: "~7ms",
        },
        ram_est: "~550 MB",
        languages: "Code/EN",
        is_default: false,
    },
    CatalogSpec {
        category: ModelCategory::Compressor,
        alias: "llmlingua-2-xlm-roberta",
        model_id: "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4",
        repo_id: "atjsh/llmlingua-2-js-xlm-roberta-large-meetingbank-onnx-v4",
        description: "High-accuracy multilingual XLM-RoBERTa Large INT8 compressor",
        approx_size: "~560 MB",
        quality: 5,
        hardware: HardwareProfile::CpuOrGpu,
        bench: PlatformBench {
            cpu_x86: "~190ms",
            macos_m: "~70ms",
            nvidia_gpu: "~14ms",
        },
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
/// directories under `cache_root`, tagging models recommended for `hw`.
pub fn scan_catalog_with_hw(
    cache_root: &Path,
    cfg: &Config,
    hw: &DetectedHardware,
) -> Vec<ModelEntry> {
    let active_emb = cfg.embeddings.enabled.then(|| cfg.embeddings.model.trim());
    let active_rerank = active_local_reranker_repo(cfg);
    let active_comp = active_onnx_compressor_repo(cfg);
    let preset = hw.recommended_preset();

    let mut seen_folders: HashSet<String> = HashSet::new();
    let mut seen_emb_ids: HashSet<String> = HashSet::new();
    let mut entries: Vec<ModelEntry> = Vec::with_capacity(CURATED_CATALOG.len() + 4);

    // Avoid marking two variants sharing one HF repo active at once: match
    // exact `model_id` first, falling back to `repo_id` only if no entry
    // matched `model_id` directly.
    let exact_emb_match = active_emb.is_some_and(|m| {
        CURATED_CATALOG
            .iter()
            .any(|s| s.category == ModelCategory::Embedding && s.model_id.eq_ignore_ascii_case(m))
    });

    for spec in CURATED_CATALOG {
        let folder = hf_cache_folder_name(spec.repo_id);
        seen_folders.insert(folder.to_ascii_lowercase());
        if spec.category == ModelCategory::Embedding {
            seen_emb_ids.insert(spec.model_id.to_ascii_lowercase());
            seen_emb_ids.insert(spec.repo_id.to_ascii_lowercase());
        }
        let active = match spec.category {
            ModelCategory::Embedding => active_emb.is_some_and(|m| {
                if exact_emb_match {
                    m.eq_ignore_ascii_case(spec.model_id)
                } else {
                    m.eq_ignore_ascii_case(spec.repo_id)
                        && !spec.alias.ends_with("-q")
                        && !spec.alias.ends_with("-q4")
                }
            }),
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
            model_id: spec.model_id.to_string(),
            repo_id: spec.repo_id.to_string(),
            description: spec.description.to_string(),
            approx_size: spec.approx_size.to_string(),
            quality: spec.quality,
            hardware: spec.hardware,
            bench: spec.bench,
            ram_est: spec.ram_est.to_string(),
            languages: spec.languages.to_string(),
            status: inspect_repo_cache(cache_root, spec.repo_id),
            active,
            recommended: preset.contains_alias(spec.alias),
            is_default: spec.is_default,
        });
    }

    // Surface any custom active embedding or compressor model not in the curated list.
    if let Some(emb) = active_emb
        && !emb.is_empty()
        && !seen_emb_ids.contains(&emb.to_ascii_lowercase())
    {
        seen_folders.insert(hf_cache_folder_name(emb).to_ascii_lowercase());
        entries.push(ModelEntry {
            category: ModelCategory::Embedding,
            alias: emb.to_string(),
            model_id: emb.to_string(),
            repo_id: emb.to_string(),
            description: "Custom configured embedding model".to_string(),
            approx_size: "—".to_string(),
            quality: 0,
            hardware: HardwareProfile::CpuOk,
            bench: UNKNOWN_BENCH,
            ram_est: "—".to_string(),
            languages: "—".to_string(),
            status: inspect_repo_cache(cache_root, emb),
            active: true,
            recommended: false,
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
            model_id: comp.to_string(),
            repo_id: comp.to_string(),
            description: "Custom configured ONNX compressor model".to_string(),
            approx_size: "—".to_string(),
            quality: 0,
            hardware: HardwareProfile::CpuOk,
            bench: UNKNOWN_BENCH,
            ram_est: "—".to_string(),
            languages: "—".to_string(),
            status: inspect_repo_cache(cache_root, comp),
            active: true,
            recommended: false,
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
                model_id: repo_id.clone(),
                repo_id,
                description: "Cached HuggingFace model on disk (not in curated catalog)"
                    .to_string(),
                approx_size: "—".to_string(),
                quality: 0,
                hardware: HardwareProfile::CpuOk,
                bench: UNKNOWN_BENCH,
                ram_est: "—".to_string(),
                languages: "—".to_string(),
                status,
                active: false,
                recommended: false,
                is_default: false,
            });
        }
        extras.sort_by(|a, b| a.repo_id.cmp(&b.repo_id));
        entries.extend(extras);
    }

    entries
}

/// Find a model entry by alias, `model_id`, or HuggingFace `repo_id` (case-insensitive).
pub fn find_entry<'a>(entries: &'a [ModelEntry], query: &str) -> Option<&'a ModelEntry> {
    let q = query.trim();
    entries
        .iter()
        .find(|e| e.alias.eq_ignore_ascii_case(q) || e.model_id.eq_ignore_ascii_case(q))
        .or_else(|| entries.iter().find(|e| e.repo_id.eq_ignore_ascii_case(q)))
}

/// Format a byte count into a concise human-readable string (`178.1 MB`, `1.20 GB`).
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
                icm_core::FastEmbedder::download_model(&entry.model_id, show_progress)
                    .map_err(|e| anyhow::anyhow!("{e}"))
            }
            ModelCategory::Reranker => {
                icm_core::LocalReranker::download_model(&entry.model_id, show_progress)
                    .map_err(|e| anyhow::anyhow!("{e}"))
            }
            ModelCategory::Compressor => {
                icm_core::OnnxCompressor::download_model(&entry.model_id, show_progress)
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

/// Run a real timed cold-load + warm-inference benchmark of `entry` on this machine.
pub fn benchmark_model_entry(entry: &ModelEntry) -> Result<MeasuredBench> {
    #[cfg(feature = "embeddings")]
    {
        use std::time::Instant;

        use icm_core::Embedder;

        match entry.category {
            ModelCategory::Embedding => {
                let emb = icm_core::FastEmbedder::try_with_model(&entry.model_id)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let load_start = Instant::now();
                let vec0 = emb
                    .embed("Warmup query for local ONNX embedding benchmark")
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let load_ms = load_start.elapsed().as_millis() as u64;

                let samples = [
                    "SQLite WAL mode prevents lock contention across parallel agent hooks",
                    "Local ONNX cross-encoder reranker improves top-5 recall precision",
                    "Extractive compression preserves error traces, flags, and file paths",
                    "Release pipeline builds static and load-dynamic ONNX binaries",
                    "Project memories decay over time unless reinforced by recall hits",
                ];
                let infer_start = Instant::now();
                for s in samples {
                    let _ = emb.embed(s).map_err(|e| anyhow::anyhow!("{e}"))?;
                }
                let infer_ms = infer_start.elapsed().as_secs_f64() * 1000.0 / samples.len() as f64;
                Ok(MeasuredBench {
                    load_ms,
                    infer_ms,
                    detail: format!("{}d vector, avg of {} embeds", vec0.len(), samples.len()),
                })
            }
            ModelCategory::Reranker => {
                let reranker = icm_core::LocalReranker::try_with_model(&entry.model_id)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let query = "how does ICM prevent hook lock contention in SQLite?";
                let docs = [
                    "SQLite WAL mode with busy_timeout avoids lock errors across hooks.",
                    "The web dashboard binds to 127.0.0.1:8420 with optional TLS.",
                    "PreCompact hooks extract transcript facts before context compaction.",
                    "FastEmbedder caches downloaded HuggingFace ONNX weights locally.",
                    "Auto-update defaults to off unless configured in [update] auto.",
                ];
                let load_start = Instant::now();
                let _ = reranker
                    .score(query, &docs)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let load_ms = load_start.elapsed().as_millis() as u64;

                const RUNS: usize = 3;
                let infer_start = Instant::now();
                for _ in 0..RUNS {
                    let _ = reranker
                        .score(query, &docs)
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                }
                let infer_ms = infer_start.elapsed().as_secs_f64() * 1000.0 / RUNS as f64;
                Ok(MeasuredBench {
                    load_ms,
                    infer_ms,
                    detail: format!("{} docs/query, avg of {RUNS} runs", docs.len()),
                })
            }
            ModelCategory::Compressor => {
                let comp = icm_core::OnnxCompressor::try_with_model(&entry.model_id)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let sample = "\
# Session Compaction Benchmark\n\
We basically really just wanted to verify why the local Rust build in crates/icm-core/src/compressor.rs was failing slowly on machines without --no-default-features.\n\
error[E0308]: mismatched types in crates/icm-core/src/compressor.rs:42\n\
Please do not remove Cargo.toml or --features embeddings-dynamic because it is really very important for offline verification and keeping the release pipeline green across macOS, Linux, and Windows.\n\
After running the full test suite we confirmed that every single unit test passed cleanly with zero warnings and zero regressions.\n";
                let opts = icm_core::CompressionOptions {
                    target_ratio: 0.5,
                    min_chars: 100,
                    ..icm_core::CompressionOptions::default()
                };
                let load_start = Instant::now();
                let first = comp
                    .compress(sample, &opts)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let load_ms = load_start.elapsed().as_millis() as u64;

                const RUNS: usize = 3;
                let infer_start = Instant::now();
                for _ in 0..RUNS {
                    let _ = comp
                        .compress(sample, &opts)
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                }
                let infer_ms = infer_start.elapsed().as_secs_f64() * 1000.0 / RUNS as f64;
                let saved_pct = first.stats.saved_ratio() * 100.0;
                Ok(MeasuredBench {
                    load_ms,
                    infer_ms,
                    detail: format!(
                        "~{} chars -> -{:.0}%, avg of {RUNS} runs",
                        first.stats.input_chars, saved_pct
                    ),
                })
            }
            ModelCategory::Other => {
                bail!("cannot benchmark uncatalogued model {}", entry.repo_id);
            }
        }
    }
    #[cfg(not(feature = "embeddings"))]
    {
        let _ = entry;
        bail!(
            "this icm binary was compiled without the `embeddings` feature; \
             ONNX benchmarking requires an embeddings-enabled build"
        );
    }
}

/// Set `entry` as the active model for its category in the user's `config.toml`.
pub fn activate_model_entry(entry: &ModelEntry) -> Result<String> {
    match entry.category {
        ModelCategory::Embedding => {
            let escaped = toml::Value::String(entry.model_id.clone()).to_string();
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
    let hw = hardware::detect_hardware();
    match action {
        None => print_models_table(&cache_root, cfg, &hw, None, false),
        Some(ModelsAction::List { category, json }) => {
            let filter = category
                .as_deref()
                .map(ModelCategory::parse_filter)
                .transpose()?;
            print_models_table(&cache_root, cfg, &hw, filter, json)
        }
        Some(ModelsAction::Download { model }) => {
            let entries = scan_catalog_with_hw(&cache_root, cfg, &hw);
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
            let entries = scan_catalog_with_hw(&cache_root, cfg, &hw);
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
        Some(ModelsAction::Bench { model, download }) => {
            let entries = scan_catalog_with_hw(&cache_root, cfg, &hw);
            let entry = find_entry(&entries, &model).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown model {model:?}; run `icm models` to see supported aliases"
                )
            })?;
            if !entry.status.is_installed() {
                if download {
                    eprintln!("Downloading {} ({}) first...", entry.alias, entry.repo_id);
                    download_model_entry(&entry, true)?;
                } else {
                    bail!(
                        "model {} is not cached locally yet; run `icm models download {}` \
                         or pass `--download` to `icm models bench`",
                        entry.alias,
                        entry.alias
                    );
                }
            }
            eprintln!("Benchmarking {} on {}...", entry.alias, hw.summary());
            let res = benchmark_model_entry(&entry)?;
            println!(
                "{} ({}) — cold load: {} ms | warm infer: {:.1} ms ({})",
                entry.alias, entry.repo_id, res.load_ms, res.infer_ms, res.detail
            );
            Ok(())
        }
        Some(ModelsAction::Remove { model }) => {
            let entries = scan_catalog_with_hw(&cache_root, cfg, &hw);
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
    hw: &DetectedHardware,
    filter: Option<ModelCategory>,
    json: bool,
) -> Result<()> {
    let entries: Vec<ModelEntry> = scan_catalog_with_hw(cache_root, cfg, hw)
        .into_iter()
        .filter(|e| filter.is_none_or(|f| e.category == f))
        .collect();

    if json {
        let payload = serde_json::json!({
            "hardware": hw,
            "cache_dir": cache_root.display().to_string(),
            "models": entries,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    let installed_count = entries.iter().filter(|e| e.status.is_installed()).count();
    let total_bytes: u64 = entries.iter().map(|e| e.status.bytes_on_disk()).sum();

    println!(
        "Hardware:    {} (recommended preset: {})",
        hw.summary(),
        hw.tier.label()
    );
    println!("Model cache: {}", cache_root.display());
    println!(
        "Installed:   {}/{} ({} on disk)",
        installed_count,
        entries.len(),
        format_bytes(total_bytes)
    );
    println!();
    println!(
        "{:<10} {:<22} {:<7} {:<8} {:<8} {:<7} {:<10} {:<9} {:<7} MODEL",
        "CATEGORY", "ALIAS", "QUALITY", "x86 CPU", "macOS M", "NVIDIA", "STATUS", "SIZE", "FLAG"
    );
    println!("{}", "-".repeat(132));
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
        let flag = if e.active {
            "*act"
        } else if e.recommended {
            "rec"
        } else {
            ""
        };
        println!(
            "{:<10} {:<22} {:<7} {:<8} {:<8} {:<7} {:<10} {:<9} {:<7} {}",
            e.category.label(),
            e.alias,
            quality_str,
            e.bench.cpu_x86,
            e.bench.macos_m,
            e.bench.nvidia_gpu,
            status_str,
            size_str,
            flag,
            e.repo_id
        );
    }
    println!();
    println!("Tip: `icm models --tui` for interactive download/activate/bench/remove,");
    println!("     or `icm models bench <alias>` to measure real latency on this machine.");
    Ok(())
}

// ---------------------------------------------------------------------------
// Interactive TUI view (shared between `icm models --tui` and `icm dashboard`)
// ---------------------------------------------------------------------------

#[cfg(feature = "tui")]
pub(crate) mod tui_view {
    use std::collections::HashMap;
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
        MeasuredBench, ModelCategory, ModelEntry, ModelStatus, activate_model_entry,
        benchmark_model_entry, download_model_entry, format_bytes, format_quality_stars,
        model_cache_dir, remove_cached_model, scan_catalog_with_hw,
    };
    use crate::config::{self, Config};
    use crate::hardware::{self, DetectedHardware};

    enum WorkerOutcome {
        Download {
            alias: String,
            result: Result<(), String>,
        },
        Bench {
            alias: String,
            result: Result<MeasuredBench, String>,
        },
    }

    /// Reusable state for the Models TUI view (embedded as Tab 7 in
    /// `icm dashboard` or run standalone via `icm models --tui`).
    pub struct ModelsViewState {
        pub entries: Vec<ModelEntry>,
        pub filter: Option<ModelCategory>,
        pub table_state: TableState,
        pub cache_dir: PathBuf,
        pub hardware: DetectedHardware,
        pub busy_label: Option<String>,
        pub busy_repo: Option<String>,
        pub measured: HashMap<String, MeasuredBench>,
        worker_rx: Option<Receiver<WorkerOutcome>>,
    }

    impl ModelsViewState {
        pub fn new(cfg: &Config) -> Self {
            let cache_dir = model_cache_dir();
            let hardware = hardware::detect_hardware();
            let entries = scan_catalog_with_hw(&cache_dir, cfg, &hardware);
            let mut table_state = TableState::default();
            if !entries.is_empty() {
                table_state.select(Some(0));
            }
            Self {
                entries,
                filter: None,
                table_state,
                cache_dir,
                hardware,
                busy_label: None,
                busy_repo: None,
                measured: HashMap::new(),
                worker_rx: None,
            }
        }

        pub fn refresh(&mut self, cfg: &Config) {
            let prev_alias = self.selected_entry().map(|e| e.alias.clone());
            self.entries = scan_catalog_with_hw(&self.cache_dir, cfg, &self.hardware);
            let visible_len = self.visible_indices().len();
            if visible_len == 0 {
                self.table_state.select(None);
                return;
            }
            if let Some(alias) = prev_alias
                && let Some(pos) = self
                    .visible_indices()
                    .iter()
                    .position(|&idx| self.entries[idx].alias == alias)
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
            if let Some(active) = &self.busy_label {
                return Err(format!("Busy: {active}"));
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
            self.busy_label = Some(format!("Downloading {alias}..."));
            self.busy_repo = Some(repo.clone());
            self.worker_rx = Some(rx);

            std::thread::spawn(move || {
                let res = download_model_entry(&entry, false).map_err(|e| e.to_string());
                let _ = tx.send(WorkerOutcome::Download {
                    alias: entry.alias,
                    result: res,
                });
            });

            Ok(format!("Downloading {alias} ({repo}) in background..."))
        }

        /// Start benchmarking the currently selected installed model on a
        /// background thread.
        pub fn start_bench_selected(&mut self) -> Result<String, String> {
            if let Some(active) = &self.busy_label {
                return Err(format!("Busy: {active}"));
            }
            let Some(entry) = self.selected_entry().cloned() else {
                return Err("No model selected".to_string());
            };
            if !entry.status.is_installed() {
                return Err(format!(
                    "{} is not installed yet — press `d` to download before benchmarking",
                    entry.alias
                ));
            }
            let (tx, rx) = mpsc::channel();
            let alias = entry.alias.clone();
            let repo = entry.repo_id.clone();
            self.busy_label = Some(format!("Benchmarking {alias}..."));
            self.busy_repo = Some(repo);
            self.worker_rx = Some(rx);

            std::thread::spawn(move || {
                let res = benchmark_model_entry(&entry).map_err(|e| e.to_string());
                let _ = tx.send(WorkerOutcome::Bench {
                    alias: entry.alias,
                    result: res,
                });
            });

            Ok(format!("Benchmarking {alias} on local hardware..."))
        }

        /// Poll the background download/benchmark worker without blocking.
        pub fn poll_worker(&mut self) -> Option<Result<String, String>> {
            let rx = self.worker_rx.as_ref()?;
            match rx.try_recv() {
                Ok(WorkerOutcome::Download { alias, result }) => {
                    self.busy_label = None;
                    self.busy_repo = None;
                    self.worker_rx = None;
                    self.refresh_from_disk_config();
                    match result {
                        Ok(()) => Some(Ok(format!("Downloaded {alias}"))),
                        Err(e) => Some(Err(format!("Download failed ({alias}): {e}"))),
                    }
                }
                Ok(WorkerOutcome::Bench { alias, result }) => {
                    self.busy_label = None;
                    self.busy_repo = None;
                    self.worker_rx = None;
                    match result {
                        Ok(m) => {
                            let summary = format!(
                                "Bench {alias}: load {}ms | infer {:.1}ms ({})",
                                m.load_ms, m.infer_ms, m.detail
                            );
                            self.measured.insert(alias, m);
                            Some(Ok(summary))
                        }
                        Err(e) => Some(Err(format!("Benchmark failed ({alias}): {e}"))),
                    }
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.busy_label = None;
                    self.busy_repo = None;
                    self.worker_rx = None;
                    Some(Err("Model worker terminated unexpectedly".to_string()))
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
                Constraint::Length(4), // Hardware + cache summary
                Constraint::Min(6),    // Model table
                Constraint::Length(7), // Selected model details + platform benchmarks
            ])
            .split(area);

        // 1. Summary header (2 lines: detected hardware + cache/filter status)
        let installed_count = state
            .entries
            .iter()
            .filter(|e| e.status.is_installed())
            .count();
        let total_bytes: u64 = state.entries.iter().map(|e| e.status.bytes_on_disk()).sum();
        let mut line1 = vec![
            Span::styled(" Hardware: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                state.hardware.summary(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "  |  Recommended preset: ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                state.hardware.tier.label(),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if let Some(busy) = &state.busy_label {
            line1.push(Span::styled(
                format!("  |  {busy}"),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        }

        let line2 = vec![
            Span::styled(" Cache:    ", Style::default().fg(Color::DarkGray)),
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
        let header = Paragraph::new(vec![Line::from(line1), Line::from(line2)]).block(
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
                let is_busy = state.busy_repo.as_deref().is_some_and(|r| r == e.repo_id);
                let (status_text, status_style, size_text) = if is_busy {
                    (
                        "working...",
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
                let flag_cell = if e.active {
                    Cell::from("★ active").style(
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )
                } else if e.recommended {
                    Cell::from("✦ rec").style(
                        Style::default()
                            .fg(Color::Green)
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

                Row::new(vec![
                    Cell::from(e.category.label()).style(Style::default().fg(cat_color)),
                    Cell::from(e.alias.clone())
                        .style(Style::default().add_modifier(Modifier::BOLD)),
                    quality_cell,
                    Cell::from(e.bench.cpu_x86).style(Style::default().fg(Color::Gray)),
                    Cell::from(e.bench.macos_m).style(Style::default().fg(Color::Cyan)),
                    Cell::from(e.bench.nvidia_gpu).style(Style::default().fg(Color::Green)),
                    Cell::from(status_text).style(status_style),
                    Cell::from(size_text),
                    flag_cell,
                ])
            })
            .collect();

        let table_header = Row::new(vec![
            "Category", "Alias", "Quality", "x86 CPU", "macOS M", "NVIDIA", "Status", "Size",
            "Flag",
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
                Constraint::Length(22),
                Constraint::Length(7),
                Constraint::Length(8),
                Constraint::Length(8),
                Constraint::Length(7),
                Constraint::Length(10),
                Constraint::Length(9),
                Constraint::Min(9),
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

        // 3. Selected model details + platform benchmarks + local measured bench
        let detail_lines = if let Some(sel) = state.selected_entry() {
            let config_hint = match sel.category {
                ModelCategory::Embedding => {
                    format!("[embeddings] model = \"{}\"", sel.model_id)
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
            let measured_span = if let Some(m) = state.measured.get(&sel.alias) {
                Span::styled(
                    format!(
                        "  |  Measured here: load {}ms, infer {:.1}ms ({})",
                        m.load_ms, m.infer_ms, m.detail
                    ),
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(
                    "  |  Press `b` to measure on this machine",
                    Style::default().fg(Color::DarkGray),
                )
            };
            vec![
                Line::from(vec![
                    Span::styled(" Model:       ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.repo_id.clone()),
                    Span::styled("  —  ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.description.clone()),
                    Span::styled("  [", Style::default().fg(Color::DarkGray)),
                    Span::styled(sel.languages.clone(), Style::default().fg(Color::White)),
                    Span::styled("]", Style::default().fg(Color::DarkGray)),
                ]),
                Line::from(vec![
                    Span::styled(" Benchmarks:  ", Style::default().fg(Color::DarkGray)),
                    Span::styled(quality_summary, Style::default().fg(Color::Yellow)),
                    Span::styled("  |  x86 CPU ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.bench.cpu_x86),
                    Span::styled("  |  macOS M ", Style::default().fg(Color::DarkGray)),
                    Span::styled(sel.bench.macos_m, Style::default().fg(Color::Cyan)),
                    Span::styled("  |  NVIDIA ", Style::default().fg(Color::DarkGray)),
                    Span::styled(sel.bench.nvidia_gpu, Style::default().fg(Color::Green)),
                    Span::styled("  |  RAM ", Style::default().fg(Color::DarkGray)),
                    Span::raw(sel.ram_est.clone()),
                    Span::styled(
                        format!(" ({})", sel.hardware.short_label()),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]),
                Line::from(vec![
                    Span::styled(" Config key:  ", Style::default().fg(Color::DarkGray)),
                    Span::styled(config_hint, Style::default().fg(Color::Cyan)),
                    measured_span,
                ]),
                Line::from(vec![
                    Span::styled(" Actions:     ", Style::default().fg(Color::DarkGray)),
                    Span::raw(
                        "d: download  |  b: bench locally  |  Enter/u: activate  |  x: remove  |  f: filter",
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
                    Instant::now() + Duration::from_secs(6),
                ));
            };

        loop {
            if let Some(outcome) = state.poll_worker() {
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
                            " q: quit | j/k: nav | f: filter | d: download | b: bench | Enter/u: activate | x: remove | r: refresh",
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
                    KeyCode::Char('b') => match state.start_bench_selected() {
                        Ok(msg) => set_status(&mut status_msg, msg, Color::Cyan),
                        Err(msg) => set_status(&mut status_msg, msg, Color::Yellow),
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
    fn scan_catalog_marks_active_recommended_and_extra_cached_folders() {
        let dir = tempfile::tempdir().unwrap();
        let extra_snap = dir
            .path()
            .join("models--custom-org--extra-model/snapshots/main");
        std::fs::create_dir_all(&extra_snap).unwrap();
        std::fs::write(extra_snap.join("model.onnx"), b"weights").unwrap();

        let mut cfg = Config::default();
        cfg.embeddings.model = "EmbeddingGemma300MQ4".into();
        cfg.recall.reranker = "local:bge-base".into();
        cfg.compression.mode = "onnx:tinybert".into();

        let hw = DetectedHardware {
            os: "macOS",
            arch: "aarch64",
            cpu_cores: 12,
            ram_gb: Some(24),
            gpu: hardware::GpuKind::AppleSilicon {
                chip: "Apple M3 Pro".into(),
            },
            tier: hardware::HardwareTier::High,
        };

        let entries = scan_catalog_with_hw(dir.path(), &cfg, &hw);
        assert!(find_entry(&entries, "gemma-300m-q4").unwrap().active);
        assert!(!find_entry(&entries, "gemma-300m").unwrap().active);
        assert!(find_entry(&entries, "bge-base").unwrap().active);
        assert!(find_entry(&entries, "tinybert").unwrap().active);
        assert!(find_entry(&entries, "e5-large").unwrap().recommended);
        assert!(find_entry(&entries, "bge-v2-m3").unwrap().recommended);
        assert!(find_entry(&entries, "llmlingua-2").unwrap().recommended);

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
        assert!(remove_cached_model(dir.path(), "../escape").is_err());
    }

    #[test]
    fn format_bytes_and_catalog_metadata_are_valid() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(4096), "4 KB");
        assert_eq!(format_bytes(178 * 1024 * 1024), "178.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        assert_eq!(format_quality_stars(5), "★★★★★");
        assert_eq!(format_quality_stars(4), "★★★★☆");
        assert_eq!(format_quality_stars(3), "★★★☆☆");

        let mut aliases = HashSet::new();
        for spec in CURATED_CATALOG {
            assert!(aliases.insert(spec.alias), "duplicate alias {}", spec.alias);
            assert!(
                (1..=5).contains(&spec.quality),
                "bad rating for {}",
                spec.alias
            );
            assert!(!spec.bench.cpu_x86.is_empty());
            assert!(!spec.bench.macos_m.is_empty());
            assert!(!spec.bench.nvidia_gpu.is_empty());
            assert!(!spec.ram_est.is_empty());
            assert!(!spec.languages.is_empty());
        }
    }

    #[cfg(feature = "embeddings")]
    #[test]
    fn every_curated_model_resolves_in_backend() {
        for spec in CURATED_CATALOG {
            match spec.category {
                ModelCategory::Embedding => {
                    icm_core::FastEmbedder::try_with_model(spec.model_id).unwrap_or_else(|e| {
                        panic!(
                            "embedding {} ({}) failed to resolve: {e}",
                            spec.alias, spec.model_id
                        )
                    });
                }
                ModelCategory::Reranker => {
                    icm_core::LocalReranker::try_with_model(spec.model_id).unwrap_or_else(|e| {
                        panic!(
                            "reranker {} ({}) failed to resolve: {e}",
                            spec.alias, spec.model_id
                        )
                    });
                }
                ModelCategory::Compressor => {
                    icm_core::OnnxCompressor::try_with_model(spec.model_id).unwrap_or_else(|e| {
                        panic!(
                            "compressor {} ({}) failed to resolve: {e}",
                            spec.alias, spec.model_id
                        )
                    });
                }
                ModelCategory::Other => {}
            }
        }
    }
}
