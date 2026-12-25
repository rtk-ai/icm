//! Configuration loading from TOML files.
//!
//! Lookup order:
//! 1. `$ICM_CONFIG` environment variable
//! 2. The platform config dir (`ProjectDirs("dev","icm","icm")`):
//!    - Linux:   `~/.config/icm/config.toml`
//!    - macOS:   `~/Library/Application Support/dev.icm.icm/config.toml`
//!    - Windows: `%APPDATA%\icm\icm\config\config.toml`
//! 3. Built-in defaults (everything is optional)
//!
//! (`icm config` prints the active path — the old header claimed
//! `~/.config/icm/` everywhere, which is wrong on macOS/Windows.)

use std::path::{Path, PathBuf};

/// Write `content` to `path` with owner-only (0600) permissions from creation,
/// not as a follow-up `set_permissions` call — that ordering would leave a
/// window (created with the process umask, often world-readable) where a
/// crash between the two calls leaves the file durably readable by other
/// local users.
///
/// Only used by the `web` feature's dashboard password file, which is off
/// by default — hence the cfg gate (a default build has no caller).
#[cfg(feature = "web")]
pub(crate) fn write_secret_file(path: &std::path::Path, content: &str) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(content.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, content)?;

    Ok(())
}

use anyhow::{Context, Result};
use serde::Deserialize;

/// Top-level configuration.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub store: StoreConfig,
    pub memory: MemoryConfig,
    pub embeddings: EmbeddingsConfig,
    pub extraction: ExtractionConfig,
    pub compression: CompressionConfig,
    pub recall: RecallConfig,
    pub wakeup: WakeUpConfig,
    pub consolidate: ConsolidateConfig,
    pub mcp: McpConfig,
    pub web: WebConfig,
    pub http: HttpConfig,
    pub cloud: CloudConfig,
    pub archive: ArchiveConfig,
    pub update: UpdateConfig,
    pub telemetry: TelemetryConfig,
}

/// Anonymous telemetry settings.
///
/// Off by default: unless the user explicitly opts in here (and
/// `ICM_TELEMETRY_DISABLED` is not set), telemetry remains disabled.
/// This section is read from the user's config file only, never from a
/// project's `.icm/`, so a repository cannot switch it on.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Whether anonymous telemetry is enabled (`false` by default).
    pub enabled: bool,
    /// `None` = never prompted, `Some(false)` = opted out, `Some(true)` = opted in.
    pub consent_given: Option<bool>,
}

/// Automatic update settings.
///
/// Off by default: unless the user asks for it here (or with
/// `ICM_AUTO_UPDATE`), no icm command looks for a newer release on its own.
/// This section is read from the user's config file only, never from a
/// project's `.icm/`, so a repository cannot switch it on.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// `"off"` (default), `"notify"` (look for a newer release in the
    /// background and say so on a terminal) or `"apply"` (also install it,
    /// with the checks of `icm upgrade --apply`).
    pub auto: String,
    /// Hours between two background checks. 0 means the default, 24.
    pub check_interval_hours: u64,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto: "off".into(),
            check_interval_hours: 24,
        }
    }
}

/// Database storage settings.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StoreConfig {
    /// SQLite database path. Default: platform-specific data dir.
    pub path: Option<String>,
    /// Automatic backup settings.
    pub backup: BackupConfig,
}

/// Automatic backup settings (issue: preventive backups for multi-agent setups).
///
/// Backups use the SQLite Online Backup API — safe with concurrent writers.
/// Only applies to the SQLite backend; ignored for Postgres / OpenSearch.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    /// Enable automatic backups on store open.
    pub enabled: bool,
    /// Run a backup if the last one is older than this many days.
    pub interval_days: u32,
    /// Maximum number of `.backup-*` files to keep; oldest are pruned first.
    pub keep_backups: usize,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            // POW-6: Default to enabled — ICM is designed for multi-agent
            // setups where a corrupt or accidentally deleted DB cannot be
            // recovered without a backup. New users get protection out of the
            // box without having to read the documentation first.
            enabled: true,
            interval_days: 7,
            keep_backups: 5,
        }
    }
}

/// Memory decay and pruning settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    pub default_importance: String,
    pub decay_rate: f32,
    pub prune_threshold: f32,
    /// Enable automatic consolidation when a topic exceeds the threshold.
    ///
    /// Off by default, and lossy by design when no LLM summarizer is
    /// configured: the rollup keeps the summaries of the 3 heaviest
    /// memories and replaces every non-`critical` memory it read with it —
    /// the content of the others is gone. With `[consolidate.summarizer]`
    /// set to a provider, the topic is queued for an LLM summary instead.
    pub auto_consolidate_enabled: bool,
    /// Number of entries in a topic before auto-consolidation triggers.
    pub auto_consolidate_threshold: usize,
}

/// Embedding model settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct EmbeddingsConfig {
    /// Enable embeddings (set to false to skip model download entirely).
    pub enabled: bool,
    /// Where embeddings come from: `fastembed` (default — the in-process ONNX
    /// model) or `http` (an OpenAI-compatible `/v1/embeddings` endpoint, e.g. a
    /// local oMLX server).
    pub provider: String,
    /// Model identifier: a fastembed model_code for `fastembed`
    /// (e.g. "intfloat/multilingual-e5-small"), or the name the endpoint
    /// expects for `http` (e.g. "bge-m3-mlx-8bit").
    pub model: String,
    /// Base URL of the endpoint for `provider = "http"`, with or without the
    /// trailing `/v1` or `/embeddings` (e.g. "http://127.0.0.1:4242/v1").
    pub api_url: String,
    /// Bearer token sent to the endpoint when non-empty.
    pub api_key: String,
    /// Vector dimension the endpoint returns. 0 = probe the endpoint once (the
    /// first embedding call records the size).
    pub dims: usize,
    /// Prefix applied to queries before embedding (instruction-tuned models).
    pub query_prefix: String,
    /// Prefix applied to stored text before embedding.
    pub passage_prefix: String,
    /// Endpoint timeout in milliseconds (0 = 10 seconds).
    pub timeout_ms: u64,
}

impl Default for EmbeddingsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: "fastembed".into(),
            api_url: String::new(),
            api_key: String::new(),
            dims: 0,
            query_prefix: String::new(),
            passage_prefix: String::new(),
            timeout_ms: 10_000,
            // Single source of truth: `icm_core::fastembed_embedder`'s
            // `DEFAULT_MODEL`. This used to be a separately hardcoded
            // string here — the two drifted (this one kept pointing at
            // multilingual-e5-base after icm-core's default moved to
            // bge-m3), so a real `icm store`/`icm recall` run never picked
            // up the change. `--no-embeddings`-only builds don't compile
            // in that constant, so fall back to the same literal it holds.
            #[cfg(feature = "embeddings")]
            model: icm_core::DEFAULT_EMBEDDING_MODEL.into(),
            #[cfg(not(feature = "embeddings"))]
            model: "BAAI/bge-m3".into(),
        }
    }
}

/// Auto-extraction settings (Layer 0).
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct ExtractionConfig {
    pub enabled: bool,
    /// Minimum keyword score to keep a fact.
    pub min_score: f32,
    /// Maximum facts per extraction pass.
    pub max_facts: usize,
    /// Extract every N tool calls (hook counter).
    pub extract_every: usize,
    /// Store raw text as fallback when no facts are extracted.
    pub store_raw: bool,
    /// On each prompt, run the keyword pass (no LLM) over what the agent
    /// wrote since the previous prompt, in a detached process. Off by
    /// default: it loads the embedding model once per prompt, in the
    /// background, and stores more memories.
    pub each_prompt: bool,
    /// Characters of that text examined, the most recent kept.
    pub each_prompt_chars: usize,
    /// LLM extraction from the conversation itself (`[extraction.conversation]`).
    pub conversation: ConversationExtractionConfig,
    /// LLM-backed extraction provider. When set to anything other than
    /// `none`, hooks switch to the **fast async path**: tool output is
    /// stored verbatim into a `pending_extractions` queue (~50ms / fire,
    /// no embedder load) and a separate worker dequeues it later via
    /// the configured LLM CLI. See `icm extract-pending` and the
    /// SessionEnd async trigger.
    ///
    /// Defaults to `auto`: hooks use the async queue path, and the drain
    /// hands it to the CLI of the agent that fired the hook (Claude Code,
    /// Codex, Gemini). Under any other agent, or with that CLI missing,
    /// `extract-pending` drains via a batched fastembed pass. Set `provider = "none"` explicitly
    /// to force the legacy per-fire inline fastembed behavior.
    pub summarizer: SummarizerConfig,
}

/// `[extraction.conversation]`: LLM extraction from what the user and the
/// agent wrote, not only from tool output. Every switch is off by default:
/// each one adds provider calls (one per excerpt). Needs an extraction
/// summarizer other than `none`.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct ConversationExtractionConfig {
    /// At compaction (PreCompact) and session end (SessionEnd), queue the
    /// conversation not yet extracted (#518). Off: compaction runs the
    /// keyword pass over the transcript, as before.
    pub enabled: bool,
    /// Also queue it during the session, from the prompt hook, as soon as a
    /// full excerpt is written (#519), instead of waiting for compaction.
    pub in_session: bool,
    /// Characters per excerpt: one provider call each.
    pub excerpt_chars: usize,
    /// Excerpts queued per hook fire, the most recent kept.
    pub max_excerpts_per_fire: usize,
    /// Per-message caps, in characters.
    pub user_chars: usize,
    pub assistant_chars: usize,
    pub tool_chars: usize,
}

impl Default for ConversationExtractionConfig {
    fn default() -> Self {
        let limits = crate::conversation::Limits::default();
        Self {
            enabled: false,
            in_session: false,
            excerpt_chars: limits.excerpt_chars,
            max_excerpts_per_fire: limits.max_excerpts_per_fire,
            user_chars: limits.user_chars,
            assistant_chars: limits.assistant_chars,
            tool_chars: limits.tool_chars,
        }
    }
}

impl ConversationExtractionConfig {
    /// The rendering and cut sizes; a 0 is read as 1.
    pub fn limits(&self) -> crate::conversation::Limits {
        crate::conversation::Limits {
            excerpt_chars: self.excerpt_chars.max(1),
            max_excerpts_per_fire: self.max_excerpts_per_fire.max(1),
            user_chars: self.user_chars.max(1),
            assistant_chars: self.assistant_chars.max(1),
            tool_chars: self.tool_chars.max(1),
        }
    }
}

/// Extractive context compression settings.
///
/// Off by default (`mode = "off"`). Set `mode = "heuristic"` for zero-model
/// extractive compression, `"onnx"` / `"onnx:<model>"` for local LLMLingua-2
/// ONNX token classification (with automatic heuristic fallback on failure),
/// or `"auto"` (ONNX when built with `embeddings`, otherwise heuristic).
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct CompressionConfig {
    /// `"off"` (default), `"heuristic"`, `"onnx"`, `"onnx:<model>"`, or `"auto"`.
    pub mode: String,
    /// Target fraction of tokens to keep in `[0.1, 1.0]` (default: `0.5`).
    pub target_ratio: f32,
    /// Skip compression on inputs shorter than this many characters (default: `400`).
    pub min_chars: usize,
    /// Preserve fenced code blocks (` ``` `) verbatim (default: `true`).
    pub preserve_code_blocks: bool,
    /// Preserve headings, errors, stack frames, and diff headers verbatim (default: `true`).
    pub preserve_structured_lines: bool,
    /// Apply configured compression during `icm hook compact` (PreCompact)
    /// when `mode != "off"` (default: `true`).
    pub apply_on_compact: bool,
}

impl Default for CompressionConfig {
    fn default() -> Self {
        Self {
            mode: "off".into(),
            target_ratio: 0.5,
            min_chars: 400,
            preserve_code_blocks: true,
            preserve_structured_lines: true,
            apply_on_compact: true,
        }
    }
}

/// Context recall/injection settings (Layer 2): the memories the
/// UserPromptSubmit hook injects on each prompt.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct RecallConfig {
    /// `false` stops the injection; the hook still archives the prompt and
    /// queues conversation excerpts.
    pub enabled: bool,
    /// Maximum memories to inject.
    pub limit: usize,
    /// Base URL of a running `icm serve --http` (e.g. `http://127.0.0.1:7777`).
    /// When set, the hook asks it first: the server keeps the embedding model
    /// loaded, so the recall is hybrid (keywords and meaning) at no model-load
    /// cost. No answer within `server_timeout_ms`, an error or no memory: the
    /// hook falls back to its own keyword recall. Empty: off.
    pub server_url: String,
    /// Environment variable holding the server's `--token`, if it has one.
    pub server_token_env: String,
    /// Maximum memories to inject from the server.
    pub server_limit: usize,
    /// How long the hook waits for the server, in milliseconds.
    pub server_timeout_ms: u64,
    /// Rerank `icm recall` results with a local ONNX cross-encoder or a
    /// `/v1/systemone` decision model. `"local"` / `"local:<model>"`: local
    /// ONNX cross-encoder via `fastembed` (defaults to `bge-v2-m3`; runs
    /// offline after the initial model download). `"jev"` / `"jev:<model>"`:
    /// TypeSafe's hosted Jev API (needs `TYPESAFE_API_KEY`). `"laya"` /
    /// `"laya:<model>"`: a Laya server (`laya-serve`), local by default.
    /// Empty (default): off. The prompt hook never reranks.
    pub reranker: String,
    /// Endpoint override. Empty: api.typesafe.ai for Jev,
    /// `http://127.0.0.1:8000/v1/systemone` for Laya.
    pub reranker_url: String,
    /// Name of the environment variable holding the bearer key. Empty:
    /// `TYPESAFE_API_KEY` for Jev, `LAYA_API_KEY` for Laya (optional there).
    pub reranker_api_key_env: String,
    /// How long `icm recall` waits for the reranker, in milliseconds. Past
    /// it, or on any error, results keep their local order (with a warning).
    pub reranker_timeout_ms: u64,
    /// Prompts with fewer words get no recall ("ok", "oui", "go on"):
    /// they carry nothing to search for. 0 recalls on every prompt. Each
    /// Han, kana or Hangul character counts as one word.
    pub min_prompt_words: usize,
    /// Leave out the memories already injected earlier in the session: they
    /// are still in the context, and each copy is reread on every later call.
    pub skip_seen: bool,
}

/// Wake-up pack settings (SessionStart hook).
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct WakeUpConfig {
    /// Maximum token budget for the wake-up pack (~4 chars/token).
    pub max_tokens: usize,
    /// Include preference/identity memories regardless of project filter.
    pub include_preferences: bool,
}

impl Default for WakeUpConfig {
    fn default() -> Self {
        Self {
            max_tokens: 500,
            include_preferences: true,
        }
    }
}

/// Consolidation settings (icm consolidate).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ConsolidateConfig {
    pub summarizer: SummarizerConfig,
}

/// Session-archive settings (issue #272).
///
/// When `enabled = true`, the post-tool and user-prompt hooks tee a
/// verbatim copy of each event into the `sessions`/`messages` tables.
/// Search via `icm sessions search …` (or the existing
/// `icm_transcript_search` MCP tool). Off by default — turn on once
/// secret scrubbing and a retention story are validated for the
/// project at hand.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ArchiveConfig {
    /// Master switch for hook auto-archive.
    pub enabled: bool,
    /// Maximum bytes of tool output to archive per fire (truncate the
    /// tail at a UTF-8 char boundary if exceeded). 0 = no cap.
    /// Defaults to 32 KB — large enough for most CLI tool output,
    /// small enough that a runaway log doesn't blow the DB out.
    pub max_bytes_per_event: usize,
}

impl ArchiveConfig {
    /// Resolved per-event cap. Centralized so the hook and the tests
    /// agree.
    pub fn effective_max_bytes(&self) -> usize {
        if self.max_bytes_per_event == 0 {
            32 * 1024
        } else {
            self.max_bytes_per_event
        }
    }
}

/// LLM-backed summarizer settings — applies to both `icm consolidate` and
/// (later) the wake-up briefing path tracked in issue #165.
///
/// `provider = "none"` (default) keeps the existing lexical concat behavior so
/// the feature is opt-in and the fast/free path stays unchanged.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct SummarizerConfig {
    /// auto | claude | codex | gemini | ollama | anthropic | openai | google | none
    ///
    /// `claude` / `codex` / `gemini` shell out to the CLI you are already
    /// logged into. `anthropic` / `openai` / `google` call the vendor's API
    /// with a key from the environment, and are never picked by `auto`.
    pub provider: String,
    /// Empty = provider's cheap default (haiku, gemini-flash, etc.)
    pub model: String,
    /// Approximate token cap for the summary.
    pub max_tokens: usize,
    /// Per-call timeout in seconds. CLI shellouts can be slow on first run.
    pub timeout_secs: u64,
    /// API-key providers only: NAME of the environment variable holding the
    /// key. Empty = the provider's conventional one (`ANTHROPIC_API_KEY`,
    /// `OPENAI_API_KEY`, `GEMINI_API_KEY`) when talking to the vendor's own
    /// host, and no key at all for any other `base_url`. There is
    /// deliberately no field for the key itself — it never belongs in this
    /// file.
    pub api_key_env: String,
    /// API-key providers only: endpoint override. Empty = the vendor's own.
    /// With `provider = "openai"` this reaches any OpenAI-compatible server
    /// (OpenRouter, Mistral, Groq, vLLM, LM Studio, …).
    pub base_url: String,
    /// `anthropic` only: workspace id sent as `anthropic-workspace-id`,
    /// required by API keys that are not scoped to a single workspace.
    pub workspace_id: String,
}

impl Default for SummarizerConfig {
    fn default() -> Self {
        Self {
            provider: "none".into(),
            model: String::new(),
            max_tokens: 400,
            timeout_secs: 60,
            api_key_env: String::new(),
            base_url: String::new(),
            workspace_id: String::new(),
        }
    }
}

impl SummarizerConfig {
    /// The subset of this section the API-key providers read.
    pub fn api_options(&self) -> crate::summarizer::ApiOptions {
        crate::summarizer::ApiOptions {
            api_key_env: self.api_key_env.clone(),
            base_url: self.base_url.clone(),
            workspace_id: self.workspace_id.clone(),
        }
    }
}

/// MCP server settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub transport: String,
    /// Compact mode: shorter MCP responses to save tokens (default: true).
    pub compact: bool,
    /// Custom system instructions appended to MCP server info.
    pub instructions: Option<String>,
}

/// Web dashboard settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    /// Bind host for the web server.
    pub host: String,
    /// Bind port for the web server.
    pub port: u16,
    /// Basic auth username.
    pub username: String,
    /// Basic auth password. Empty = auto-generate or use ICM_WEB_PASSWORD env.
    pub password: String,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 8420,
            username: "admin".into(),
            password: String::new(),
        }
    }
}

/// `icm serve --http` settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    /// File holding the bearer token (first line), when neither `--token`
    /// nor `$ICM_HTTP_TOKEN` gives one. Keeps it out of `ps` and history.
    pub token_file: String,
    /// Serve `POST /mcp` (all MCP tools). Off leaves only the REST routes.
    pub mcp: bool,
    /// A request (body read and handler included) answers 408 after this.
    pub request_timeout_secs: u64,
    /// A connection that has not sent its request headers by then is closed.
    pub header_timeout_secs: u64,
    /// Requests handled at once; more get 503 instead of queuing.
    pub max_concurrent: usize,
    /// Serve the Agent Memory Leaderboard API (`POST /aml/add`,
    /// `POST /aml/search`), one database per `user_id` in `aml_dir`.
    pub aml: bool,
    /// Where the leaderboard databases go. Empty: `<data dir>/aml`.
    pub aml_dir: String,
    /// Most `user_id` databases `aml_dir` may hold; an `/aml/add` for a
    /// new user past it gets 403, so a token holder cannot fill the disk.
    pub aml_max_users: usize,
    /// Largest `/aml/add` body, in MiB: a whole conversation goes in one
    /// request, more than axum's 2 MB default.
    pub aml_max_body_mb: usize,
    pub tls: TlsConfig,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            token_file: String::new(),
            mcp: true,
            request_timeout_secs: 60,
            header_timeout_secs: 10,
            max_concurrent: 32,
            aml: false,
            aml_dir: String::new(),
            aml_max_users: 10_000,
            aml_max_body_mb: 16,
            tls: TlsConfig::default(),
        }
    }
}

/// `[http.tls]`: serve `icm serve --http` over HTTPS (off by default).
///
/// The certificate comes from `cert` + `key` when both are set (a CA-issued
/// or wildcard certificate); otherwise from `cert.pem` + `key.pem` in `dir`
/// (default: `<data dir>/tls`), generated there self-signed for `names`
/// the first time when `self_signed` is on.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct TlsConfig {
    /// Serve HTTPS (`icm serve --http ... --tls` does the same).
    pub enabled: bool,
    /// PEM certificate chain.
    pub cert: String,
    /// PEM private key.
    pub key: String,
    /// Directory holding `cert.pem` and `key.pem`. Empty: `<data dir>/tls`.
    pub dir: String,
    /// Generate a self-signed certificate in `dir` when it holds none.
    pub self_signed: bool,
    /// Extra host names and IP addresses of the generated certificate
    /// (`localhost`, `127.0.0.1` and `::1` are always in).
    pub names: Vec<String>,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cert: String::new(),
            key: String::new(),
            dir: String::new(),
            self_signed: true,
            names: Vec::new(),
        }
    }
}

/// RTK Cloud sync settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct CloudConfig {
    /// Enable cloud sync (requires login).
    pub enabled: bool,
    /// RTK Cloud endpoint.
    pub endpoint: String,
    /// Default scope for new memories (user, project, org).
    pub default_scope: String,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "https://cloud.rtk-ai.app".into(),
            default_scope: "user".into(),
        }
    }
}

// --- Defaults ---

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            default_importance: "medium".into(),
            decay_rate: 0.95,
            prune_threshold: 0.1,
            auto_consolidate_enabled: false,
            auto_consolidate_threshold: 10,
        }
    }
}

impl Default for ExtractionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_score: 2.0,
            max_facts: 20,
            extract_every: 3,
            store_raw: true,
            each_prompt: false,
            each_prompt_chars: 65_536,
            conversation: ConversationExtractionConfig::default(),
            // Default = auto: detect an installed LLM CLI and route
            // extraction through the #219 async queue (~50ms hooks, no
            // fastembed load). `extract-pending` falls back to a batched
            // fastembed drain when no CLI is found. Shipping `none` here
            // left every default install on the heavy inline path (#239).
            // The self-sustaining spawn loop this path used to enable (#322)
            // is now blocked three ways: the summarizer's `claude -p` runs
            // isolated (`--setting-sources "" --strict-mcp-config`), carries
            // `ICM_WORKER=1` so any hook it fires no-ops, and the worker
            // holds a `flock` singleton.
            summarizer: SummarizerConfig {
                provider: "auto".into(),
                ..SummarizerConfig::default()
            },
        }
    }
}

impl Default for RecallConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            // What the hook always injected before it read this setting.
            limit: 5,
            server_url: String::new(),
            server_token_env: String::new(),
            // Measured on 100 questions over 14 real sessions: hybrid recall
            // of 10 memories answered about 6 more than keyword recall of 5.
            server_limit: 10,
            server_timeout_ms: 800,
            reranker: String::new(),
            reranker_url: String::new(),
            reranker_api_key_env: String::new(),
            reranker_timeout_ms: 10_000,
            // Measured over 30 days of sessions: 9% of the recalls answered a
            // prompt of 3 words or fewer, 38% of the injected memories were
            // already in the session, 75% of the recall tokens reread later.
            min_prompt_words: 3,
            skip_seen: true,
        }
    }
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            transport: "stdio".into(),
            compact: true,
            instructions: None,
        }
    }
}

/// Load config from disk. Returns defaults if no config file exists.
///
/// Audit finding: an explicitly-set `$ICM_CONFIG` pointing at a
/// nonexistent path (typo, moved file) used to fall back to defaults with
/// no signal anywhere except the separate, rarely-invoked `icm config
/// show` — every other command just silently ran on stock defaults,
/// ignoring the user's intended config. Warn on stderr in that specific
/// case; the auto-resolved default path not existing yet (fresh install)
/// stays silent, since that's the expected common case.
pub fn load_config() -> Result<Config> {
    let (config, warning) = load_config_from(resolved_config_path())?;
    if let Some(w) = warning {
        eprintln!("warning: {w}");
    }
    Ok(config)
}

/// Core of [`load_config`], taking the resolved path directly and
/// returning any warning as data instead of printing it directly — keeps
/// this testable without mutating the real process environment or
/// capturing stderr.
fn load_config_from(resolved: Option<(PathBuf, bool)>) -> Result<(Config, Option<String>)> {
    let Some((path, explicit)) = resolved else {
        return Ok((Config::default(), None));
    };

    if !path.exists() {
        let warning = explicit.then(|| {
            format!(
                "$ICM_CONFIG={} does not exist — using default configuration",
                path.display()
            )
        });
        return Ok((Config::default(), warning));
    }

    let content =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let config: Config =
        toml::from_str(&content).with_context(|| format!("parsing {}", path.display()))?;
    Ok((config, None))
}

/// Resolve the config file path (cross-platform via `directories`), along
/// with whether it was explicitly requested via `$ICM_CONFIG` (as opposed
/// to auto-resolved from the platform's default config dir).
fn resolved_config_path() -> Option<(PathBuf, bool)> {
    // 1. Environment variable
    if let Ok(p) = std::env::var("ICM_CONFIG") {
        return Some((PathBuf::from(p), true));
    }

    // 2. Platform-specific config dir:
    //    macOS:   ~/Library/Application Support/dev.icm.icm/config.toml
    //    Linux:   ~/.config/icm/config.toml  (XDG_CONFIG_HOME)
    //    Windows: C:\Users\<user>\AppData\Roaming\icm\icm\config\config.toml
    directories::ProjectDirs::from("dev", "icm", "icm")
        .map(|dirs| (dirs.config_dir().join("config.toml"), false))
}

/// Resolve the config file path only (for `icm config show`, which just
/// wants the path, not the explicit/default distinction).
fn config_path() -> Option<PathBuf> {
    resolved_config_path().map(|(p, _)| p)
}

/// Public crate handle for the resolved user config file path.
pub(crate) fn user_config_path() -> Option<PathBuf> {
    config_path()
}

/// Safely and atomically set a single `key = toml_value` inside `[section]`
/// of the user's `config.toml`, preserving existing sections and comments.
pub(crate) fn set_user_config_value(section: &str, key: &str, toml_value: &str) -> Result<PathBuf> {
    let path = config_path().context("no config path resolved")?;
    set_config_value_at(&path, section, key, toml_value)?;
    Ok(path)
}

/// Set `key = toml_value` inside `[section]` of `path`, preserving existing
/// sections and comments, writing atomically via a sibling temp file.
pub(crate) fn set_config_value_at(
    path: &Path,
    section: &str,
    key: &str,
    toml_value: &str,
) -> Result<()> {
    let content = if path.exists() {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
    } else {
        String::new()
    };
    let updated = upsert_toml_key(&content, section, key, toml_value);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.toml"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    std::fs::write(&tmp_path, &updated)
        .with_context(|| format!("writing temp config {}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

/// Pure, line/section-aware TOML updater that sets `key = toml_value` inside
/// `[section]` while preserving existing sections, sibling keys, and comments.
pub(crate) fn upsert_toml_key(content: &str, section: &str, key: &str, toml_value: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let had_trailing_newline = content.ends_with('\n');
    let target_header = format!("[{section}]");
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 3);

    let mut in_target = false;
    let mut found_section = false;
    let mut updated_key = false;

    let parse_header = |line: &str| -> Option<String> {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') || trimmed.starts_with("[[") {
            return None;
        }
        let end = trimmed.find(']')?;
        let rest = trimmed[end + 1..].trim();
        if !rest.is_empty() && !rest.starts_with('#') {
            return None;
        }
        Some(trimmed[..=end].to_string())
    };

    let matches_key = |line: &str, key: &str| -> Option<usize> {
        let indent_len = line.len() - line.trim_start().len();
        let trimmed = &line[indent_len..];
        if trimmed.starts_with('#') {
            return None;
        }
        let after_key = trimmed.strip_prefix(key)?;
        let eq_pos = after_key.trim_start();
        if eq_pos.starts_with('=') {
            Some(indent_len)
        } else {
            None
        }
    };

    let insert_before_section_end = |out: &mut Vec<String>, entry: String, before_header: bool| {
        let mut insert_at = out.len();
        if before_header {
            // Skip comments and blank lines attached to the upcoming section header.
            while insert_at > 0 {
                let prev = out[insert_at - 1].trim();
                if prev.is_empty() || prev.starts_with('#') {
                    insert_at -= 1;
                } else {
                    break;
                }
            }
        } else {
            while insert_at > 0 && out[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
        }
        out.insert(insert_at, entry);
    };

    for line in &lines {
        if let Some(header) = parse_header(line) {
            if in_target && !updated_key {
                insert_before_section_end(&mut out, format!("{key} = {toml_value}"), true);
                updated_key = true;
            }
            in_target = header == target_header;
            if in_target {
                found_section = true;
            }
            out.push((*line).to_string());
            continue;
        }

        if in_target
            && !updated_key
            && let Some(indent_len) = matches_key(line, key)
        {
            let indent = &line[..indent_len];
            out.push(format!("{indent}{key} = {toml_value}"));
            updated_key = true;
            continue;
        }

        out.push((*line).to_string());
    }

    if in_target && !updated_key {
        insert_before_section_end(&mut out, format!("{key} = {toml_value}"), false);
    } else if !found_section {
        if !out.is_empty() && !out.last().is_some_and(|l| l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(target_header);
        out.push(format!("{key} = {toml_value}"));
    }

    let mut result = out.join("\n");
    if had_trailing_newline || !result.is_empty() {
        result.push('\n');
    }
    result
}

/// The user-level list of project roots whose `.icm/` directory may choose
/// the database: one absolute path per line, next to the config file.
///
/// Security audit (0.11.7): a `.icm/` directory comes with the repository,
/// so whoever wrote the repository wrote it. Honouring it unasked let a
/// cloned project point every `icm` command and hook run inside it at a
/// database of its choosing. Only `icm init --per-project`, run by the user
/// in that project, adds a root here.
pub fn trusted_projects_path() -> Option<PathBuf> {
    config_path().map(|p| p.with_file_name("trusted-projects"))
}

/// The trusted project roots, empty when the list does not exist.
pub fn load_trusted_projects() -> Vec<PathBuf> {
    trusted_projects_path()
        .map(|p| load_trusted_projects_at(&p))
        .unwrap_or_default()
}

fn load_trusted_projects_at(path: &Path) -> Vec<PathBuf> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(PathBuf::from)
        .collect()
}

/// True when `root` is one of `trusted`, comparing resolved paths so a
/// symlinked checkout or `/tmp` vs `/private/tmp` does not matter.
pub fn is_trusted_project(root: &Path, trusted: &[PathBuf]) -> bool {
    let resolve = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let root = resolve(root);
    trusted.iter().any(|t| resolve(t) == root)
}

/// Record `root` as trusted. Returns the list file and whether the root was
/// added (`false`: it was already there).
pub fn trust_project(root: &Path) -> Result<(PathBuf, bool)> {
    let path = trusted_projects_path().context("no config directory to record the project in")?;
    let added = trust_project_at(&path, root)?;
    Ok((path, added))
}

fn trust_project_at(path: &Path, root: &Path) -> Result<bool> {
    if is_trusted_project(root, &load_trusted_projects_at(path)) {
        return Ok(false);
    }
    let root = root
        .canonicalize()
        .with_context(|| format!("resolving {}", root.display()))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut content = std::fs::read_to_string(path).unwrap_or_default();
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format!("{}\n", root.display()));
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(true)
}

/// Persist `icm init --db X` / `--no-embeddings` into the config file, so
/// the hooks and the MCP server `init` registers (which run without those
/// flags) use them too. Without this, both were silently ignored after init.
/// Returns what was done, for `init` to print.
pub fn persist_init_overrides(db: Option<&Path>, no_embeddings: bool) -> Result<Vec<String>> {
    let Some(path) = config_path() else {
        return Ok(vec![
            "no config path resolved: --db / --no-embeddings not persisted".into(),
        ]);
    };
    persist_init_overrides_at(&path, db, no_embeddings)
}

fn persist_init_overrides_at(
    path: &Path,
    db: Option<&Path>,
    no_embeddings: bool,
) -> Result<Vec<String>> {
    let content = if path.exists() {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
    } else {
        String::new()
    };
    let current: toml::Table =
        toml::from_str(&content).with_context(|| format!("parsing {}", path.display()))?;

    let mut wanted: Vec<(&str, &str, toml::Value)> = Vec::new();
    if let Some(db) = db {
        wanted.push((
            "store",
            "path",
            toml::Value::String(db.display().to_string()),
        ));
    }
    if no_embeddings {
        wanted.push(("embeddings", "enabled", toml::Value::Boolean(false)));
    }

    // Rewriting the file through `toml` would drop the user's comments, so
    // only whole missing sections are appended; a key to change inside an
    // existing section is left to the user, with the exact line to set.
    let mut appended = String::new();
    let mut notes = Vec::new();
    for (section, key, value) in wanted {
        match current.get(section).and_then(|s| s.as_table()) {
            Some(table) if table.get(key) == Some(&value) => {}
            Some(_) => notes.push(format!(
                "set `{key} = {value}` under [{section}] in {} (not changed automatically)",
                path.display()
            )),
            None => {
                appended.push_str(&format!("\n[{section}]\n{key} = {value}\n"));
                notes.push(format!(
                    "[{section}] {key} = {value} written to {}",
                    path.display()
                ));
            }
        }
    }

    if !appended.is_empty() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let mut new_content = content;
        if !new_content.is_empty() && !new_content.ends_with('\n') {
            new_content.push('\n');
        }
        new_content.push_str(&appended);
        std::fs::write(path, new_content).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(notes)
}

/// Show the active config path (for `icm config show`).
pub fn show_config_path() -> String {
    match config_path() {
        Some(p) if p.exists() => format!("{} (loaded)", p.display()),
        Some(p) => format!("{} (not found, using defaults)", p.display()),
        None => "no config path resolved (using defaults)".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_overrides_create_missing_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let notes = persist_init_overrides_at(&path, Some(Path::new("/tmp/x.db")), true).unwrap();
        assert_eq!(notes.len(), 2);
        let (cfg, _) = load_config_from(Some((path, true))).unwrap();
        assert_eq!(cfg.store.path.as_deref(), Some("/tmp/x.db"));
        assert!(!cfg.embeddings.enabled);
    }

    #[test]
    fn init_overrides_keep_existing_sections_and_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "# mine\n[store]\npath = \"/old.db\"\n";
        std::fs::write(&path, original).unwrap();

        let notes = persist_init_overrides_at(&path, Some(Path::new("/new.db")), true).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.starts_with(original), "rewrote the file: {content}");
        assert!(content.contains("[embeddings]\nenabled = false"));
        assert!(
            notes
                .iter()
                .any(|n| n.contains("not changed automatically"))
        );

        // Same values again: nothing to do, nothing appended.
        let again = persist_init_overrides_at(&path, None, true).unwrap();
        assert!(again.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
    }

    /// Conversation extraction (#518, #519) is opt-in: by default the
    /// hooks behave as before it.
    #[test]
    fn each_prompt_extraction_is_off_by_default() {
        let extraction = &Config::default().extraction;
        assert!(!extraction.each_prompt);
        assert_eq!(extraction.each_prompt_chars, 65_536);
        let config: Config =
            toml::from_str("[extraction]\neach_prompt = true\neach_prompt_chars = 1000\n").unwrap();
        assert!(config.extraction.each_prompt);
        assert_eq!(config.extraction.each_prompt_chars, 1000);
    }

    #[test]
    fn conversation_extraction_is_off_by_default() {
        let conv = &Config::default().extraction.conversation;
        assert!(!conv.enabled && !conv.in_session);
        assert_eq!(conv.limits(), crate::conversation::Limits::default());
        let config: Config = toml::from_str(
            "[extraction.conversation]\nenabled = true\nin_session = true\nassistant_chars = 8000\n",
        )
        .unwrap();
        let conv = &config.extraction.conversation;
        assert!(conv.enabled && conv.in_session);
        assert_eq!(conv.limits().assistant_chars, 8000);
        assert_eq!(conv.limits().user_chars, crate::conversation::USER_CHARS);
    }

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert!(config.extraction.enabled);
        assert_eq!(config.compression.mode, "off");
        assert!((config.compression.target_ratio - 0.5).abs() < 1e-6);
        assert_eq!(config.compression.min_chars, 400);
        assert!(config.compression.preserve_code_blocks);
        assert!(config.compression.preserve_structured_lines);
        assert!(config.compression.apply_on_compact);
        assert_eq!(config.memory.decay_rate, 0.95);
        assert_eq!(config.recall.limit, 5);
        assert!(config.mcp.compact);
    }

    #[test]
    fn test_parse_compression_toml() {
        let toml_str = r#"
[compression]
mode = "onnx:tinybert"
target_ratio = 0.4
min_chars = 250
preserve_code_blocks = true
apply_on_compact = false
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.compression.mode, "onnx:tinybert");
        assert!((config.compression.target_ratio - 0.4).abs() < 1e-6);
        assert_eq!(config.compression.min_chars, 250);
        assert!(config.compression.preserve_code_blocks);
        assert!(config.compression.preserve_structured_lines);
        assert!(!config.compression.apply_on_compact);
    }

    #[test]
    fn test_parse_minimal_toml() {
        let toml_str = r#"
[memory]
decay_rate = 0.90
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.memory.decay_rate, 0.90);
        // Other fields should be defaults
        assert!(config.extraction.enabled);
    }

    #[test]
    fn test_parse_full_toml() {
        let toml_str = r#"
[store]
path = "/tmp/test.db"

[memory]
default_importance = "high"
decay_rate = 0.90
prune_threshold = 0.2

[extraction]
enabled = false
min_score = 5.0
max_facts = 5
extract_every = 20
store_raw = false

[recall]
enabled = true
limit = 20

[mcp]
transport = "stdio"
instructions = "Custom instructions here"
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.store.path.as_deref(), Some("/tmp/test.db"));
        assert!(!config.extraction.enabled);
        assert_eq!(config.extraction.extract_every, 20);
        assert!(!config.extraction.store_raw);
        assert_eq!(config.recall.limit, 20);
        assert!(config.mcp.instructions.is_some());
    }

    /// Audit regression: an explicitly-set `$ICM_CONFIG` pointing at a
    /// nonexistent path must surface a warning — silently falling back to
    /// defaults with no signal meant every other command just ran on
    /// stock config, ignoring the user's intended settings.
    #[test]
    fn load_config_from_warns_when_explicit_path_is_missing() {
        let missing = PathBuf::from("/no/such/icm-config-dir/config.toml");
        let (config, warning) = load_config_from(Some((missing.clone(), true))).unwrap();
        assert_eq!(config.recall.limit, Config::default().recall.limit);
        let warning = warning.expect("an explicit missing path must produce a warning");
        assert!(warning.contains(&missing.display().to_string()));
    }

    /// The auto-resolved default path not existing yet (fresh install) is
    /// the expected common case — no warning.
    #[test]
    fn load_config_from_is_silent_when_default_path_is_missing() {
        let missing = PathBuf::from("/no/such/icm-config-dir/config.toml");
        let (config, warning) = load_config_from(Some((missing, false))).unwrap();
        assert_eq!(config.recall.limit, Config::default().recall.limit);
        assert!(warning.is_none());
    }

    #[test]
    fn load_config_from_reads_real_file_when_present() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[recall]\nlimit = 42\n").unwrap();
        let (config, warning) = load_config_from(Some((path, true))).unwrap();
        assert_eq!(config.recall.limit, 42);
        assert!(warning.is_none());
    }

    /// A config written before the API-key providers existed must load
    /// exactly as it did: same values, and the new fields at their inert
    /// defaults (no key variable override, no endpoint override).
    #[test]
    fn summarizer_config_without_new_fields_reads_as_before() {
        let legacy = r#"
[consolidate.summarizer]
provider = "claude"
model = "claude-haiku-4-5"
max_tokens = 300
timeout_secs = 90

[extraction.summarizer]
provider = "ollama"
model = "qwen3:8b"
"#;
        let config: Config = toml::from_str(legacy).unwrap();
        let c = &config.consolidate.summarizer;
        assert_eq!(c.provider, "claude");
        assert_eq!(c.model, "claude-haiku-4-5");
        assert_eq!(c.max_tokens, 300);
        assert_eq!(c.timeout_secs, 90);
        assert_eq!(c.api_key_env, "");
        assert_eq!(c.base_url, "");
        assert_eq!(c.workspace_id, "");
        let e = &config.extraction.summarizer;
        assert_eq!(e.provider, "ollama");
        assert_eq!(e.model, "qwen3:8b");
        assert_eq!(e.max_tokens, 400);
        assert_eq!(e.timeout_secs, 60);
        assert_eq!(e.api_key_env, "");
        assert_eq!(e.base_url, "");

        // No file at all: the shipped defaults are unchanged too — nothing
        // defaults to a provider that spends an API key.
        let defaults = Config::default();
        assert_eq!(defaults.consolidate.summarizer.provider, "none");
        assert_eq!(defaults.extraction.summarizer.provider, "auto");
        for s in [
            &defaults.consolidate.summarizer,
            &defaults.extraction.summarizer,
        ] {
            assert_eq!(s.model, "");
            assert_eq!(s.max_tokens, 400);
            assert_eq!(s.timeout_secs, 60);
            assert_eq!(s.api_key_env, "");
            assert_eq!(s.base_url, "");
        }
    }

    #[test]
    fn summarizer_config_reads_api_key_provider_fields() {
        let toml_str = r#"
[consolidate.summarizer]
provider = "openai"
model = "mistral-small-latest"
api_key_env = "MISTRAL_API_KEY"
base_url = "https://api.mistral.ai/v1"

[extraction.summarizer]
provider = "anthropic"
workspace_id = "wrkspc_01AbCdEf"
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        let c = &config.consolidate.summarizer;
        assert_eq!(c.provider, "openai");
        let opts = c.api_options();
        assert_eq!(opts.api_key_env, "MISTRAL_API_KEY");
        assert_eq!(opts.base_url, "https://api.mistral.ai/v1");
        assert_eq!(opts.workspace_id, "");
        // Each section carries its own options.
        let e = config.extraction.summarizer.api_options();
        assert_eq!(e.api_key_env, "");
        assert_eq!(e.workspace_id, "wrkspc_01AbCdEf");
    }

    #[test]
    fn trusted_projects_list_round_trips_and_ignores_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let list = tmp.path().join("sub/trusted-projects");
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();

        assert!(load_trusted_projects_at(&list).is_empty());
        assert!(trust_project_at(&list, project.path()).unwrap());
        // A second call records nothing new.
        assert!(!trust_project_at(&list, project.path()).unwrap());

        let mut content = std::fs::read_to_string(&list).unwrap();
        content.push_str("# a comment\n\n");
        std::fs::write(&list, content).unwrap();
        let trusted = load_trusted_projects_at(&list);
        assert_eq!(trusted.len(), 1);
        assert!(is_trusted_project(project.path(), &trusted));
        assert!(!is_trusted_project(other.path(), &trusted));
        // A subdirectory of a trusted root is not itself a trusted root.
        let sub = project.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        assert!(!is_trusted_project(&sub, &trusted));
    }

    #[test]
    fn automatic_update_is_off_by_default_and_read_from_the_update_section() {
        let config = Config::default();
        assert_eq!(config.update.auto, "off");
        assert_eq!(config.update.check_interval_hours, 24);

        let config: Config = toml::from_str("[update]\nauto = \"apply\"\n").unwrap();
        assert_eq!(config.update.auto, "apply");
        assert_eq!(config.update.check_interval_hours, 24);
    }

    #[test]
    fn load_config_from_none_returns_defaults() {
        let (config, warning) = load_config_from(None).unwrap();
        assert_eq!(config.recall.limit, Config::default().recall.limit);
        assert!(warning.is_none());
    }

    #[test]
    fn telemetry_config_defaults_to_off_and_unprompted() {
        let config = Config::default();
        assert!(!config.telemetry.enabled);
        assert_eq!(config.telemetry.consent_given, None);

        let parsed: Config =
            toml::from_str("[telemetry]\nenabled = true\nconsent_given = true\n").unwrap();
        assert!(parsed.telemetry.enabled);
        assert_eq!(parsed.telemetry.consent_given, Some(true));
    }

    #[test]
    fn set_user_config_value_empty_and_new_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/config.toml");

        set_config_value_at(&path, "telemetry", "enabled", "true").unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "[telemetry]\nenabled = true\n");

        // Add sibling key in the same section.
        set_config_value_at(&path, "telemetry", "consent_given", "true").unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            content,
            "[telemetry]\nenabled = true\nconsent_given = true\n"
        );

        // Add a brand-new section.
        set_config_value_at(&path, "update", "auto", "\"notify\"").unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            content,
            "[telemetry]\nenabled = true\nconsent_given = true\n\n[update]\nauto = \"notify\"\n"
        );
    }

    #[test]
    fn set_user_config_value_updates_existing_and_preserves_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "\
# user config comment
[store]
path = \"/tmp/icm.db\"

# telemetry preferences
[telemetry]
enabled = false
consent_given = false

[telemetry.extra]
enabled = true

[update]
auto = \"off\"
";
        std::fs::write(&path, original).unwrap();

        set_config_value_at(&path, "telemetry", "enabled", "true").unwrap();
        let updated = std::fs::read_to_string(&path).unwrap();
        assert!(updated.contains("# user config comment\n"));
        assert!(updated.contains("# telemetry preferences\n"));
        assert!(updated.contains("[telemetry]\nenabled = true\nconsent_given = false\n"));
        // Sub-section untouched.
        assert!(updated.contains("[telemetry.extra]\nenabled = true\n"));
        // Sibling section untouched.
        assert!(updated.contains("[update]\nauto = \"off\"\n"));

        // Insert missing key before next section header.
        set_config_value_at(&path, "store", "extra_flag", "false").unwrap();
        let updated = std::fs::read_to_string(&path).unwrap();
        assert!(updated.contains(
            "[store]\npath = \"/tmp/icm.db\"\nextra_flag = false\n\n# telemetry preferences\n"
        ));
    }
}
