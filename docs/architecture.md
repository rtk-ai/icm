# ICM Technical Architecture

## Overview

ICM is a Rust workspace of 4 crates that compile into a single binary. No runtime dependencies, no external services.

```
icm (binary)
├── icm-core      Types, traits, embedder
├── icm-store     SQLite + FTS5 + sqlite-vec
├── icm-mcp       MCP server (JSON-RPC 2.0 over stdio)
└── icm-cli       CLI, config, extraction, benchmarks
```

## Crate Dependency Graph

```
icm-cli ──────► icm-core
   │               ▲
   ├──► icm-store ─┘
   │       ▲
   └──► icm-mcp ──► icm-store
            │
            └──► icm-core
```

## Architecture at a glance

Who talks to what. Every entry point ends in the same store, so a memory written through one is visible through the others.

```mermaid
flowchart LR
    subgraph agents["AI coding agents"]
        A1["Claude Code, Codex,<br/>Gemini CLI, Copilot CLI"]
        A2["Cursor, Zed, VS Code,<br/>other MCP clients"]
        A3["Scripts, cron, you"]
    end

    subgraph entry["icm-cli: one binary, four entry points"]
        H["Hooks<br/>icm hook start / prompt / post / compact / end"]
        C["CLI<br/>icm store, recall, memoir, ..."]
        M["MCP server (icm-mcp)<br/>icm serve"]
        W["HTTP API<br/>icm serve --http"]
    end

    subgraph engine["icm-store"]
        R["Recall engine v2<br/>recall.rs"]
        S["Store backend<br/>SQLite by default,<br/>Postgres or OpenSearch"]
    end

    subgraph core["icm-core: types and pure logic"]
        F["Rank fusion, token budget,<br/>date windows, auto-link, wake-up"]
        E["Embedder (fastembed + ONNX Runtime)<br/>optional"]
    end

    DB[("memories.db<br/>memories, FTS5 index, vector index,<br/>memoirs, feedback, transcripts")]
    L["Your LLM command-line tool<br/>or an API-key provider<br/>(extraction and summaries only)"]

    A1 --> H
    A1 --> C
    A2 --> M
    A3 --> C
    A3 --> W
    entry -- "recall" --> R
    entry -- "store, update, forget" --> S
    entry -- "embed the text<br/>(not the hooks)" --> E
    R --> S
    R --> F
    S --> DB
    H -. "queued text" .-> L
    C -. "consolidate, briefing" .-> L
```

Storing and recalling never reach the LLM box. Only the extraction worker, `icm consolidate` and `icm briefing` do, and only when a summarizer provider is configured.

## Function flows

The three paths a memory takes, with the function that does each step. Names are the ones in the source.

### Storing a memory

`icm store`, the MCP `icm_memory_store` tool and HTTP `/store` follow the same steps; the CLI functions are shown.

```mermaid
flowchart TD
    A["icm store -t topic -c text<br/>cmd_store"] --> B{"Embedding model<br/>loaded?"}
    B -- yes --> C["embed_text"]
    B -- no --> D
    C --> D{"find_similar_memory<br/>same topic, cosine above 0.95?"}
    D -- yes --> E["merge_summaries, union_keywords,<br/>max_importance"]
    E --> F["store.update"]
    D -- no --> G["store.store"]
    G --> H["store_in_transaction<br/>row in memories, FTS5 index by trigger,<br/>vector in vec_memories"]
    H --> I{"Vector does not fit<br/>the index dimension?"}
    I -- yes --> J["stored again without the vector"]
    I -- no --> K
    J --> K["auto_link_memory, add_backrefs<br/>related_ids to the nearest memories"]
    F --> K
    K --> L["maybe_auto_consolidate<br/>off by default"]
```

### Recalling

One engine behind four callers. The prompt hook is the read-only, keyword-only caller.

```mermaid
flowchart TD
    subgraph callers["Callers"]
        C1["icm recall<br/>cmd_recall, cmd_recall_v2"]
        C2["MCP icm_memory_recall<br/>tool_recall, tool_recall_v2"]
        C3["HTTP /recall<br/>handle_recall"]
        C4["Prompt hook<br/>cmd_hook_prompt, recall_context"]
    end
    C1 --> R
    C2 --> R
    C3 --> R
    C4 --> R
    R["RecallEngine::resolve<br/>v2 unless --engine legacy<br/>or ICM_RECALL_ENGINE=legacy"] --> V["recall_v2"]
    V --> T["parse_query_window<br/>does the query name a period?"]
    T --> Q["search_ranked<br/>project, topic and keyword filters<br/>applied inside each arm"]
    Q --> L1["Lexical arm<br/>FTS5 BM25"]
    Q --> L2["Vector arm<br/>sqlite-vec KNN<br/>only with an embedder"]
    Q --> L3["Temporal arm<br/>created in the named window"]
    L1 --> U["fuse_arms<br/>rank and relative score in each arm, k = 10"]
    L2 --> U
    L3 --> U
    U --> N{"No arm matched?"}
    N -- yes --> S2["substring search<br/>on the query words"]
    N -- no --> X
    S2 --> X{"max_tokens given?"}
    X -- yes --> B1["select_within_budget<br/>as many best hits as fit"]
    X -- no --> B2["cut at limit"]
    B1 --> Z["related_ids neighbors appended<br/>in the room left"]
    B2 --> Z
    Z --> W2["batch_update_access<br/>skipped by the read-only hook"]
    W2 --> O["rendered result"]
```

### A session, through the hooks

What `icm init` wires into an agent, and what each hook calls.

```mermaid
sequenceDiagram
    participant A as Agent (Claude Code, ...)
    participant I as icm hook
    participant D as memories.db
    participant X as LLM CLI (optional)

    A->>I: SessionStart
    I->>D: cmd_hook_start, build_hook_start_pack<br/>critical and high memories of this project
    I-->>A: wake-up pack

    loop each prompt
        A->>I: UserPromptSubmit
        I->>D: cmd_hook_prompt, recall_context<br/>recall_v2, keyword-only, read-only
        I-->>A: memories relevant to the prompt
        I->>D: [extraction.conversation] in_session:<br/>enqueue_conversation, full excerpts only
    end

    loop each tool call
        A->>I: PreToolUse
        I-->>A: cmd_hook_pre: allow icm commands
        A->>I: PostToolUse
        I->>D: cmd_hook_post: increment_hook_counter<br/>every N calls: enqueue_pending_extraction,<br/>or extract by rules when the provider is "none"
    end

    A->>I: PreCompact
    I->>D: cmd_hook_compact: [extraction.conversation] enabled:<br/>enqueue_conversation, otherwise extract by rules
    I-)X: detached worker: extract-pending

    A->>I: SessionEnd
    I->>D: cmd_hook_end: [extraction.conversation] enabled:<br/>enqueue_conversation; extract by rules when the provider is "none"
    I-)X: detached workers: extract-pending,<br/>consolidate-pending, briefing
    X-)D: facts written as memories
```

The workers run only when the extraction summarizer is not `none`; they are what turns the queued tool output and conversation excerpts into memories. Conversation excerpts are queued only with `[extraction.conversation] enabled = true` (compaction and session end) or `in_session = true` (each prompt), both off by default, and their sizes come from the same section. `enqueue_conversation` reads the transcript from the byte offset it reached last time for that session (`icm_metadata`), renders what the user and the agent wrote with each tool result cut to 1,500 characters, and queues it in excerpts of up to 60,000 characters, the 12 most recent per fire; each excerpt is one provider call. With `in_session`, UserPromptSubmit also queues full excerpts, as soon as the conversation has one, and leaves the rest for later; PreCompact and SessionEnd queue everything up to the end of the transcript. An excerpt the provider fails on stays queued for the next run. Each distilled fact is dated at the capture of the queue rows it came from (the latest one in its group), not at the drain, and its source is `extracted` with the project and the tools captured (`Bash`, `conversation`, …), so distilled facts are told apart from written ones. With an agent that has no SessionEnd hook, run `icm extract-pending` yourself.

`[extraction] each_prompt` (off by default) needs no provider: on each prompt, the hook spawns `icm hook turn` detached, with the transcript's length at that moment. The worker takes what the agent wrote after the last prompt before it (text blocks only, subagents left out), keeps its last `each_prompt_chars` characters, and runs the keyword pass over it, clamped to Medium as at compaction. It costs one embedding-model load per prompt, off the prompt's path, and no provider call.

## icm-core

Foundation crate. No I/O, no database — only types and traits.

### Data Types

#### Memory

```rust
pub struct Memory {
    pub id: String,                     // ULID
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_accessed: DateTime<Utc>,
    pub access_count: u32,
    pub weight: f32,                    // 1.0 at creation, decays over time
    pub topic: String,
    pub summary: String,
    pub raw_excerpt: Option<String>,
    pub keywords: Vec<String>,
    pub importance: Importance,         // Critical | High | Medium | Low
    pub source: MemorySource,           // ClaudeCode | Conversation | Manual
    pub related_ids: Vec<String>,
    pub embedding: Option<Vec<f32>>,    // 384/768/1024d depending on model
}
```

#### Importance

```rust
pub enum Importance {
    Critical,   // decay: 0.0 (never), prune: never
    High,       // decay: 0.5x rate, prune: never
    Medium,     // decay: 1.0x rate, prune: when weight < threshold
    Low,        // decay: 2.0x rate, prune: when weight < threshold
}
```

#### Memoir (Knowledge Graph)

```rust
pub struct Memoir {
    pub id: String,
    pub name: String,                   // unique
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub consolidation_threshold: u32,   // default: 50
}

pub struct Concept {
    pub id: String,
    pub memoir_id: String,
    pub name: String,                   // unique within memoir
    pub definition: String,
    pub labels: Vec<Label>,             // namespace:value pairs
    pub confidence: f32,                // 0.0-1.0, grows with refinement
    pub revision: u32,                  // incremented on refine
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub source_memory_ids: Vec<String>,
}

pub struct ConceptLink {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation: Relation,             // 9 types (see below)
    pub weight: f32,
    pub created_at: DateTime<Utc>,
}
```

#### Relations

```rust
pub enum Relation {
    PartOf,          // A is part of B
    DependsOn,       // A requires B
    RelatedTo,       // A is associated with B
    Contradicts,     // A conflicts with B
    Refines,         // A is a more precise version of B
    AlternativeTo,   // A can replace B
    CausedBy,        // A is caused by B
    InstanceOf,      // A is an instance of B
    SupersededBy,    // A is replaced by B (marks obsolescence)
}
```

Parsing accepts both `snake_case` and `camelCase` (`depends_on` = `dependson`). Self-links (source == target) are rejected at the database level via CHECK constraint.

### Traits

#### MemoryStore

```rust
pub trait MemoryStore {
    fn store(&self, memory: Memory) -> IcmResult<String>;
    fn get(&self, id: &str) -> IcmResult<Option<Memory>>;
    fn update(&self, memory: &Memory) -> IcmResult<()>;
    fn delete(&self, id: &str) -> IcmResult<()>;

    fn search_by_keywords(&self, keywords: &[&str], limit: usize) -> IcmResult<Vec<Memory>>;
    fn search_fts(&self, query: &str, limit: usize) -> IcmResult<Vec<Memory>>;
    fn search_by_embedding(&self, embedding: &[f32], limit: usize) -> IcmResult<Vec<(Memory, f32)>>;
    fn search_hybrid(&self, query: &str, embedding: &[f32], limit: usize) -> IcmResult<Vec<(Memory, f32)>>;

    fn update_access(&self, id: &str) -> IcmResult<()>;
    fn apply_decay(&self, decay_factor: f32) -> IcmResult<usize>;
    fn prune(&self, weight_threshold: f32) -> IcmResult<usize>;

    fn get_by_topic(&self, topic: &str) -> IcmResult<Vec<Memory>>;
    fn list_topics(&self) -> IcmResult<Vec<(String, usize)>>;
    fn consolidate_topic(&self, topic: &str, consolidated: Memory) -> IcmResult<()>;

    fn count(&self) -> IcmResult<usize>;
    fn count_by_topic(&self, topic: &str) -> IcmResult<usize>;
    fn stats(&self) -> IcmResult<StoreStats>;
    fn topic_health(&self, topic: &str) -> IcmResult<TopicHealth>;
}
```

#### MemoirStore

```rust
pub trait MemoirStore {
    fn create_memoir(&self, memoir: Memoir) -> IcmResult<String>;
    fn get_memoir(&self, id: &str) -> IcmResult<Option<Memoir>>;
    fn get_memoir_by_name(&self, name: &str) -> IcmResult<Option<Memoir>>;
    fn update_memoir(&self, memoir: &Memoir) -> IcmResult<()>;
    fn delete_memoir(&self, id: &str) -> IcmResult<()>;  // CASCADE: deletes concepts + links
    fn list_memoirs(&self) -> IcmResult<Vec<Memoir>>;

    fn add_concept(&self, concept: Concept) -> IcmResult<String>;
    fn get_concept(&self, id: &str) -> IcmResult<Option<Concept>>;
    fn get_concept_by_name(&self, memoir_id: &str, name: &str) -> IcmResult<Option<Concept>>;
    fn update_concept(&self, concept: &Concept) -> IcmResult<()>;
    fn delete_concept(&self, id: &str) -> IcmResult<()>;

    fn list_concepts(&self, memoir_id: &str) -> IcmResult<Vec<Concept>>;
    fn search_concepts_fts(&self, memoir_id: &str, query: &str, limit: usize) -> IcmResult<Vec<Concept>>;
    fn search_concepts_by_label(&self, memoir_id: &str, label: &Label, limit: usize) -> IcmResult<Vec<Concept>>;
    fn search_all_concepts_fts(&self, query: &str, limit: usize) -> IcmResult<Vec<Concept>>;

    fn refine_concept(&self, id: &str, new_definition: &str, new_source_ids: &[String]) -> IcmResult<()>;

    fn add_link(&self, link: ConceptLink) -> IcmResult<String>;
    fn get_links_from(&self, concept_id: &str) -> IcmResult<Vec<ConceptLink>>;
    fn get_links_to(&self, concept_id: &str) -> IcmResult<Vec<ConceptLink>>;
    fn delete_link(&self, id: &str) -> IcmResult<()>;
    fn get_neighbors(&self, concept_id: &str, relation: Option<Relation>) -> IcmResult<Vec<Concept>>;
    fn get_neighborhood(&self, concept_id: &str, depth: usize) -> IcmResult<(Vec<Concept>, Vec<ConceptLink>)>;

    fn memoir_stats(&self, memoir_id: &str) -> IcmResult<MemoirStats>;
}
```

#### Embedder

```rust
pub trait Embedder: Send + Sync {
    fn embed(&self, text: &str) -> IcmResult<Vec<f32>>;
    fn embed_batch(&self, texts: &[&str]) -> IcmResult<Vec<Vec<f32>>>;
    fn dimensions(&self) -> usize;
}
```

Feature-gated (`embeddings`). Uses fastembed v4 with lazy initialization via `OnceLock` + `Mutex` double-check pattern (because `OnceLock::get_or_try_init` is unstable).

Default model: `intfloat/multilingual-e5-base` (768d, 100+ languages). Configurable via `config.toml`.

### Error Types

```rust
pub enum IcmError {
    NotFound(String),                   // get/delete with unknown ID
    Database(String),                   // SQLite errors
    Serialization(serde_json::Error),   // JSON serialization
    Config(String),                     // Configuration errors
    Embedding(String),                  // Embedding model errors
}

pub type IcmResult<T> = Result<T, IcmError>;
```

## icm-store

SQLite implementation of `MemoryStore` + `MemoirStore` via rusqlite 0.34 (synchronous, not async).

### Constructors

```rust
SqliteStore::new(path: &Path) -> IcmResult<Self>                // default 384d
SqliteStore::with_dims(path: &Path, dims: usize) -> IcmResult<Self>  // custom dimensions
SqliteStore::in_memory() -> IcmResult<Self>                     // for tests
```

### Schema (8 tables)

| Table | Type | Purpose |
|-------|------|---------|
| `memories` | regular | Main memory storage (id, topic, summary, weight, embedding, ...) |
| `memories_fts` | FTS5 virtual | Full-text search on id, topic, summary, keywords |
| `vec_memories` | vec0 virtual | Cosine similarity search via sqlite-vec |
| `memoirs` | regular | Named knowledge containers |
| `concepts` | regular | Knowledge graph nodes with UNIQUE(memoir_id, name) |
| `concepts_fts` | FTS5 virtual | Full-text search on concept id, name, definition, labels |
| `concept_links` | regular | Typed edges with CHECK(source_id != target_id) |
| `icm_metadata` | regular | Key-value store (embedding_dims, last_decay_at) |

FTS tables are synchronized via AFTER INSERT/UPDATE/DELETE triggers.

### Auto-Migrations

On startup, the schema is checked and migrated if needed:

1. Missing columns (`updated_at`, `embedding`) → `ALTER TABLE ADD COLUMN`
2. Missing FTS/vec tables → created if absent
3. Dimension change (model switch) → drops `vec_memories`, clears all embeddings, recreates with new dimensions, stores new dim in `icm_metadata`

### Search Pipeline

Recall runs on the v2 engine by default (`icm_store::recall`), shared by `icm recall`, the MCP `icm_memory_recall` tool, HTTP `/recall` and the prompt hook (`recall-context`):

```
Query arrives
    │
    ├─ Lexical arm ──► FTS5 BM25, query words OR-joined
    ├─ Vector arm ───► cosine KNN via sqlite-vec      (only with an embedder)
    ├─ Temporal arm ─► candidates created in the time window the query
    │                  names ("yesterday", "in March 2024")  (only if it names one)
    │
    │   each arm: 100 to 2000 candidates deep, project / topic / keyword
    │   filters applied before the cut
    │
    ├─ Reciprocal Rank Fusion (k = 60) of the arms, on ranks, not scores
    ├─ No arm matched? ──► substring (LIKE) search on the query words
    ├─ Cut: by `limit`, or by token budget (`max_tokens`) measured on the
    │       rendered output
    └─ `related_ids` neighbors appended in the room left (CLI, MCP)
```

Without an embedder the lexical and temporal arms rank alone; the prompt hook always runs this way, read-only.

The engine before v2 is still there, selected with `icm recall --engine legacy`, `"engine": "legacy"` on HTTP `/recall`, or `ICM_RECALL_ENGINE=legacy` (MCP, hook, and the default of the other two):

```
Query arrives
    │
    ├─ Has embedder? ──► Hybrid search
    │                      ├─ FTS5 BM25 (30% weight)
    │                      ├─ Cosine similarity via sqlite-vec (70% weight)
    │                      └─ Merge + deduplicate by memory ID
    │
    └─ No embedder ──► FTS5 search
                          │
                          └─ No FTS results? ──► Keyword LIKE fallback
```

It scores at most 40 candidates per query, applies filters after that cut, and has no token budget (`max_tokens` with `legacy` is an error).

FTS queries are sanitized: special characters (`-`, `*`, `:`, etc.) are stripped and each token is quoted to prevent FTS5 syntax injection.

### Decay Model

Decay runs automatically on recall if >24h since last run. Stored in `icm_metadata.last_decay_at`.

```
effective_rate = base_decay × importance_multiplier / (1 + access_count × 0.1)

importance_multiplier:
  Critical = 0.0 (no decay ever)
  High     = 0.5 (half speed)
  Medium   = 1.0 (normal)
  Low      = 2.0 (double speed)

new_weight = weight × (1 - effective_rate)
```

Prune: only Medium and Low importance memories with `weight < threshold` are deleted.

### sqlite-vec

Loaded via `sqlite3_auto_extension` with `transmute` (required by C extension API). Initialization runs once per process via `std::sync::Once`.

Vector table: `distance_metric=cosine` (L2 is the default but gives negative similarities for normalized vectors).

### Dedup

On store via MCP, if an existing memory in the same topic has >85% hybrid search similarity, the existing memory is updated instead of creating a duplicate.

### Cascade Delete

`DELETE memoir` → cascades to all concepts → cascades to all links (via `ON DELETE CASCADE`).

## icm-mcp

MCP server implementing JSON-RPC 2.0 over stdio. 18 tools.

### Protocol Flow

```
Client                              ICM Server
  │                                      │
  ├── initialize ───────────────────────►│
  │◄── capabilities + instructions ──────┤
  │                                      │
  ├── tools/list ───────────────────────►│
  │◄── 18 tool definitions ─────────────┤
  │                                      │
  ├── tools/call {name, arguments} ─────►│
  │◄── ToolResult {content, isError} ───┤
  │                                      │
  └── (stdin closes) ──────────────────►│ exit
```

### Tool Dispatch

| Tool | Required args | Optional args |
|------|--------------|---------------|
| `icm_memory_store` | `topic`, `content` | `importance`, `keywords[]`, `raw_excerpt` |
| `icm_memory_recall` | `query` | `topic`, `keyword`, `project`, `limit`, `max_tokens` |
| `icm_memory_update` | `id`, `content` | `importance`, `keywords[]` |
| `icm_memory_forget` | `id` | — |
| `icm_memory_consolidate` | `topic` | `summary`, `ids` (both needed to replace; without `ids` the tool lists the topic and replaces nothing) |
| `icm_memory_list_topics` | — | — |
| `icm_memory_stats` | — | — |
| `icm_memory_health` | — | `topic` |
| `icm_memory_embed_all` | — | `topic` |
| `icm_memoir_create` | `name` | `description` |
| `icm_memoir_list` | — | — |
| `icm_memoir_show` | `name` | — |
| `icm_memoir_add_concept` | `memoir`, `name`, `definition` | `labels` |
| `icm_memoir_refine` | `memoir`, `name`, `definition` | — |
| `icm_memoir_search` | `memoir`, `query` | `label`, `limit` |
| `icm_memoir_search_all` | `query` | `limit` |
| `icm_memoir_link` | `memoir`, `from`, `to`, `relation` | — |
| `icm_memoir_inspect` | `memoir`, `name` | `depth` |

### Store Nudge

The server tracks consecutive non-store tool calls. After 10 calls without `icm_memory_store`, it appends a hint to the response:

```
[ICM: 12 tool calls since last store. Consider saving important context.]
```

Counter resets on every `icm_memory_store`.

### Compact Mode

`icm serve --compact` produces shorter responses:
- Store: `ok:<id>` instead of `Stored memory: <id>`
- Recall: `[topic] summary\n` per line instead of multi-line verbose format

Saves ~40% tokens on recall output.

### Auto-behaviors

- **Auto-dedup**: `icm_memory_store` checks hybrid similarity >85% in same topic → updates existing instead of duplicating
- **Auto-decay**: `icm_memory_recall` runs decay if >24h since last run
- **Consolidation hint**: `icm_memory_store` warns when topic has >7 entries
- **Auto-embed**: if embedder is available, memories are embedded on store/update

## icm-cli

Binary entrypoint. All commands:

```
icm store         Store a memory
icm recall        Search memories
icm forget        Delete a memory by ID
icm topics        List all topics
icm stats         Global statistics
icm health        Per-topic hygiene report
icm decay         Apply temporal decay
icm prune         Delete low-weight memories
icm consolidate   Merge topic into single summary
icm embed         Backfill embeddings
icm extract       Rule-based fact extraction from stdin/text
icm recall-context  Format recalled memories for prompt injection
icm memoir        Subcommands: create, show, add-concept, refine, search, search-all, link, inspect, list
icm init          Auto-configure 14 AI tools (mcp, cli, skill, hook modes)
icm serve         Start MCP server (--compact for shorter output)
icm config        Show active configuration
icm bench         Storage performance benchmark
icm bench-recall  Knowledge retention benchmark
icm bench-agent   Multi-session agent efficiency benchmark
```

### Extraction (Layer 0)

Pattern-based scoring. Each sentence gets a score from keyword matches:

| Signal | Example keywords | Score boost |
|--------|-----------------|-------------|
| Architecture | `uses`, `architecture`, `pattern`, `algorithm` | +3 |
| Error/Fix | `error`, `fixed`, `bug`, `workaround` | +3 |
| Decision | `decided`, `chose`, `prefer`, `switched to` | +4 |
| Config | `configured`, `setup`, `installed`, `enabled` | +2 |
| Dev signals | `commit`, `deploy`, `migrate`, `refactor` | +2 |

Sentences below threshold are dropped. Dedup via Jaccard similarity (>0.6 = skip).

## Database Path Resolution

ICM determines the active SQLite database path through a 6-level hierarchical resolution chain. Each level overrides the ones below it:

```
Priority 1: --db CLI flag (highest)
Priority 2: ICM_DB environment variable
Priority 3: Global config [store].path (~/.config/icm/config.toml)
Priority 4: Project-local .icm/config.toml [store].path (detected via git root)
Priority 5: Project-local .icm/memories.db (auto-detected at git root, file must exist)
Priority 6: Default platform data directory (lowest)
```

### Resolution flow

`resolve_db_path()` is called at startup (before `open_store()`):

```
resolve_db_path(cli_db, cfg)
  ├─ cli_db present?            → return it        (level 1)
  ├─ $ICM_DB set?               → return it        (level 2)
  ├─ cfg.store.path set?        → return it        (level 3)
  ├─ detect_project_root() ok?
  │   ├─ .icm/config.toml has [store].path? → return it (level 4)
  │   └─ .icm/memories.db exists?           → return it (level 5)
  └─ default_db_path()          → return it        (level 6)
```

`detect_project_root()` shells out to `git rev-parse --show-toplevel`. If the current directory is not inside a git repository, levels 4-5 are skipped.

Levels 4-5 also apply only to a **trusted** project. A `.icm/` directory travels with the repository, so its content is whatever the repository's author committed; ICM honours it only for the project roots listed in `trusted-projects`, a file next to the user's `config.toml` that `icm init --per-project` appends to. Even then the database must be a file inside the project: an absolute `[store].path`, one with `..`, or a symlink leading out of the tree is refused. When a `.icm/` is passed over, every command except the hooks prints a warning saying why, and `icm config` shows `trusted = false`.

### Per-project database

`icm init --per-project` creates `<git-root>/.icm/config.toml`:

```toml
[store]
path = "memories.db"
```

A relative path is resolved against the git root. On subsequent invocations, the resolver picks up level 4 and uses the project-local database. All `icm` commands within that project tree then use the scoped database without needing `--db` on every call.

Combine with global `icm init` — global settings (tools, hooks) are unaffected; only the database is scoped.

### Config display

`icm config` shows the full resolution chain with source tracing:

```
[store]
 resolved = /home/user/project/.icm/memories.db
 path (config) = memories.db
 ICM_DB (env) = (not set)

[project]
 root = /home/user/project
 .icm/ exists
 .icm/config.toml [store].path = memories.db
 .icm/memories.db exists
```

## Build

```bash
cargo build --release                           # Full build with embeddings
cargo build --release --no-default-features     # Without embeddings (fast, small)
```

The `embeddings` feature adds fastembed + ort (~2GB debug build). Use `--no-default-features` for fast iteration on non-embedding code.

## Testing

```bash
cargo test          # 110 tests across all crates
cargo clippy        # Lint (CI uses -D warnings)
cargo fmt --check   # Format check
```

Test categories:

| Category | Count | What's tested |
|----------|-------|---------------|
| Unit | ~50 | Core CRUD, FTS, vector search, schema migrations, memoirs, concepts, links, graph traversal |
| Security | ~10 | SQL injection (topic, summary, keywords, FTS), null bytes, unicode, XSS via MCP, large inputs |
| Performance | 7 | 1000 stores, 100 FTS/vector/hybrid searches, decay on 1000 memories, 1000 gets (all with time assertions) |
| UX | ~15 | Missing params, unknown tools, empty states, compact output, protocol serialization |
| Integration | ~28 | MCP tool dispatch, store+recall roundtrip, consolidation, topic filtering, dedup |

## Configuration

```toml
# ~/.config/icm/config.toml

[embeddings]
model = "intfloat/multilingual-e5-base"    # Any fastembed model code
```

Environment variables:
- `ICM_CONFIG` — override config file path
- `ICM_DB` — override database file path
- `ICM_LOG` — set log level (debug, info, warn, error)

## Security

- All SQL queries use parameterized statements (no string interpolation)
- FTS5 queries are sanitized (special chars stripped, tokens quoted)
- No network access for storage (local SQLite only)
- Embedding model runs locally (no API calls unless explicitly configured)
- Self-links rejected via SQL CHECK constraint
- Tested against: SQL injection, FTS injection, null bytes, unicode boundaries, 500KB payloads
