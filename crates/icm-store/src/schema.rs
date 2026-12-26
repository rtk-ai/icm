use rusqlite::{Connection, OptionalExtension};

use icm_core::{IcmError, IcmResult};

use crate::store::db_err;

/// Check if a FTS virtual table exists in sqlite_master.
fn fts_table_exists(conn: &Connection, name: &str) -> Result<bool, IcmError> {
    conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |row| row.get(0),
    )
    .map_err(db_err)
}

/// Run an `ALTER TABLE ... ADD COLUMN`, treating "duplicate column name"
/// as success. The callers check for the column first, but two processes
/// opening the same database can both see it missing and both issue the
/// `ALTER`; the loser must not fail the whole open (seen as
/// "duplicate column name: embedding" with 10 concurrent first opens).
fn add_column_if_missing(conn: &Connection, alter_sql: &str) -> Result<(), IcmError> {
    match conn.execute_batch(alter_sql) {
        Ok(()) => Ok(()),
        Err(e) if e.to_string().contains("duplicate column name") => Ok(()),
        Err(e) => Err(db_err(e)),
    }
}

/// True when `table` has a column named `column`. Read-only; any error
/// reads as "missing" so the caller falls back to the migrations.
///
/// `schema_is_current` uses it for columns added by features developed in
/// parallel: two branches that each bump `SCHEMA_VERSION` to the same
/// value would otherwise let a database migrated by one binary skip the
/// other's columns once both are merged.
fn column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info(?1) WHERE name = ?2",
        [table, column],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Dimension the existing `vec_memories` index was created with, read from
/// its own DDL (`embedding float[N]`). This is the authoritative value:
/// `icm_metadata.embedding_dims` can be missing (legacy DBs) or stale.
/// `None` when the table does not exist or its DDL cannot be parsed.
fn vec_table_dims(conn: &Connection) -> Option<usize> {
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='vec_memories'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let after = sql.split("float[").nth(1)?;
    after.split(']').next()?.trim().parse().ok()
}

/// True when the database records which embedding model its index belongs
/// to. Such an index is never recreated on open, even while it is empty:
/// an `icm embed --migrate` in flight has just emptied it and is about to
/// refill it, and a process started with another configuration would
/// otherwise swap the index out from under the migration.
fn embedding_model_is_recorded(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM icm_metadata WHERE key = ?1)",
        [icm_core::embedding_policy::META_EMBEDDING_MODEL],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Rows [`embedding_near_an_end`] reads at each end of `memories`.
const EMBEDDING_PROBE_ROWS: i64 = 256;

/// True when one of the newest or of the oldest memories carries an
/// embedding. Reads at most `2 * EMBEDDING_PROBE_ROWS` rows, whatever the
/// size of the table. `false` is not "none": the vectors may all sit in
/// the middle.
///
/// Newest first: a database that gained embeddings late has its vectors
/// at that end, one that always had them has them at both.
pub(crate) fn embedding_near_an_end(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM \
             (SELECT embedding FROM memories ORDER BY rowid DESC LIMIT ?1) \
             WHERE embedding IS NOT NULL) \
         OR EXISTS(SELECT 1 FROM \
             (SELECT embedding FROM memories ORDER BY rowid LIMIT ?1) \
             WHERE embedding IS NOT NULL)",
        [EMBEDDING_PROBE_ROWS],
        |row| row.get(0),
    )
}

/// True when at least one memory carries an embedding.
///
/// Runs two or three times on every process start (hooks included), so
/// its cost must not depend on where the first embedded row sits. A scan
/// of `memories` reads the table until it meets one: on a database whose
/// first 17,500 memories were stored without a vector, that is 17,500 wide
/// rows per call (measured: 33 of the 46 ms of `icm topics`).
///
/// Both ends of the table answer the usual cases first. Whenever they do
/// not say yes, the scan decides: only the scan can answer "none".
pub(crate) fn has_any_embedding(conn: &Connection) -> rusqlite::Result<bool> {
    if embedding_near_an_end(conn)? {
        return Ok(true);
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM memories WHERE embedding IS NOT NULL)",
        [],
        |row| row.get(0),
    )
}

pub(crate) fn create_vec_table(conn: &Connection, embedding_dims: usize) -> Result<(), IcmError> {
    if !(64..=4096).contains(&embedding_dims) {
        return Err(IcmError::Config(format!(
            "embedding_dims must be between 64 and 4096, got {embedding_dims}"
        )));
    }

    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE vec_memories USING vec0(
            memory_id TEXT PRIMARY KEY,
            embedding float[{embedding_dims}] distance_metric=cosine
        )"
    ))
    .map_err(db_err)?;
    conn.execute(
        "INSERT OR REPLACE INTO icm_metadata (key, value) VALUES ('embedding_dims', ?1)",
        [&embedding_dims.to_string()],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Test-only convenience wrapper around `init_db_with_dims` that uses the
/// default embedding dim. Production callers always pass an explicit dim
/// resolved from the loaded embedder, so this lives behind `cfg(test)`.
#[cfg(test)]
fn init_db(conn: &Connection) -> Result<(), IcmError> {
    init_db_with_dims(conn, icm_core::DEFAULT_EMBEDDING_DIMS)
}

/// Version of the schema that [`init_db_with_dims`] produces, stamped into
/// `PRAGMA user_version` once every migration below has run.
///
/// Bump it whenever `migrate_schema` gains or changes a step — a new
/// table, column, index, trigger, or a one-shot data fix-up. A database
/// already stamped with the current value is opened WITHOUT re-running
/// the migrations, so a step added without a bump never reaches existing
/// databases. `schema_fingerprint_is_paired_with_schema_version` fails
/// when the schema objects change and this constant does not.
pub(crate) const SCHEMA_VERSION: i64 = 4;

/// True when the database already carries the schema this binary would
/// produce, so the migrations can be skipped. Reads only.
///
/// Why this exists: every migration step needs SQLite's write lock (five
/// `BEGIN IMMEDIATE` blocks, a dedup `DELETE`, the dim-drift `UPDATE`).
/// Running them on every open made each process — including pure readers
/// such as `icm topics` or a recall — queue behind whichever process held
/// the write lock, then give up with "database is locked". Measured with
/// one writer holding the lock: a raw SQLite read answered in 0.01s (WAL
/// lets readers through) while `icm topics` failed after 52s. Several
/// agent sessions sharing one database hit this constantly.
///
/// Any doubt — unreadable version, missing metadata, another embedding
/// dimension — returns `false` and falls back to the full, self-healing
/// migration path (which also runs the defensive dim-drift sweep for
/// stale BLOBs from issue #200).
///
/// The dim-drift sweep itself is deliberately NOT run here: scanning
/// `memories` with `length(embedding) != ?1` touches every row and
/// embedding overflow page on every open (including pure CLI/hook reads).
fn schema_is_current(conn: &Connection, embedding_dims: usize) -> bool {
    let version: Option<i64> = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .ok();
    if version != Some(SCHEMA_VERSION) {
        return false;
    }
    // Version 2 was also used by the link-provenance migration: a database
    // stamped by that binary lacks this column and must still migrate.
    if !column_exists(conn, "memoirs", "ontology") {
        return false;
    }
    let stored_dims: Option<usize> = conn
        .query_row(
            "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.parse().ok());
    let Some(stored_dims) = stored_dims else {
        return false;
    };
    if !(64..=4096).contains(&stored_dims) {
        // Corrupt metadata: let the migration path repair it from the index.
        return false;
    }
    if stored_dims != embedding_dims {
        // The index is at another dimension. With vectors present, or a
        // recorded embedding model, the migration deliberately leaves
        // everything in place (see `migrate_schema`), so there is nothing
        // to run. Otherwise it must recreate the index at the requested
        // dimension.
        match has_any_embedding(conn) {
            Ok(true) => {}
            Ok(false) if embedding_model_is_recorded(conn) => {}
            _ => return false,
        }
    }
    // Version 2 was also used by the memoir-ontology migration: a database
    // stamped by that binary lacks the link history columns and index and
    // must still migrate.
    column_exists(conn, "concept_links", "invalidated_at") && link_history_index_exists(conn)
}

pub fn init_db_with_dims(conn: &Connection, embedding_dims: usize) -> Result<(), IcmError> {
    if schema_is_current(conn, embedding_dims) {
        return Ok(());
    }
    // A database stamped by a NEWER binary: leave its schema and its stamp
    // alone. Re-running this binary's migrations and writing the older
    // stamp back would make two versions alternating on one database
    // re-migrate (and take the write lock) on every single open, each
    // undoing the other's stamp.
    let version: Option<i64> = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .ok();
    if version.is_some_and(|v| v > SCHEMA_VERSION) {
        return Ok(());
    }
    migrate_schema(conn, embedding_dims)?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
        .map_err(db_err)
}

/// Name of the partial unique index that allows one active link per
/// `(source_id, target_id, relation)` while keeping invalidated rows.
const LINK_ACTIVE_INDEX: &str = "idx_concept_links_active";

fn link_history_index_exists(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'index' AND name = ?1",
        [LINK_ACTIVE_INDEX],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Link history: an invalidated link stays as a row and re-asserting the
/// same edge inserts a new one. Databases created before this carry a
/// table-level `UNIQUE(source_id, target_id, relation)` that forbids the
/// second row and that SQLite cannot drop, so the table is rebuilt without
/// it (rows, ids and dates kept), then the uniqueness is restored on
/// active rows only. Idempotent: it checks the table's SQL, not the
/// schema version, and runs under the write lock so two processes
/// opening the same database do not both rebuild.
fn migrate_concept_links_history(conn: &Connection) -> Result<(), IcmError> {
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let result: Result<(), IcmError> = (|| {
        let table_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'concept_links'",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        let compact: String = table_sql.split_whitespace().collect();
        if compact.contains("UNIQUE(source_id,target_id,relation)") {
            conn.execute_batch(
                "
                CREATE TABLE concept_links_rebuild (
                    id TEXT PRIMARY KEY,
                    source_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
                    target_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
                    relation TEXT NOT NULL,
                    weight REAL NOT NULL DEFAULT 1.0,
                    created_at TEXT NOT NULL,
                    source TEXT,
                    invalidated_at TEXT,
                    CHECK(source_id != target_id)
                );
                INSERT INTO concept_links_rebuild
                    (id, source_id, target_id, relation, weight, created_at, source, invalidated_at)
                    SELECT id, source_id, target_id, relation, weight, created_at, source,
                           invalidated_at
                    FROM concept_links;
                DROP TABLE concept_links;
                ALTER TABLE concept_links_rebuild RENAME TO concept_links;
                CREATE INDEX IF NOT EXISTS idx_concept_links_source ON concept_links(source_id);
                CREATE INDEX IF NOT EXISTS idx_concept_links_target ON concept_links(target_id);
                ",
            )
            .map_err(db_err)?;
        }
        conn.execute_batch(&format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {LINK_ACTIVE_INDEX}
                ON concept_links(source_id, target_id, relation)
                WHERE invalidated_at IS NULL;"
        ))
        .map_err(db_err)
    })();
    match result {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(db_err),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

fn migrate_schema(conn: &Connection, embedding_dims: usize) -> Result<(), IcmError> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS memories (
            id TEXT PRIMARY KEY,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT '',
            last_accessed TEXT NOT NULL,
            access_count INTEGER DEFAULT 0,
            weight REAL DEFAULT 1.0,

            topic TEXT NOT NULL,
            summary TEXT NOT NULL,
            raw_excerpt TEXT,
            keywords TEXT, -- JSON array

            importance TEXT NOT NULL,
            source_type TEXT NOT NULL,
            source_data TEXT, -- JSON

            related_ids TEXT, -- JSON array
            -- SHA-256 over normalize(topic + '\\0' + summary). Used by
            -- INSERT OR IGNORE dedup. NULL on rows that predate the
            -- migration (existing duplicates intentionally untouched).
            summary_hash TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_memories_topic ON memories(topic);
        CREATE INDEX IF NOT EXISTS idx_memories_weight ON memories(weight);
        CREATE INDEX IF NOT EXISTS idx_memories_created ON memories(created_at);
        -- The summary_hash partial unique index is created later, AFTER the
        -- idempotent ALTER TABLE migration that adds the column on legacy
        -- DBs (PRs #176 + this hotfix). Creating it here would crash with
        -- `no such column: summary_hash` on any pre-0.10.43 DB because
        -- `CREATE TABLE IF NOT EXISTS` is a no-op on existing tables — the
        -- new column declaration above only takes effect on fresh DBs.

        -- Memoir tables
        CREATE TABLE IF NOT EXISTS memoirs (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            description TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            consolidation_threshold INTEGER NOT NULL DEFAULT 50,
            ontology TEXT -- JSON Ontology, NULL = free-form memoir
        );

        CREATE TABLE IF NOT EXISTS concepts (
            id TEXT PRIMARY KEY,
            memoir_id TEXT NOT NULL REFERENCES memoirs(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            definition TEXT NOT NULL,
            labels TEXT NOT NULL DEFAULT '[]', -- JSON array of {namespace, value}
            confidence REAL NOT NULL DEFAULT 0.5,
            revision INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            source_memory_ids TEXT NOT NULL DEFAULT '[]', -- JSON array of strings
            UNIQUE(memoir_id, name)
        );

        CREATE INDEX IF NOT EXISTS idx_concepts_memoir ON concepts(memoir_id);
        CREATE INDEX IF NOT EXISTS idx_concepts_name ON concepts(name);
        CREATE INDEX IF NOT EXISTS idx_concepts_confidence ON concepts(confidence);

        CREATE TABLE IF NOT EXISTS concept_links (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
            target_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
            relation TEXT NOT NULL,
            weight REAL NOT NULL DEFAULT 1.0,
            created_at TEXT NOT NULL,
            source TEXT,          -- provenance (user, session:<id>, memory:<id>, ...)
            invalidated_at TEXT,  -- NULL while the link holds
            -- At most one ACTIVE row per (source_id, target_id, relation):
            -- enforced by the partial index idx_concept_links_active, so
            -- invalidated rows stay as history next to a re-asserted link.
            CHECK(source_id != target_id)
        );

        CREATE INDEX IF NOT EXISTS idx_concept_links_source ON concept_links(source_id);
        CREATE INDEX IF NOT EXISTS idx_concept_links_target ON concept_links(target_id);
        ",
    )
    .map_err(db_err)?;

    // Migration: add `summary_hash` column to existing DBs that predate
    // the dedup feature. SQLite has no `ADD COLUMN IF NOT EXISTS`, so we
    // try the ALTER and ignore the "duplicate column name" error.
    if let Err(e) = conn.execute("ALTER TABLE memories ADD COLUMN summary_hash TEXT", []) {
        let msg = e.to_string();
        if !msg.contains("duplicate column name") {
            return Err(db_err(e));
        }
    }
    // Migration: the index used to be `(LOWER(topic), summary_hash)`, but
    // `summary_hash` already encodes the topic via Rust's Unicode-correct
    // `to_lowercase()`, while SQLite's built-in `LOWER()` is ASCII-only
    // (doesn't fold 'É' → 'é') — the composite key let two rows with an
    // identical `summary_hash` coexist whenever their topic's SQL-LOWER()
    // forms differed (e.g. "Décisions" vs "DÉCISIONS"), defeating dedup
    // for accented topics (audit finding). `summary_hash` alone is
    // sufficient. `CREATE INDEX IF NOT EXISTS` would silently keep the old
    // definition on an already-migrated DB (same index name), so drop it
    // first if it still has the old column list.
    let old_index_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='index' AND name='idx_memories_topic_hash'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_err)?;
    if let Some(sql) = old_index_sql
        && sql.contains("LOWER(topic)")
    {
        conn.execute_batch("DROP INDEX idx_memories_topic_hash;")
            .map_err(db_err)?;
    }
    // Audit finding: any DB that hit the accented-topic dedup bug the old
    // composite index let through (see comment above) already has two or
    // more rows sharing one non-null `summary_hash`. `CREATE UNIQUE INDEX`
    // below would then fail outright with a UNIQUE constraint error,
    // propagating up through `init_db_with_dims` and bricking exactly the
    // DBs this fix was meant to repair. Deduplicate first — keep the
    // earliest-inserted row per `summary_hash` group (lowest rowid), drop
    // the rest. A no-op (empty scan) on any DB that never hit the bug.
    conn.execute_batch(
        "DELETE FROM memories
            WHERE summary_hash IS NOT NULL
              AND rowid NOT IN (
                SELECT MIN(rowid) FROM memories
                WHERE summary_hash IS NOT NULL
                GROUP BY summary_hash
              );",
    )
    .map_err(db_err)?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_memories_topic_hash
            ON memories(summary_hash) WHERE summary_hash IS NOT NULL;",
    )
    .map_err(db_err)?;

    // Check if FTS table already exists (memories). Atomic via BEGIN
    // IMMEDIATE: a plain check-then-create from Rust is a TOCTOU race —
    // two processes opening the same brand-new DB concurrently can both
    // see "missing" and both try to create it; the loser gets a hard
    // "table already exists" error or a broken FTS5 vtable ("vtable
    // constructor failed"), found via real concurrent testing. Acquiring
    // the write lock before re-checking makes the loser's re-check
    // correctly see the winner's already-committed table and no-op.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let memories_fts_init: Result<(), IcmError> = (|| {
        if !fts_table_exists(conn, "memories_fts")? {
            conn.execute_batch(
                "
            CREATE VIRTUAL TABLE memories_fts USING fts5(
                id,
                topic,
                summary,
                keywords,
                content='memories',
                content_rowid='rowid'
            );

            CREATE TRIGGER memories_ai AFTER INSERT ON memories BEGIN
                INSERT INTO memories_fts(rowid, id, topic, summary, keywords)
                VALUES (new.rowid, new.id, new.topic, new.summary, new.keywords);
            END;

            CREATE TRIGGER memories_ad AFTER DELETE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, id, topic, summary, keywords)
                VALUES('delete', old.rowid, old.id, old.topic, old.summary, old.keywords);
            END;

            CREATE TRIGGER memories_au AFTER UPDATE OF topic, summary, keywords ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, id, topic, summary, keywords)
                VALUES('delete', old.rowid, old.id, old.topic, old.summary, old.keywords);
                INSERT INTO memories_fts(rowid, id, topic, summary, keywords)
                VALUES (new.rowid, new.id, new.topic, new.summary, new.keywords);
            END;
            ",
            )
            .map_err(db_err)?;
        }
        Ok(())
    })();
    match memories_fts_init {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(db_err)?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }

    // Check if concepts FTS table already exists. Same TOCTOU race as
    // memories_fts above (BEGIN IMMEDIATE fix) — see its comment.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let concepts_fts_init: Result<(), IcmError> = (|| {
        if !fts_table_exists(conn, "concepts_fts")? {
            conn.execute_batch(
                "
            CREATE VIRTUAL TABLE concepts_fts USING fts5(
                id,
                name,
                definition,
                labels,
                content='concepts',
                content_rowid='rowid'
            );

            CREATE TRIGGER concepts_ai AFTER INSERT ON concepts BEGIN
                INSERT INTO concepts_fts(rowid, id, name, definition, labels)
                VALUES (new.rowid, new.id, new.name, new.definition, new.labels);
            END;

            CREATE TRIGGER concepts_ad AFTER DELETE ON concepts BEGIN
                INSERT INTO concepts_fts(concepts_fts, rowid, id, name, definition, labels)
                VALUES('delete', old.rowid, old.id, old.name, old.definition, old.labels);
            END;

            CREATE TRIGGER concepts_au AFTER UPDATE ON concepts BEGIN
                INSERT INTO concepts_fts(concepts_fts, rowid, id, name, definition, labels)
                VALUES('delete', old.rowid, old.id, old.name, old.definition, old.labels);
                INSERT INTO concepts_fts(rowid, id, name, definition, labels)
                VALUES (new.rowid, new.id, new.name, new.definition, new.labels);
            END;
            ",
            )
            .map_err(db_err)?;
        }
        Ok(())
    })();
    match concepts_fts_init {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(db_err)?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }

    // Metadata key-value table for internal state (e.g. last_decay_at)
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS icm_metadata (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )
    .map_err(db_err)?;

    // Feedback table
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS feedback (
            id TEXT PRIMARY KEY,
            topic TEXT NOT NULL,
            context TEXT NOT NULL,
            predicted TEXT NOT NULL,
            corrected TEXT NOT NULL,
            reason TEXT,
            source TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            applied_count INTEGER DEFAULT 0,
            embedding BLOB
        );
        CREATE INDEX IF NOT EXISTS idx_feedback_topic ON feedback(topic);
        ",
    )
    .map_err(db_err)?;

    // Migration: add `embedding` to `feedback` for existing DBs that
    // predate feedback search's semantic fallback (manual-testing finding
    // — see Feedback::embedding's doc comment). Must run after the table
    // above exists, unlike the memories/summary_hash migration higher up.
    if let Err(e) = conn.execute("ALTER TABLE feedback ADD COLUMN embedding BLOB", []) {
        let msg = e.to_string();
        if !msg.contains("duplicate column name") {
            return Err(db_err(e));
        }
    }

    // Feedback FTS table. Same TOCTOU race as memories_fts above (BEGIN
    // IMMEDIATE fix) — see its comment.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let feedback_fts_init: Result<(), IcmError> = (|| {
        if !fts_table_exists(conn, "feedback_fts")? {
            conn.execute_batch(
                "
            CREATE VIRTUAL TABLE feedback_fts USING fts5(
                id, topic, context, predicted, corrected, reason,
                content='feedback', content_rowid='rowid'
            );

            CREATE TRIGGER feedback_ai AFTER INSERT ON feedback BEGIN
                INSERT INTO feedback_fts(rowid, id, topic, context, predicted, corrected, reason)
                VALUES (new.rowid, new.id, new.topic, new.context, new.predicted, new.corrected, new.reason);
            END;

            CREATE TRIGGER feedback_ad AFTER DELETE ON feedback BEGIN
                INSERT INTO feedback_fts(feedback_fts, rowid, id, topic, context, predicted, corrected, reason)
                VALUES('delete', old.rowid, old.id, old.topic, old.context, old.predicted, old.corrected, old.reason);
            END;

            CREATE TRIGGER feedback_au AFTER UPDATE ON feedback BEGIN
                INSERT INTO feedback_fts(feedback_fts, rowid, id, topic, context, predicted, corrected, reason)
                VALUES('delete', old.rowid, old.id, old.topic, old.context, old.predicted, old.corrected, old.reason);
                INSERT INTO feedback_fts(rowid, id, topic, context, predicted, corrected, reason)
                VALUES (new.rowid, new.id, new.topic, new.context, new.predicted, new.corrected, new.reason);
            END;
            ",
            )
            .map_err(db_err)?;
        }
        Ok(())
    })();
    match feedback_fts_init {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(db_err)?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }

    // Structured facts (issue #273): one row per `(entity, key,
    // created_at)`. The unique index keyed on `(entity, key)` filtered
    // by `superseded_at IS NULL` enforces "at most one active row
    // per slot" at the DB layer — supersession is handled by the
    // app via `UPDATE … SET superseded_at = …` followed by `INSERT`.
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS facts (
            id TEXT PRIMARY KEY,
            entity TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            superseded_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_facts_entity ON facts(entity);
        CREATE INDEX IF NOT EXISTS idx_facts_entity_key ON facts(entity, key);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_facts_active_unique
            ON facts(entity, key) WHERE superseded_at IS NULL;
        ",
    )
    .map_err(db_err)?;

    // Transcripts (verbatim sessions + messages)
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY,
            agent TEXT NOT NULL DEFAULT '',
            project TEXT,
            started_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            metadata TEXT NOT NULL DEFAULT '{}'
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_project ON sessions(project);
        CREATE INDEX IF NOT EXISTS idx_sessions_started ON sessions(started_at);
        CREATE INDEX IF NOT EXISTS idx_sessions_updated ON sessions(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_sessions_project_updated ON sessions(project, updated_at DESC);

        CREATE TABLE IF NOT EXISTS messages (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            tool_name TEXT,
            tokens INTEGER,
            ts TEXT NOT NULL,
            metadata TEXT NOT NULL DEFAULT '{}'
        );
        CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id);
        CREATE INDEX IF NOT EXISTS idx_messages_ts ON messages(ts);
        CREATE INDEX IF NOT EXISTS idx_messages_role ON messages(role);
        CREATE INDEX IF NOT EXISTS idx_messages_session_ts ON messages(session_id, ts);

        -- Async-extraction queue. When `[extraction.summarizer].provider`
        -- is set to anything other than `none`, hooks insert raw tool
        -- output here (one row per fire) instead of running the inline
        -- fastembed extractor (which costs ~3.7s per process due to model
        -- load). A separate worker (`icm extract-pending` or the
        -- SessionEnd async fork) dequeues rows in batches and calls the
        -- configured LLM CLI. See feat/extraction-provider-async PR.
        CREATE TABLE IF NOT EXISTS pending_extractions (
            id TEXT PRIMARY KEY,
            project TEXT NOT NULL,
            tool_name TEXT NOT NULL DEFAULT '',
            raw_output TEXT NOT NULL,
            captured_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_pending_extractions_captured
            ON pending_extractions(captured_at);

        -- Async-consolidation queue (issue #179). When
        -- `[consolidate.summarizer].provider` is set to anything other
        -- than `none`, the auto-consolidate path enqueues a job here
        -- instead of running the LLM inline on the hot store path. A
        -- worker (`icm consolidate-pending` or the SessionEnd async
        -- fork) drains it. Rows keep their terminal status (done/failed)
        -- instead of being deleted, so `icm consolidate-jobs` can show
        -- history and a failed job can be retried.
        CREATE TABLE IF NOT EXISTS pending_consolidations (
            id TEXT PRIMARY KEY,
            topic TEXT NOT NULL,
            project TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'pending',
            error TEXT,
            created_at TEXT NOT NULL,
            completed_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_pending_consolidations_status
            ON pending_consolidations(status, created_at);

        -- Structured hook telemetry. Every `icm hook <event>` invocation
        -- records one row so users can audit what fired, how long it took,
        -- what its outcome was, and whether the async extraction path was
        -- triggered. Designed for fast inserts (no FTS, single insert per
        -- fire). Used by `icm hook-log` and `icm hook-stats`.
        CREATE TABLE IF NOT EXISTS hook_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts TEXT NOT NULL,
            event TEXT NOT NULL,
            project TEXT,
            session_id TEXT,
            tool_name TEXT,
            duration_ms INTEGER,
            exit_code INTEGER NOT NULL DEFAULT 0,
            payload_size INTEGER,
            note TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_hook_events_ts
            ON hook_events(ts);
        CREATE INDEX IF NOT EXISTS idx_hook_events_event
            ON hook_events(event);

        -- Auto-captured 'code areas' the agent worked in during a
        -- session. Populated by the PostToolUse hook
        -- (`icm hook post`) whenever the upstream tool call is an
        -- Edit / Write / MultiEdit / NotebookEdit. Same project +
        -- file_path increments `touch_count` rather than creating a
        -- duplicate row, so the table grows in file count not in
        -- edit count. See issue #196.
        CREATE TABLE IF NOT EXISTS code_areas (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            project TEXT NOT NULL,
            file_path TEXT NOT NULL,
            description TEXT,
            session_id TEXT,
            tool_name TEXT,
            touch_count INTEGER NOT NULL DEFAULT 1,
            first_touched_at TEXT NOT NULL,
            last_touched_at TEXT NOT NULL,
            UNIQUE(project, file_path)
        );
        CREATE INDEX IF NOT EXISTS idx_code_areas_project
            ON code_areas(project);
        CREATE INDEX IF NOT EXISTS idx_code_areas_last_touched
            ON code_areas(last_touched_at);
        ",
    )
    .map_err(db_err)?;

    // FTS5 over messages.content (+ role/tool_name so 'role:tool' style
    // filters work). Same TOCTOU race as memories_fts above (BEGIN
    // IMMEDIATE fix) — see its comment.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let messages_fts_init: Result<(), IcmError> = (|| {
        if !fts_table_exists(conn, "messages_fts")? {
            conn.execute_batch(
                "
            CREATE VIRTUAL TABLE messages_fts USING fts5(
                id UNINDEXED,
                session_id UNINDEXED,
                role,
                content,
                tool_name,
                content='messages',
                content_rowid='rowid'
            );

            CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, id, session_id, role, content, tool_name)
                VALUES (new.rowid, new.id, new.session_id, new.role, new.content, COALESCE(new.tool_name, ''));
            END;

            CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, id, session_id, role, content, tool_name)
                VALUES('delete', old.rowid, old.id, old.session_id, old.role, old.content, COALESCE(old.tool_name, ''));
            END;

            CREATE TRIGGER messages_au AFTER UPDATE OF role, content, tool_name ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, id, session_id, role, content, tool_name)
                VALUES('delete', old.rowid, old.id, old.session_id, old.role, old.content, COALESCE(old.tool_name, ''));
                INSERT INTO messages_fts(rowid, id, session_id, role, content, tool_name)
                VALUES (new.rowid, new.id, new.session_id, new.role, new.content, COALESCE(new.tool_name, ''));
            END;
            ",
            )
            .map_err(db_err)?;
        }
        Ok(())
    })();
    match messages_fts_init {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(db_err)?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }

    // Migration: add updated_at column if missing (existing DBs pre-0.3.1)
    let has_updated_at: bool = conn
        .prepare("SELECT COUNT(*) FROM pragma_table_info('memories') WHERE name='updated_at'")
        .and_then(|mut s| s.query_row([], |row| row.get(0)))
        .map_err(db_err)?;

    if !has_updated_at {
        add_column_if_missing(conn, "ALTER TABLE memories ADD COLUMN updated_at TEXT")?;
        conn.execute_batch("UPDATE memories SET updated_at = created_at WHERE updated_at IS NULL;")
            .map_err(db_err)?;
    }

    // Migration: add embedding column if missing (existing DBs)
    let has_embedding: bool = conn
        .prepare("SELECT COUNT(*) FROM pragma_table_info('memories') WHERE name='embedding'")
        .and_then(|mut s| s.query_row([], |row| row.get(0)))
        .map_err(db_err)?;

    if !has_embedding {
        add_column_if_missing(conn, "ALTER TABLE memories ADD COLUMN embedding BLOB")?;
    }

    // Migration: provenance and invalidation on concept links.
    add_column_if_missing(conn, "ALTER TABLE concept_links ADD COLUMN source TEXT")?;
    add_column_if_missing(
        conn,
        "ALTER TABLE concept_links ADD COLUMN invalidated_at TEXT",
    )?;
    migrate_concept_links_history(conn)?;
    // Migration: per-memoir ontology (NULL keeps a memoir free-form).
    add_column_if_missing(conn, "ALTER TABLE memoirs ADD COLUMN ontology TEXT")?;

    // Migration: scope FTS UPDATE trigger to indexed columns only (fixes #44).
    // The old trigger fired on ANY update (including update_access, apply_decay)
    // which churned the FTS index and could create ghost entries.
    migrate_fts_update_trigger(conn)?;

    // sqlite-vec virtual table for vector search (dimension-aware). The
    // existence check + first-time create is the same TOCTOU race as the
    // FTS5 tables above (BEGIN IMMEDIATE fix) — see memories_fts's
    // comment. The already-exists + dims-mismatch-recreate branch below
    // is unaffected: it has its own transaction and only runs when the
    // table demonstrably existed before this connection opened it.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
    let vec_create_result: Result<bool, IcmError> = (|| {
        let exists: bool = conn
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='vec_memories'",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        if !exists {
            create_vec_table(conn, embedding_dims)?;
        }
        Ok(exists)
    })();
    let vec_exists = match vec_create_result {
        Ok(existed_before) => {
            conn.execute_batch("COMMIT;").map_err(db_err)?;
            existed_before
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    };

    // Dimension the vector index actually has. Read from the table's own
    // DDL first: the metadata row is missing on legacy DBs, and assuming a
    // default there used to make a matching index look mismatched.
    let stored_meta = || -> Option<usize> {
        conn.query_row(
            "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.parse().ok())
    };
    if vec_exists {
        let table_dims = vec_table_dims(conn).or_else(stored_meta);
        if table_dims != Some(embedding_dims) {
            // Decide and act under the write lock: checking "no vector"
            // and dropping the index in two steps let another process
            // commit its first vector in between, which the DROP then
            // destroyed.
            conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;
            let recreated: Result<bool, IcmError> = (|| {
                if has_any_embedding(conn).map_err(db_err)? || embedding_model_is_recorded(conn) {
                    return Ok(false);
                }
                // No vector to lose and no model claiming the index:
                // recreate it at the requested dimension, metadata
                // included (issue #200).
                conn.execute_batch("DROP TABLE IF EXISTS vec_memories")
                    .map_err(db_err)?;
                create_vec_table(conn, embedding_dims)?;
                Ok(true)
            })();
            match recreated {
                Ok(true) => conn.execute_batch("COMMIT;").map_err(db_err)?,
                Ok(false) => {
                    conn.execute_batch("COMMIT;").map_err(db_err)?;
                    // The database holds vectors from another embedding
                    // model. Opening it must never destroy them: this
                    // branch used to DROP the index and NULL every
                    // `memories.embedding`, so a changed default model
                    // (768 -> 1024 dims between two releases), or two
                    // binaries with different defaults alternating on one
                    // database, silently wiped the vectors on every open —
                    // measured on a real database: 94.8% of memories left
                    // without one. Keep the index and the BLOBs as they
                    // are; the caller sees the stored dimension through
                    // `icm_metadata.embedding_dims` and picks a matching
                    // model or keyword-only search. Re-embedding under a
                    // new model is an explicit action
                    // (`reset_vector_index`).
                    tracing::warn!(
                        stored = ?table_dims,
                        requested = embedding_dims,
                        "embedding dimension differs from the database; existing vectors kept"
                    );
                }
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    return Err(e);
                }
            }
        }
    }

    // The index is the source of truth for the dimension; keep the
    // metadata row describing it. Missing on legacy databases, and stale
    // after some historical upgrades: without this repair such a database
    // never looks "current" and re-runs every migration on every open.
    let effective_dims = vec_table_dims(conn).unwrap_or(embedding_dims);
    if stored_meta() != Some(effective_dims) {
        conn.execute(
            "INSERT OR REPLACE INTO icm_metadata (key, value) VALUES ('embedding_dims', ?1)",
            [&effective_dims.to_string()],
        )
        .map_err(db_err)?;
    }

    // Defensive dim-drift sweep (issue #200).
    //
    // A BLOB whose length disagrees with the vector index cannot be
    // inserted into it: the sqlite-vec INSERT in auto-link back-refs then
    // rejects every neighbour update with "Dimension mismatch". Clear
    // those. The comparison is against the dimension of the index itself,
    // not the requested one — comparing to the requested dimension would
    // wipe the very vectors the branch above just decided to keep.
    let dim_bytes = (effective_dims * 4) as i64;
    conn.execute(
        "UPDATE memories SET embedding = NULL \
         WHERE embedding IS NOT NULL AND length(embedding) != ?1",
        [dim_bytes],
    )
    .map_err(db_err)?;

    Ok(())
}

/// Migrate existing DBs: replace the broad `memories_au` trigger with one
/// scoped to `UPDATE OF topic, summary, keywords` so that `update_access` /
/// `apply_decay` no longer churn the FTS index.  Also rebuilds the FTS index
/// to purge any ghost entries accumulated before this fix.
fn migrate_fts_update_trigger(conn: &Connection) -> IcmResult<()> {
    // Check if the trigger already has the scoped form by inspecting its SQL.
    let trigger_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='memories_au'",
            [],
            |row| row.get(0),
        )
        .ok();

    let needs_migration = match &trigger_sql {
        // Trigger exists but uses the old broad form (no OF clause).
        Some(sql) => !sql.contains("UPDATE OF"),
        // Trigger doesn't exist — FTS table was just created with the new form.
        None => false,
    };

    if needs_migration {
        conn.execute_batch(
            "
            DROP TRIGGER IF EXISTS memories_au;
            CREATE TRIGGER memories_au AFTER UPDATE OF topic, summary, keywords ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, id, topic, summary, keywords)
                VALUES('delete', old.rowid, old.id, old.topic, old.summary, old.keywords);
                INSERT INTO memories_fts(rowid, id, topic, summary, keywords)
                VALUES (new.rowid, new.id, new.topic, new.summary, new.keywords);
            END;
            INSERT INTO memories_fts(memories_fts) VALUES('rebuild');
            ",
        )
        .map_err(db_err)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_helpers::ensure_vec_init;

    #[test]
    fn test_init_db() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        // Second call should be idempotent
        init_db(&conn).unwrap();
    }

    /// Manual-testing finding: 10 real `icm` processes opening the same
    /// brand-new (not-yet-created) DB file concurrently reproducibly hung
    /// (several past 60s) or errored ("table memories_fts already exists",
    /// "vtable constructor failed: memories_fts", "database is locked") —
    /// and **zero** of the 10 stores actually succeeded. Root cause: each
    /// FTS5/vec0 virtual table used a plain "check sqlite_master, then
    /// CREATE" from Rust — a TOCTOU race, since `CREATE VIRTUAL TABLE` has
    /// no `IF NOT EXISTS` guard here. Reproduced at the unit level with
    /// real OS threads, each opening its own `Connection` (in-memory DBs
    /// don't share state across connections, so this needs a real file) to
    /// the same fresh path and racing `init_db`.
    #[test]
    fn concurrent_first_open_of_a_fresh_db_never_races_schema_creation() {
        ensure_vec_init();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("concurrent.db");

        // Exercise the real production entry point end to end (PRAGMA
        // ordering + BEGIN IMMEDIATE schema wrapping + the retry-on-
        // transient-error safety net), not a hand-rolled approximation.
        let handles: Vec<_> = (0..10)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || -> Result<(), IcmError> {
                    crate::store::SqliteStore::with_dims(&path, icm_core::DEFAULT_EMBEDDING_DIMS)
                        .map(|_| ())
                })
            })
            .collect();

        let mut failures = Vec::new();
        for h in handles {
            if let Err(e) = h.join().unwrap() {
                failures.push(e.to_string());
            }
        }
        assert!(
            failures.is_empty(),
            "concurrent first-open must never fail: {failures:?}"
        );

        // The schema must be fully, correctly formed afterward.
        let conn = Connection::open(&path).unwrap();
        for table in [
            "memories_fts",
            "concepts_fts",
            "feedback_fts",
            "messages_fts",
            "vec_memories",
        ] {
            assert!(
                fts_table_exists(&conn, table).unwrap(),
                "{table} must exist after concurrent init"
            );
        }
    }

    /// Simulates upgrading a pre-0.10.43 database (no `summary_hash`
    /// column on the `memories` table) with the new binary. The migration
    /// must (a) succeed without error, (b) add the missing column, and
    /// (c) leave the partial unique index in place. Regression test for
    /// the V8 retest blocker where the index was created in the same
    /// batch as `CREATE TABLE IF NOT EXISTS`, before the ALTER TABLE
    /// migration could run, bricking every existing user DB on upgrade.
    #[test]
    fn test_migration_from_pre_0_10_43_schema() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();

        // Build a legacy schema by hand: CREATE TABLE without summary_hash.
        conn.execute_batch(
            "CREATE TABLE memories (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT '',
                last_accessed TEXT NOT NULL,
                access_count INTEGER DEFAULT 0,
                weight REAL DEFAULT 1.0,
                topic TEXT NOT NULL,
                summary TEXT NOT NULL,
                raw_excerpt TEXT,
                keywords TEXT,
                importance TEXT NOT NULL,
                source_type TEXT NOT NULL,
                source_data TEXT,
                related_ids TEXT
            );",
        )
        .unwrap();

        // Seed one row that pre-dates the migration — must survive intact.
        conn.execute(
            "INSERT INTO memories (id, created_at, last_accessed, topic, summary, importance, source_type)
             VALUES ('legacy-1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'legacy', 'old summary', 'medium', 'manual')",
            [],
        )
        .unwrap();

        // Now run the new init — this is what the V8 test reproduced as a
        // bricking error. Must complete without panic.
        init_db(&conn).expect("upgrade must succeed on a legacy schema");

        // summary_hash column now exists.
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(memories)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(
            cols.iter().any(|c| c == "summary_hash"),
            "summary_hash column must be added by the migration; saw {cols:?}"
        );

        // Partial unique index now exists.
        let indices: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='index' AND name = 'idx_memories_topic_hash'")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            indices.len(),
            1,
            "idx_memories_topic_hash must exist after migration"
        );

        // Legacy row still readable, summary_hash is NULL on it.
        let (legacy_summary, legacy_hash): (String, Option<String>) = conn
            .query_row(
                "SELECT summary, summary_hash FROM memories WHERE id = 'legacy-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(legacy_summary, "old summary");
        assert!(
            legacy_hash.is_none(),
            "legacy row must keep NULL summary_hash so it doesn't conflict with the partial unique index"
        );

        // Re-running the migration is idempotent.
        init_db(&conn).expect("re-running migration must be a no-op");
    }

    /// Audit regression: a DB created under the old schema has the index as
    /// `(LOWER(topic), summary_hash)`. `CREATE INDEX IF NOT EXISTS` alone
    /// would silently keep that old (buggy, ASCII-only LOWER) definition
    /// forever since the index NAME already exists — the migration must
    /// detect and replace it.
    #[test]
    fn test_migration_replaces_old_composite_topic_hash_index() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).expect("fresh init must succeed");

        // Force the DB back to the OLD index definition, as if it had been
        // created before this fix.
        conn.execute_batch("DROP INDEX idx_memories_topic_hash;")
            .unwrap();
        conn.execute_batch(
            "CREATE UNIQUE INDEX idx_memories_topic_hash
                ON memories(LOWER(topic), summary_hash) WHERE summary_hash IS NOT NULL;",
        )
        .unwrap();
        // A database that old predates the schema-version stamp.
        conn.execute_batch("PRAGMA user_version = 0;").unwrap();

        // Re-running init_db must detect and replace the old definition.
        init_db(&conn).expect("migration must succeed");

        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='index' AND name='idx_memories_topic_hash'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            !sql.contains("LOWER(topic)"),
            "old composite index definition must be replaced, got: {sql}"
        );
    }

    /// Audit regression: a DB that hit the accented-topic dedup bug (the old
    /// composite `(LOWER(topic), summary_hash)` index let two rows share one
    /// `summary_hash` whenever their topics' SQL-LOWER() forms differed)
    /// already has duplicate `summary_hash` rows on disk. `CREATE UNIQUE
    /// INDEX idx_memories_topic_hash ON memories(summary_hash)` must not
    /// simply fail on that pre-existing duplicate — it must deduplicate
    /// first, or the fix for the accented-dedup bug bricks exactly the DBs
    /// it was meant to repair.
    #[test]
    fn test_migration_dedupes_existing_duplicate_summary_hash_before_unique_index() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).expect("fresh init must succeed");

        // Force the DB back to the OLD composite index, as if created
        // before the accented-dedup fix.
        conn.execute_batch("DROP INDEX idx_memories_topic_hash;")
            .unwrap();
        conn.execute_batch(
            "CREATE UNIQUE INDEX idx_memories_topic_hash
                ON memories(LOWER(topic), summary_hash) WHERE summary_hash IS NOT NULL;",
        )
        .unwrap();
        // A database that old predates the schema-version stamp.
        conn.execute_batch("PRAGMA user_version = 0;").unwrap();

        // Two rows whose topics differ only by the accented-letter casing
        // SQLite's ASCII-only LOWER() doesn't fold (LOWER("Décisions") =
        // "décisions" but LOWER("DÉCISIONS") = "dÉcisions" — the 'É' stays
        // uppercase) — so the old composite index treats them as distinct,
        // even though they share the SAME summary_hash (Rust's
        // Unicode-correct to_lowercase() folds both to "décisions").
        conn.execute(
            "INSERT INTO memories \
             (id, created_at, last_accessed, topic, summary, importance, source_type, summary_hash) \
             VALUES ('older-row', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', \
                     'Décisions', 'we picked postgres', 'medium', 'manual', 'dup-hash-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memories \
             (id, created_at, last_accessed, topic, summary, importance, source_type, summary_hash) \
             VALUES ('newer-row', '2026-02-01T00:00:00Z', '2026-02-01T00:00:00Z', \
                     'DÉCISIONS', 'we picked postgres', 'medium', 'manual', 'dup-hash-1')",
            [],
        )
        .unwrap();

        // Re-running init_db must NOT error out — it must dedupe first.
        init_db(&conn).expect("migration must survive pre-existing duplicate summary_hash rows");

        let remaining: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM memories WHERE summary_hash = 'dup-hash-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining, 1, "exactly one duplicate row must survive");

        let surviving_id: String = conn
            .query_row(
                "SELECT id FROM memories WHERE summary_hash = 'dup-hash-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            surviving_id, "older-row",
            "the earliest-inserted duplicate should survive, not be arbitrarily chosen"
        );

        // The new unique index must be in place and enforced going forward.
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='index' AND name='idx_memories_topic_hash'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            !sql.contains("LOWER(topic)"),
            "must be on the new definition: {sql}"
        );
    }

    #[test]
    fn test_embedding_dims_too_small() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        // dims < 64 should fail
        let result = init_db_with_dims(&conn, 32);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("embedding_dims"),
            "error should mention embedding_dims: {err}"
        );
    }

    #[test]
    fn test_embedding_dims_too_large() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        // dims > 4096 should fail
        let result = init_db_with_dims(&conn, 8192);
        assert!(result.is_err());
    }

    #[test]
    fn test_embedding_dims_boundary_valid() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        // 64 and 4096 are valid boundary values
        assert!(init_db_with_dims(&conn, 64).is_ok());

        let conn2 = Connection::open_in_memory().unwrap();
        assert!(init_db_with_dims(&conn2, 4096).is_ok());
    }

    #[test]
    fn test_memoir_tables_exist() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();

        // Verify all new tables exist
        let tables: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
                .unwrap();
            stmt.query_map([], |row| row.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        assert!(tables.contains(&"memoirs".to_string()));
        assert!(tables.contains(&"concepts".to_string()));
        assert!(tables.contains(&"concept_links".to_string()));
        assert!(tables.contains(&"concepts_fts".to_string()));
        assert!(tables.contains(&"vec_memories".to_string()));
    }

    /// Insert a memories row with a raw embedding BLOB of the given dim.
    /// Bypasses `SqliteStore::store` so we can plant blobs of the "wrong"
    /// dim and exercise the sweep path.
    fn insert_raw_memory_with_blob_dim(conn: &Connection, id: &str, dim: usize) {
        let blob = vec![0u8; dim * 4];
        conn.execute(
            "INSERT INTO memories \
             (id, created_at, last_accessed, topic, summary, importance, source_type, embedding) \
             VALUES (?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', \
                     'drift', 'drifted blob', 'medium', 'manual', ?2)",
            rusqlite::params![id, blob],
        )
        .unwrap();
    }

    fn embedding_byte_len(conn: &Connection, id: &str) -> Option<i64> {
        conn.query_row(
            "SELECT length(embedding) FROM memories WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// Opening a database with another embedding dimension must not
    /// destroy the vectors it holds. This used to NULL every blob and drop
    /// the index (the `768 -> 1024` default-model change between releases
    /// wiped real databases on first open).
    #[test]
    fn test_dim_change_keeps_existing_vectors() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        insert_raw_memory_with_blob_dim(&conn, "old-768", 768);

        init_db_with_dims(&conn, 1024).unwrap();

        assert_eq!(
            embedding_byte_len(&conn, "old-768"),
            Some(768 * 4),
            "a dimension change must keep existing vectors"
        );
        assert_eq!(vec_table_dims(&conn), Some(768), "index must be kept");
        let stored: String = conn
            .query_row(
                "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "768", "metadata must keep describing the index");

        // Settled state: later opens at either dimension change nothing
        // and need no migration.
        assert!(schema_is_current(&conn, 1024));
        init_db_with_dims(&conn, 1024).unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        assert_eq!(embedding_byte_len(&conn, "old-768"), Some(768 * 4));
    }

    /// Legacy databases have a vector index but no `embedding_dims`
    /// metadata row. The dimension must come from the index itself, not
    /// from a default: assuming one made a matching index look mismatched.
    #[test]
    fn test_missing_dims_metadata_is_read_from_the_index() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        insert_raw_memory_with_blob_dim(&conn, "old-768", 768);
        conn.execute_batch(
            "DELETE FROM icm_metadata WHERE key = 'embedding_dims';
             PRAGMA user_version = 0;",
        )
        .unwrap();

        init_db_with_dims(&conn, 1024).unwrap();

        assert_eq!(embedding_byte_len(&conn, "old-768"), Some(768 * 4));
        let stored: String = conn
            .query_row(
                "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "768", "metadata must be restored from the index");
    }

    /// With vectors kept at the index dimension, the drift sweep must
    /// compare against that dimension: comparing to the requested one
    /// would wipe the kept vectors through the back door.
    #[test]
    fn test_sweep_uses_the_index_dimension_when_vectors_are_kept() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        insert_raw_memory_with_blob_dim(&conn, "ok-768", 768);
        insert_raw_memory_with_blob_dim(&conn, "drift-384", 384);

        // Normal opens stay O(1) and skip the migration sweep; roll back the
        // schema version to simulate a migration/upgrade triggering the sweep.
        conn.execute_batch("PRAGMA user_version = 0;").unwrap();
        init_db_with_dims(&conn, 384).unwrap();

        assert_eq!(embedding_byte_len(&conn, "ok-768"), Some(768 * 4));
        assert_eq!(
            embedding_byte_len(&conn, "drift-384"),
            None,
            "a blob that cannot enter the index is still cleared"
        );
    }

    /// Issue #200: defensive sweep must repair a DB whose metadata says
    /// the dim is correct but where some blobs still carry the old dim.
    /// This mirrors users who upgraded across versions in a way that left
    /// the migration half-applied.
    #[test]
    fn test_defensive_sweep_clears_drifted_blobs() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 384).unwrap();

        // Plant a row with a 768d blob even though the DB metadata is at
        // 384d — simulates a half-finished prior migration.
        insert_raw_memory_with_blob_dim(&conn, "drift-768", 768);
        // And a row with a correct 384d blob — must be kept.
        insert_raw_memory_with_blob_dim(&conn, "ok-384", 384);

        // Normal opens stay O(1) and skip the migration sweep; roll back the
        // schema version to simulate a migration/upgrade triggering the sweep.
        conn.execute_batch("PRAGMA user_version = 0;").unwrap();
        // Re-running init when a migration fires should trigger the sweep.
        init_db_with_dims(&conn, 384).unwrap();

        assert_eq!(
            embedding_byte_len(&conn, "drift-768"),
            None,
            "drifted 768d blob must be cleared by the defensive sweep"
        );
        assert_eq!(
            embedding_byte_len(&conn, "ok-384"),
            Some(384 * 4),
            "correctly-sized 384d blob must be preserved"
        );
    }

    /// With no vector to lose, a dimension change recreates the index at
    /// the requested dimension, and metadata and index agree afterwards
    /// (issue #200: the swap is one transaction).
    #[test]
    fn test_dim_change_without_vectors_recreates_the_index() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        // A memory without embedding does not pin the dimension.
        conn.execute(
            "INSERT INTO memories (id, created_at, last_accessed, topic, summary, importance, source_type)
             VALUES ('no-vec', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 't', 's', 'medium', 'manual')",
            [],
        )
        .unwrap();

        init_db_with_dims(&conn, 384).unwrap();

        let stored: String = conn
            .query_row(
                "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "384");
        assert_eq!(vec_table_dims(&conn), Some(384));
        assert!(schema_is_current(&conn, 384));
    }

    /// An empty index that a recorded model claims is the state right after
    /// `icm embed --migrate` reset it. A process opening at another
    /// dimension must not recreate it under the migration.
    #[test]
    fn empty_index_with_a_recorded_model_is_not_recreated() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 128).unwrap();
        conn.execute(
            "INSERT INTO icm_metadata (key, value) VALUES (?1, 'new/model')",
            [icm_core::embedding_policy::META_EMBEDDING_MODEL],
        )
        .unwrap();

        init_db_with_dims(&conn, 64).unwrap();

        assert_eq!(
            vec_table_dims(&conn),
            Some(128),
            "index left to the migration"
        );
        assert!(schema_is_current(&conn, 64), "nothing left to migrate");
    }

    /// A stamp from a newer binary is left alone: writing the older one
    /// back would make two versions re-migrate on every alternate open.
    #[test]
    fn newer_schema_version_is_not_downgraded() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        let newer = SCHEMA_VERSION + 1;
        conn.execute_batch(&format!("PRAGMA user_version = {newer};"))
            .unwrap();

        init_db(&conn).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, newer);
    }

    /// A legacy database whose index matches the requested dimension but
    /// whose `embedding_dims` row is missing must get the row back, or it
    /// never qualifies for the lock-free open.
    #[test]
    fn missing_dims_metadata_is_repaired_at_the_same_dimension() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        conn.execute_batch(
            "DELETE FROM icm_metadata WHERE key = 'embedding_dims';
             PRAGMA user_version = 0;",
        )
        .unwrap();
        assert!(!schema_is_current(&conn, 768));

        init_db_with_dims(&conn, 768).unwrap();

        let stored: String = conn
            .query_row(
                "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "768");
        assert!(
            schema_is_current(&conn, 768),
            "open must be lock-free again"
        );
    }

    /// Same repair for a stale row: the index, not the metadata, says
    /// which dimension the database is at.
    #[test]
    fn stale_dims_metadata_is_repaired_from_the_index() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db_with_dims(&conn, 768).unwrap();
        conn.execute_batch("UPDATE icm_metadata SET value = '1024' WHERE key = 'embedding_dims';")
            .unwrap();

        init_db_with_dims(&conn, 768).unwrap();

        let stored: String = conn
            .query_row(
                "SELECT value FROM icm_metadata WHERE key = 'embedding_dims'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "768");
        assert_eq!(vec_table_dims(&conn), Some(768));
    }

    /// Names and SQL of the schema objects ICM itself declares, hashed.
    /// Shadow tables of the FTS5 / vec0 virtual tables are left out: their
    /// shape belongs to the extension, not to this file.
    fn schema_fingerprint(conn: &Connection) -> String {
        use sha2::{Digest, Sha256};
        let mut stmt = conn
            .prepare(
                "SELECT type, name, sql FROM sqlite_master \
                 WHERE sql IS NOT NULL \
                   AND name NOT LIKE 'sqlite_%' \
                   AND name NOT LIKE '%\\_fts\\_%' ESCAPE '\\' \
                   AND name NOT LIKE 'vec\\_memories\\_%' ESCAPE '\\' \
                 ORDER BY type, name",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .unwrap();
        let mut hasher = Sha256::new();
        for row in rows {
            let (kind, name, sql) = row.unwrap();
            // Whitespace-insensitive: reformatting a statement is not a
            // schema change.
            let sql: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
            hasher.update(format!("{kind}|{name}|{sql}\n"));
        }
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Guards the fast path of `init_db_with_dims`: a database stamped
    /// with `SCHEMA_VERSION` skips the migrations, so changing the schema
    /// without bumping the version would leave every existing database on
    /// the old shape. When this fails: bump `SCHEMA_VERSION`, then update
    /// the pair below.
    #[test]
    fn schema_fingerprint_is_paired_with_schema_version() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        let expected = (
            4,
            "f7314e82d6f80bbb1ca78ea6b510ee7f90b2bc03445c3e7cdb20a7b07c2cf353",
        );
        assert_eq!(
            (SCHEMA_VERSION, schema_fingerprint(&conn).as_str()),
            expected,
            "schema objects changed: bump SCHEMA_VERSION and update this pair"
        );
    }

    #[test]
    fn init_stamps_the_schema_version() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert!(schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));
        // Another dimension, or an unstamped database, is never "current".
        assert!(!schema_is_current(&conn, 64));
        conn.execute_batch("PRAGMA user_version = 0;").unwrap();
        assert!(!schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));
    }

    /// A database stamped by an older schema version still gets the
    /// migrations: here the scoped FTS trigger is replaced by the old
    /// broad one and the stamp rolled back, as a pre-migration database
    /// would look.
    #[test]
    fn stale_schema_version_reruns_the_migrations() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        conn.execute_batch(
            "DROP TRIGGER memories_au;
             CREATE TRIGGER memories_au AFTER UPDATE ON memories BEGIN
                 INSERT INTO memories_fts(memories_fts, rowid, id, topic, summary, keywords)
                 VALUES('delete', old.rowid, old.id, old.topic, old.summary, old.keywords);
                 INSERT INTO memories_fts(rowid, id, topic, summary, keywords)
                 VALUES (new.rowid, new.id, new.topic, new.summary, new.keywords);
             END;
             PRAGMA user_version = 0;",
        )
        .unwrap();

        init_db(&conn).unwrap();

        let trigger_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='memories_au'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(trigger_sql.contains("UPDATE OF"), "migration must re-run");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    /// `SCHEMA_VERSION` 2 was also claimed by the memoir-ontology
    /// migration, developed in parallel. A database stamped 2 by that
    /// binary has the old `concept_links` (table-level UNIQUE, no history
    /// columns); it must not be treated as current, and the migration must
    /// rebuild the table without losing rows.
    #[test]
    fn version_stamp_with_old_concept_links_still_migrates() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO memoirs (id, name, created_at, updated_at) VALUES ('m', 'm', 't', 't');
             INSERT INTO concepts (id, memoir_id, name, definition, created_at, updated_at)
                 VALUES ('a', 'm', 'a', 'd', 't', 't'), ('b', 'm', 'b', 'd', 't', 't');
             DROP INDEX idx_concept_links_active;
             DROP TABLE concept_links;
             CREATE TABLE concept_links (
                 id TEXT PRIMARY KEY,
                 source_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
                 target_id TEXT NOT NULL REFERENCES concepts(id) ON DELETE CASCADE,
                 relation TEXT NOT NULL,
                 weight REAL NOT NULL DEFAULT 1.0,
                 created_at TEXT NOT NULL,
                 UNIQUE(source_id, target_id, relation),
                 CHECK(source_id != target_id)
             );
             INSERT INTO concept_links (id, source_id, target_id, relation, created_at)
                 VALUES ('l1', 'a', 'b', 'depends_on', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
        assert!(!schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));

        init_db(&conn).unwrap();

        assert!(column_exists(&conn, "concept_links", "source"));
        assert!(column_exists(&conn, "concept_links", "invalidated_at"));
        assert!(link_history_index_exists(&conn));
        assert!(schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));
        let kept: String = conn
            .query_row("SELECT id FROM concept_links", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "l1");
        // History is now allowed: invalidate, then re-assert the same edge.
        conn.execute_batch(
            "UPDATE concept_links SET invalidated_at = 't' WHERE id = 'l1';
             INSERT INTO concept_links (id, source_id, target_id, relation, created_at)
                 VALUES ('l2', 'a', 'b', 'depends_on', 't2');",
        )
        .unwrap();
        // ...but two active rows for one edge are still refused.
        assert!(
            conn.execute_batch(
                "INSERT INTO concept_links (id, source_id, target_id, relation, created_at)
                     VALUES ('l3', 'a', 'b', 'depends_on', 't3');"
            )
            .is_err()
        );
        // Re-running the migration is a no-op.
        migrate_concept_links_history(&conn).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM concept_links", [], |row| row.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    /// `SCHEMA_VERSION` 2 was also claimed by the link-provenance
    /// migration, developed in parallel. A database stamped 2 by that
    /// binary has no `memoirs.ontology`; it must not be treated as current.
    #[test]
    fn version_stamp_without_ontology_column_still_migrates() {
        ensure_vec_init();
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        conn.execute_batch("ALTER TABLE memoirs DROP COLUMN ontology;")
            .unwrap();
        assert!(!schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));

        init_db(&conn).unwrap();

        assert!(column_exists(&conn, "memoirs", "ontology"));
        assert!(schema_is_current(&conn, icm_core::DEFAULT_EMBEDDING_DIMS));
    }

    /// The reported failure: with several agent sessions on one database,
    /// opening it — even only to read — failed with "database is locked"
    /// whenever another process held the write lock, because every open
    /// re-ran the migrations. An up-to-date database must open while a
    /// writer is mid-transaction.
    #[test]
    fn up_to_date_db_opens_while_another_connection_holds_the_write_lock() {
        ensure_vec_init();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.db");
        let dims = icm_core::DEFAULT_EMBEDDING_DIMS;
        drop(crate::store::SqliteStore::with_dims(&path, dims).unwrap());

        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch(
                "BEGIN IMMEDIATE;
                 INSERT INTO icm_metadata (key, value) VALUES ('held', 'by-writer');",
            )
            .unwrap();

        let started = std::time::Instant::now();
        let opened = crate::store::SqliteStore::with_dims(&path, dims);
        let elapsed = started.elapsed();

        writer.execute_batch("ROLLBACK;").unwrap();
        assert!(
            opened.is_ok(),
            "open must not need the write lock: {:?}",
            opened.err().map(|e| e.to_string())
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "open waited {elapsed:?} behind a writer"
        );
    }
}
