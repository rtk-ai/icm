//! SQLite backend — split out of the former monolithic `store.rs`.
//!
//! `SqliteStore` and the shared row/parse helpers live in `super`
//! (`store/mod.rs`); each submodule here holds one trait impl (or a
//! coherent group of inherent methods) on that type.

use super::*;
use rusqlite::OptionalExtension;

fn row_to_memoir(row: &rusqlite::Row) -> rusqlite::Result<Memoir> {
    let id: String = row.get(0)?;
    // A corrupt ontology is an error, never a silent fallback to the
    // free-form mode: that would quietly drop every constraint the memoir
    // declared.
    let ontology = match row.get::<_, Option<String>>(6)? {
        None => None,
        Some(json) => Some(serde_json::from_str(&json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                format!(
                    "memoir {id} has a corrupt ontology ({e}); reset it with \
                     `UPDATE memoirs SET ontology = NULL WHERE id = '{id}'`"
                )
                .into(),
            )
        })?),
    };
    Ok(Memoir {
        id,
        name: row.get(1)?,
        description: row.get(2)?,
        created_at: parse_dt(&row.get::<_, String>(3)?),
        updated_at: parse_dt(&row.get::<_, String>(4)?),
        consolidation_threshold: row.get::<_, u32>(5)?,
        ontology,
    })
}

const MEMOIR_COLS: &str =
    "id, name, description, created_at, updated_at, consolidation_threshold, ontology";

/// JSON column value for a memoir's ontology; an empty one is stored as NULL.
fn ontology_json(memoir: &Memoir) -> IcmResult<Option<String>> {
    match &memoir.ontology {
        Some(o) if !o.is_empty() => Ok(Some(serde_json::to_string(o)?)),
        _ => Ok(None),
    }
}

fn row_to_concept(row: &rusqlite::Row) -> rusqlite::Result<Concept> {
    let labels_json: String = row.get(4)?;
    let labels: Vec<Label> = serde_json::from_str(&labels_json).unwrap_or_default();

    let source_ids_json: String = row.get(9)?;
    let source_memory_ids: Vec<String> = serde_json::from_str(&source_ids_json).unwrap_or_default();

    Ok(Concept {
        id: row.get(0)?,
        memoir_id: row.get(1)?,
        name: row.get(2)?,
        definition: row.get(3)?,
        labels,
        confidence: row.get(5)?,
        revision: row.get::<_, u32>(6)?,
        created_at: parse_dt(&row.get::<_, String>(7)?),
        updated_at: parse_dt(&row.get::<_, String>(8)?),
        source_memory_ids,
    })
}

const CONCEPT_COLS: &str = "id, memoir_id, name, definition, labels, confidence, \
                            revision, created_at, updated_at, source_memory_ids";

fn row_to_link(row: &rusqlite::Row) -> rusqlite::Result<ConceptLink> {
    let relation_str: String = row.get(3)?;
    let relation: Relation = relation_str.parse().unwrap_or(Relation::RelatedTo);

    Ok(ConceptLink {
        id: row.get(0)?,
        source_id: row.get(1)?,
        target_id: row.get(2)?,
        relation,
        weight: row.get(4)?,
        created_at: parse_dt(&row.get::<_, String>(5)?),
        source: row.get(6)?,
        invalidated_at: row.get::<_, Option<String>>(7)?.map(|s| parse_dt(&s)),
    })
}

/// Most recent rows returned by `get_link_history` (still oldest first).
const LINK_HISTORY_LIMIT: usize = 1000;

const LINK_COLS: &str =
    "id, source_id, target_id, relation, weight, created_at, source, invalidated_at";

// Ontology enforcement

impl SqliteStore {
    /// Rejects a concept whose `type:` labels break its memoir's ontology.
    /// A memoir without ontology (or a missing memoir, which the foreign key
    /// reports on insert) accepts anything.
    fn check_concept_ontology(&self, concept: &Concept) -> IcmResult<()> {
        let Some(ontology) = self
            .get_memoir(&concept.memoir_id)?
            .and_then(|m| m.ontology)
        else {
            return Ok(());
        };
        ontology
            .validate_concept(concept)
            .map_err(IcmError::InvalidInput)
    }

    /// Rejects a link whose relation and endpoint types match no rule of the
    /// source concept's memoir ontology.
    fn check_link_ontology(&self, link: &ConceptLink) -> IcmResult<()> {
        let (Some(source), Some(target)) = (
            self.get_concept(&link.source_id)?,
            self.get_concept(&link.target_id)?,
        ) else {
            // Unknown endpoints are reported by the foreign keys on insert.
            return Ok(());
        };
        let Some(ontology) = self.get_memoir(&source.memoir_id)?.and_then(|m| m.ontology) else {
            return Ok(());
        };
        ontology
            .validate_link(link.relation, &source, &target)
            .map_err(IcmError::InvalidInput)
    }
}

// MemoirStore impl

impl MemoirStore for SqliteStore {
    // Memoir CRUD

    fn create_memoir(&self, memoir: Memoir) -> IcmResult<String> {
        self.conn
            .execute(
                "INSERT INTO memoirs (id, name, description, created_at, updated_at,
                 consolidation_threshold, ontology)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    memoir.id,
                    memoir.name,
                    memoir.description,
                    memoir.created_at.to_rfc3339(),
                    memoir.updated_at.to_rfc3339(),
                    memoir.consolidation_threshold,
                    ontology_json(&memoir)?,
                ],
            )
            .map_err(db_err)?;
        Ok(memoir.id)
    }

    fn get_memoir(&self, id: &str) -> IcmResult<Option<Memoir>> {
        self.conn
            .prepare(&format!("SELECT {MEMOIR_COLS} FROM memoirs WHERE id = ?1"))
            .map_err(db_err)?
            .query_row(params![id], row_to_memoir)
            .optional()
            .map_err(|e| IcmError::Database(e.to_string()))
    }

    fn get_memoir_by_name(&self, name: &str) -> IcmResult<Option<Memoir>> {
        self.conn
            .prepare(&format!(
                "SELECT {MEMOIR_COLS} FROM memoirs WHERE name = ?1"
            ))
            .map_err(db_err)?
            .query_row(params![name], row_to_memoir)
            .optional()
            .map_err(|e| IcmError::Database(e.to_string()))
    }

    fn update_memoir(&self, memoir: &Memoir) -> IcmResult<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE memoirs SET name = ?2, description = ?3, updated_at = ?4,
                 consolidation_threshold = ?5, ontology = ?6 WHERE id = ?1",
                params![
                    memoir.id,
                    memoir.name,
                    memoir.description,
                    memoir.updated_at.to_rfc3339(),
                    memoir.consolidation_threshold,
                    ontology_json(memoir)?,
                ],
            )
            .map_err(db_err)?;

        if changed == 0 {
            return Err(IcmError::NotFound(memoir.id.clone()));
        }
        Ok(())
    }

    fn delete_memoir(&self, id: &str) -> IcmResult<()> {
        let changed = self
            .conn
            .execute("DELETE FROM memoirs WHERE id = ?1", params![id])
            .map_err(db_err)?;

        if changed == 0 {
            return Err(IcmError::NotFound(id.to_string()));
        }
        Ok(())
    }

    fn list_memoirs(&self) -> IcmResult<Vec<Memoir>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {MEMOIR_COLS} FROM memoirs ORDER BY name LIMIT 500"
            ))
            .map_err(db_err)?;

        let rows = stmt.query_map([], row_to_memoir).map_err(db_err)?;

        collect_rows(rows)
    }

    // Concept CRUD

    fn add_concept(&self, concept: Concept) -> IcmResult<String> {
        self.check_concept_ontology(&concept)?;
        let labels_json = serde_json::to_string(&concept.labels)?;
        let source_ids_json = serde_json::to_string(&concept.source_memory_ids)?;

        self.conn
            .execute(
                "INSERT INTO concepts (id, memoir_id, name, definition, labels, confidence,
                 revision, created_at, updated_at, source_memory_ids)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    concept.id,
                    concept.memoir_id,
                    concept.name,
                    concept.definition,
                    labels_json,
                    concept.confidence,
                    concept.revision,
                    concept.created_at.to_rfc3339(),
                    concept.updated_at.to_rfc3339(),
                    source_ids_json,
                ],
            )
            .map_err(db_err)?;
        Ok(concept.id)
    }

    fn get_concept(&self, id: &str) -> IcmResult<Option<Concept>> {
        self.conn
            .prepare(&format!(
                "SELECT {CONCEPT_COLS} FROM concepts WHERE id = ?1"
            ))
            .map_err(db_err)?
            .query_row(params![id], row_to_concept)
            .optional()
            .map_err(|e| IcmError::Database(e.to_string()))
    }

    fn get_concept_by_name(&self, memoir_id: &str, name: &str) -> IcmResult<Option<Concept>> {
        self.conn
            .prepare(&format!(
                "SELECT {CONCEPT_COLS} FROM concepts WHERE memoir_id = ?1 AND name = ?2"
            ))
            .map_err(db_err)?
            .query_row(params![memoir_id, name], row_to_concept)
            .optional()
            .map_err(|e| IcmError::Database(e.to_string()))
    }

    fn update_concept(&self, concept: &Concept) -> IcmResult<()> {
        self.check_concept_ontology(concept)?;
        let labels_json = serde_json::to_string(&concept.labels)?;
        let source_ids_json = serde_json::to_string(&concept.source_memory_ids)?;

        let changed = self
            .conn
            .execute(
                "UPDATE concepts SET memoir_id = ?2, name = ?3, definition = ?4, labels = ?5,
                 confidence = ?6, revision = ?7, updated_at = ?8, source_memory_ids = ?9
                 WHERE id = ?1",
                params![
                    concept.id,
                    concept.memoir_id,
                    concept.name,
                    concept.definition,
                    labels_json,
                    concept.confidence,
                    concept.revision,
                    concept.updated_at.to_rfc3339(),
                    source_ids_json,
                ],
            )
            .map_err(db_err)?;

        if changed == 0 {
            return Err(IcmError::NotFound(concept.id.clone()));
        }
        Ok(())
    }

    fn delete_concept(&self, id: &str) -> IcmResult<()> {
        let changed = self
            .conn
            .execute("DELETE FROM concepts WHERE id = ?1", params![id])
            .map_err(db_err)?;

        if changed == 0 {
            return Err(IcmError::NotFound(id.to_string()));
        }
        Ok(())
    }

    // Concept Search

    fn list_concepts(&self, memoir_id: &str) -> IcmResult<Vec<Concept>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {CONCEPT_COLS} FROM concepts WHERE memoir_id = ?1 ORDER BY name LIMIT 1000"
            ))
            .map_err(db_err)?;

        let rows = stmt
            .query_map(params![memoir_id], row_to_concept)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn search_concepts_fts(
        &self,
        memoir_id: &str,
        query: &str,
        limit: usize,
    ) -> IcmResult<Vec<Concept>> {
        let sanitized = sanitize_fts_query(query);
        if sanitized.is_empty() {
            return Ok(Vec::new());
        }

        let sql = format!(
            "SELECT {CONCEPT_COLS} FROM concepts
             WHERE memoir_id = ?1
               AND id IN (SELECT id FROM concepts_fts WHERE concepts_fts MATCH ?2)
             ORDER BY confidence DESC
             LIMIT ?3"
        );

        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;

        let rows = stmt
            .query_map(params![memoir_id, sanitized, limit as i64], row_to_concept)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn rank_concepts(&self, query: &str, limit: usize) -> IcmResult<Vec<Concept>> {
        // Stop words dropped: with OR, "what is the" would match everything.
        let any = sanitize_fts_query_content_any(query);
        if any.is_empty() {
            return Ok(Vec::new());
        }
        let cols = CONCEPT_COLS
            .split(", ")
            .map(|c| format!("c.{}", c.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {cols} FROM concepts_fts f JOIN concepts c ON c.rowid = f.rowid
             WHERE concepts_fts MATCH ?1
             ORDER BY bm25(concepts_fts), c.confidence DESC
             LIMIT ?2"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params![any, limit as i64], row_to_concept)
            .map_err(db_err)?;
        collect_rows(rows)
    }

    fn search_all_concepts_fts(&self, query: &str, limit: usize) -> IcmResult<Vec<Concept>> {
        let sanitized = sanitize_fts_query(query);
        if sanitized.is_empty() {
            return Ok(Vec::new());
        }

        let sql = format!(
            "SELECT {CONCEPT_COLS} FROM concepts
             WHERE id IN (SELECT id FROM concepts_fts WHERE concepts_fts MATCH ?1)
             ORDER BY confidence DESC
             LIMIT ?2"
        );

        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;

        let rows = stmt
            .query_map(params![sanitized, limit as i64], row_to_concept)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn search_concepts_by_label(
        &self,
        memoir_id: &str,
        label: &Label,
        limit: usize,
    ) -> IcmResult<Vec<Concept>> {
        // Search JSON labels column using LIKE with the serialized label pattern.
        // namespace/value come from the caller (MCP tool args) and can contain
        // %/_ ; escape them so they can't turn into unintended wildcards.
        let pattern = format!(
            "%\"namespace\":\"{}\"%\"value\":\"{}\"%",
            escape_like_wildcards(&label.namespace),
            escape_like_wildcards(&label.value)
        );

        let sql = format!(
            "SELECT {CONCEPT_COLS} FROM concepts
             WHERE memoir_id = ?1 AND labels LIKE ?2 ESCAPE '\\'
             ORDER BY confidence DESC
             LIMIT ?3"
        );

        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;

        let rows = stmt
            .query_map(params![memoir_id, pattern, limit as i64], row_to_concept)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    // Refinement

    fn refine_concept(
        &self,
        id: &str,
        new_definition: &str,
        new_source_ids: &[String],
    ) -> IcmResult<()> {
        // Get existing concept to merge source IDs
        let concept = self
            .get_concept(id)?
            .ok_or_else(|| IcmError::NotFound(id.to_string()))?;

        let mut merged_sources = concept.source_memory_ids;
        for sid in new_source_ids {
            if !merged_sources.contains(sid) {
                merged_sources.push(sid.clone());
            }
        }
        let source_ids_json = serde_json::to_string(&merged_sources)?;

        let now = Utc::now().to_rfc3339();
        let new_confidence = (concept.confidence + 0.1).min(1.0);

        self.conn
            .execute(
                "UPDATE concepts SET definition = ?2, revision = revision + 1,
                 confidence = ?3, updated_at = ?4, source_memory_ids = ?5
                 WHERE id = ?1",
                params![id, new_definition, new_confidence, now, source_ids_json],
            )
            .map_err(db_err)?;

        Ok(())
    }

    // Graph

    fn add_link(&self, link: ConceptLink) -> IcmResult<String> {
        // Reject self-links: A→A is meaningless and produces a 1-step
        // cycle. Caller usually catches this earlier but the store is
        // the authoritative invariant gate.
        if link.source_id == link.target_id {
            return Err(IcmError::InvalidInput(format!(
                "self-link rejected: source and target are the same concept ({})",
                link.source_id
            )));
        }
        // Cycle detection: BFS from `target` following outgoing edges.
        // If we can reach `source`, the new edge would close a cycle
        // (source → target → ... → source). Reject before insert.
        //
        // The BFS is bounded by the number of links currently in the
        // memoir, so worst-case it touches every link once. For typical
        // memoirs (<10k links) this is sub-millisecond.
        self.check_link_ontology(&link)?;
        if self.would_create_cycle(&link.source_id, &link.target_id)? {
            return Err(IcmError::InvalidInput(format!(
                "concept link rejected: {} → {} would create a cycle in the graph",
                link.source_id, link.target_id
            )));
        }
        // Re-asserting an invalidated edge inserts a new row: the old one
        // stays as history. Only one ACTIVE row per (source, target,
        // relation) is allowed (partial unique index idx_concept_links_active).
        self.conn
            .execute(
                "INSERT INTO concept_links (id, source_id, target_id, relation, weight, created_at,
                 source, invalidated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
                params![
                    link.id,
                    link.source_id,
                    link.target_id,
                    link.relation.to_string(),
                    link.weight,
                    link.created_at.to_rfc3339(),
                    link.source,
                ],
            )
            .map_err(db_err)?;
        Ok(link.id)
    }

    fn get_links_from(&self, concept_id: &str) -> IcmResult<Vec<ConceptLink>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {LINK_COLS} FROM concept_links WHERE source_id = ?1 AND invalidated_at IS NULL"
            ))
            .map_err(db_err)?;

        let rows = stmt
            .query_map(params![concept_id], row_to_link)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn get_links_to(&self, concept_id: &str) -> IcmResult<Vec<ConceptLink>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {LINK_COLS} FROM concept_links WHERE target_id = ?1 AND invalidated_at IS NULL"
            ))
            .map_err(db_err)?;

        let rows = stmt
            .query_map(params![concept_id], row_to_link)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn delete_link(&self, id: &str) -> IcmResult<()> {
        let changed = self
            .conn
            .execute("DELETE FROM concept_links WHERE id = ?1", params![id])
            .map_err(db_err)?;

        if changed == 0 {
            return Err(IcmError::NotFound(id.to_string()));
        }
        Ok(())
    }

    fn invalidate_link(&self, id: &str) -> IcmResult<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE concept_links SET invalidated_at = ?2
                 WHERE id = ?1 AND invalidated_at IS NULL",
                params![id, Utc::now().to_rfc3339()],
            )
            .map_err(db_err)?;
        if changed == 0 {
            let exists: bool = self
                .conn
                .query_row(
                    "SELECT COUNT(*) > 0 FROM concept_links WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .map_err(db_err)?;
            if exists {
                return Err(IcmError::InvalidInput(format!(
                    "link {id} is already invalidated"
                )));
            }
            return Err(IcmError::NotFound(id.to_string()));
        }
        Ok(())
    }

    fn get_link_history(&self, concept_id: &str) -> IcmResult<Vec<ConceptLink>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT * FROM (
                    SELECT {LINK_COLS} FROM concept_links
                    WHERE source_id = ?1 OR target_id = ?1
                    ORDER BY created_at DESC, rowid DESC
                    LIMIT {LINK_HISTORY_LIMIT}
                 ) ORDER BY created_at"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![concept_id], row_to_link)
            .map_err(db_err)?;
        collect_rows(rows)
    }

    fn get_neighbors(
        &self,
        concept_id: &str,
        relation: Option<Relation>,
    ) -> IcmResult<Vec<Concept>> {
        let (sql, p_relation);

        let base = format!(
            "SELECT {CONCEPT_COLS} FROM concepts WHERE id IN (
                SELECT target_id FROM concept_links WHERE source_id = ?1 AND invalidated_at IS NULL {{filter}}
                UNION
                SELECT source_id FROM concept_links WHERE target_id = ?1 AND invalidated_at IS NULL {{filter}}
            )"
        );

        if let Some(ref r) = relation {
            p_relation = r.to_string();
            let filtered = base.replace("{filter}", "AND relation = ?2");
            sql = filtered;
        } else {
            p_relation = String::new();
            sql = base.replace("{filter}", "");
        };

        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;

        let rows = if relation.is_some() {
            stmt.query_map(params![concept_id, p_relation], row_to_concept)
                .map_err(db_err)?
        } else {
            stmt.query_map(params![concept_id], row_to_concept)
                .map_err(db_err)?
        };

        collect_rows(rows)
    }

    fn get_neighborhood(
        &self,
        concept_id: &str,
        depth: usize,
    ) -> IcmResult<(Vec<Concept>, Vec<ConceptLink>)> {
        const CHUNK_SIZE: usize = 500;

        let mut visited: HashSet<String> = HashSet::new();
        let mut concepts = Vec::new();
        let mut links = Vec::new();

        // Seed with the root concept
        let mut frontier = if let Some(root) = self.get_concept(concept_id)? {
            let root_id = root.id.clone();
            visited.insert(root_id.clone());
            concepts.push(root);
            vec![root_id]
        } else {
            return Err(IcmError::NotFound(concept_id.to_string()));
        };

        for _ in 0..depth {
            if frontier.is_empty() {
                break;
            }

            // Batch outgoing links for the current BFS frontier.
            let mut outgoing_by_src: HashMap<String, Vec<ConceptLink>> = HashMap::new();
            for chunk in frontier.chunks(CHUNK_SIZE) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT {LINK_COLS} FROM concept_links \
                     WHERE source_id IN ({placeholders}) AND invalidated_at IS NULL"
                );
                let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(chunk.iter()), row_to_link)
                    .map_err(db_err)?;
                for link in collect_rows(rows)? {
                    outgoing_by_src
                        .entry(link.source_id.clone())
                        .or_default()
                        .push(link);
                }
            }

            // Batch incoming links for the current BFS frontier.
            let mut incoming_by_dst: HashMap<String, Vec<ConceptLink>> = HashMap::new();
            for chunk in frontier.chunks(CHUNK_SIZE) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT {LINK_COLS} FROM concept_links \
                     WHERE target_id IN ({placeholders}) AND invalidated_at IS NULL"
                );
                let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(chunk.iter()), row_to_link)
                    .map_err(db_err)?;
                for link in collect_rows(rows)? {
                    incoming_by_dst
                        .entry(link.target_id.clone())
                        .or_default()
                        .push(link);
                }
            }

            // Collect all unvisited neighbor concept IDs across this frontier.
            let mut to_fetch_set: HashSet<String> = HashSet::new();
            for id in &frontier {
                if let Some(out) = outgoing_by_src.get(id) {
                    for link in out {
                        if !visited.contains(&link.target_id) {
                            to_fetch_set.insert(link.target_id.clone());
                        }
                    }
                }
                if let Some(inc) = incoming_by_dst.get(id) {
                    for link in inc {
                        if !visited.contains(&link.source_id) {
                            to_fetch_set.insert(link.source_id.clone());
                        }
                    }
                }
            }

            // Batch fetch candidate neighbor concepts.
            let mut concept_map: HashMap<String, Concept> =
                HashMap::with_capacity(to_fetch_set.len());
            if !to_fetch_set.is_empty() {
                let to_fetch: Vec<String> = to_fetch_set.into_iter().collect();
                for chunk in to_fetch.chunks(CHUNK_SIZE) {
                    let placeholders = std::iter::repeat_n("?", chunk.len())
                        .collect::<Vec<_>>()
                        .join(",");
                    let sql =
                        format!("SELECT {CONCEPT_COLS} FROM concepts WHERE id IN ({placeholders})");
                    let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
                    let rows = stmt
                        .query_map(rusqlite::params_from_iter(chunk.iter()), row_to_concept)
                        .map_err(db_err)?;
                    for c in collect_rows(rows)? {
                        concept_map.insert(c.id.clone(), c);
                    }
                }
            }

            // Replay exact per-node BFS order (outgoing then incoming).
            let mut next_frontier = Vec::new();
            for current_id in frontier {
                if let Some(outgoing) = outgoing_by_src.remove(&current_id) {
                    for link in outgoing {
                        if !visited.contains(&link.target_id)
                            && let Some(c) = concept_map.remove(&link.target_id)
                        {
                            visited.insert(c.id.clone());
                            next_frontier.push(c.id.clone());
                            concepts.push(c);
                        }
                        links.push(link);
                    }
                }
                if let Some(incoming) = incoming_by_dst.remove(&current_id) {
                    for link in incoming {
                        if !visited.contains(&link.source_id)
                            && let Some(c) = concept_map.remove(&link.source_id)
                        {
                            visited.insert(c.id.clone());
                            next_frontier.push(c.id.clone());
                            concepts.push(c);
                        }
                        links.push(link);
                    }
                }
            }

            frontier = next_frontier;
        }

        Ok((concepts, links))
    }

    // Stats

    fn memoir_stats(&self, memoir_id: &str) -> IcmResult<MemoirStats> {
        let total_concepts: usize = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM concepts WHERE memoir_id = ?1",
                params![memoir_id],
                |row| row.get(0),
            )
            .map_err(db_err)?;

        let total_links: usize = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM concept_links
                 WHERE source_id IN (SELECT id FROM concepts WHERE memoir_id = ?1)
                   AND invalidated_at IS NULL",
                params![memoir_id],
                |row| row.get(0),
            )
            .map_err(db_err)?;

        let avg_confidence: f32 = if total_concepts > 0 {
            self.conn
                .query_row(
                    "SELECT AVG(confidence) FROM concepts WHERE memoir_id = ?1",
                    params![memoir_id],
                    |row| row.get(0),
                )
                .map_err(db_err)?
        } else {
            0.0
        };

        // Count labels via SQL — avoids loading all concepts into memory
        let mut label_stmt = self
            .conn
            .prepare("SELECT labels FROM concepts WHERE memoir_id = ?1 AND labels != '[]'")
            .map_err(db_err)?;
        let label_rows = label_stmt
            .query_map(params![memoir_id], |row| row.get::<_, String>(0))
            .map_err(db_err)?;
        let mut label_map: HashMap<String, usize> = HashMap::new();
        for row in label_rows {
            let raw = row.map_err(db_err)?;
            if let Ok(labels) = serde_json::from_str::<Vec<Label>>(&raw) {
                for l in labels {
                    *label_map.entry(l.to_string()).or_insert(0) += 1;
                }
            }
        }
        let mut label_counts: Vec<(String, usize)> = label_map.into_iter().collect();
        label_counts.sort_by_key(|b| std::cmp::Reverse(b.1));

        Ok(MemoirStats {
            total_concepts,
            total_links,
            avg_confidence,
            label_counts,
        })
    }

    fn get_links_for_memoir(&self, memoir_id: &str) -> IcmResult<Vec<ConceptLink>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {LINK_COLS} FROM concept_links
                 WHERE source_id IN (SELECT id FROM concepts WHERE memoir_id = ?1)
                   AND invalidated_at IS NULL
                 LIMIT 5000"
            ))
            .map_err(db_err)?;

        let rows = stmt
            .query_map(params![memoir_id], row_to_link)
            .map_err(db_err)?;

        collect_rows(rows)
    }

    fn batch_memoir_concept_counts(&self) -> IcmResult<HashMap<String, usize>> {
        let mut stmt = self
            .conn
            .prepare("SELECT memoir_id, COUNT(*) FROM concepts GROUP BY memoir_id")
            .map_err(db_err)?;

        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, usize>(1)?))
            })
            .map_err(db_err)?;

        let mut map = HashMap::new();
        for row in rows {
            let (id, count) = row.map_err(db_err)?;
            map.insert(id, count);
        }
        Ok(map)
    }
}
