//! SQLite backend — topic merge / rename.
//!
//! Renaming a project (or reorganizing topics) otherwise leaves the old
//! topic behind and splits memory across two topics; the only workaround
//! was hand-written SQL. These operations move every row that carries a
//! `topic` column (`memories`, `feedback`, `pending_consolidations`) in one
//! transaction.

use super::rows::{parse_dt, summary_hash};
use super::*;

impl SqliteStore {
    /// Merge every memory in `from` into `into`.
    ///
    /// `summary_hash` is recomputed for every moved row because it encodes
    /// the topic: reusing the stored value would leave the dedup index
    /// stale and silently break future `INSERT OR IGNORE` dedup for those
    /// rows. `dedupe` controls what happens when a moved row's summary
    /// already exists in the target: with `dedupe == false` the whole
    /// operation aborts before any write; with `dedupe == true` the
    /// existing row is kept, absorbs the duplicate's stronger metadata and
    /// inherits every link to it, and the source duplicate is deleted.
    /// `dry_run` performs the work and rolls it back, so the returned stats
    /// describe what a real run would do.
    pub fn merge_topics(
        &self,
        from: &str,
        into: &str,
        dedupe: bool,
        dry_run: bool,
    ) -> IcmResult<TopicMergeStats> {
        let from = from.trim();
        let into = into.trim();
        if from.is_empty() {
            return Err(IcmError::InvalidInput(
                "source topic cannot be empty".into(),
            ));
        }
        if into.is_empty() {
            return Err(IcmError::InvalidInput(
                "target topic cannot be empty".into(),
            ));
        }
        if from == into {
            return Err(IcmError::InvalidInput(
                "source and target topics must differ".into(),
            ));
        }
        if self.readonly {
            return Err(IcmError::ReadOnly("merge_topics".into()));
        }

        self.run_topic_move(from, into, dedupe, dry_run, false)
    }

    /// Rename `old` to `new`. Unlike [`Self::merge_topics`], the target must
    /// not already exist — use `merge_topics` to combine two live topics.
    pub fn rename_topic(&self, old: &str, new: &str, dry_run: bool) -> IcmResult<TopicMergeStats> {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() {
            return Err(IcmError::InvalidInput(
                "source topic cannot be empty".into(),
            ));
        }
        if new.is_empty() {
            return Err(IcmError::InvalidInput(
                "target topic cannot be empty".into(),
            ));
        }
        if old == new {
            return Err(IcmError::InvalidInput(
                "source and target topics must differ".into(),
            ));
        }
        if self.readonly {
            return Err(IcmError::ReadOnly("rename_topic".into()));
        }

        self.run_topic_move(old, new, false, dry_run, true)
    }

    /// Own the transaction for a merge or rename. With
    /// `require_new_target`, the "target already exists" check runs inside
    /// the same transaction, so a concurrent store cannot slip in between
    /// the check and the move.
    fn run_topic_move(
        &self,
        from: &str,
        into: &str,
        dedupe: bool,
        dry_run: bool,
        require_new_target: bool,
    ) -> IcmResult<TopicMergeStats> {
        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(db_err)?;

        let result = if require_new_target {
            self.ensure_rename_target_free(from, into)
                .and_then(|()| self.merge_topics_inner(from, into, dedupe))
        } else {
            self.merge_topics_inner(from, into, dedupe)
        };

        match result {
            Ok(stats) => {
                if dry_run {
                    // Rollback is the whole point of a dry run: the stats
                    // were computed against the real data, but nothing is
                    // persisted.
                    let _ = self.conn.execute_batch("ROLLBACK;");
                    Ok(stats)
                } else {
                    self.conn.execute_batch("COMMIT;").map_err(db_err)?;
                    self.cache_clear();
                    Ok(stats)
                }
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(friendly_constraint_error(e, into))
            }
        }
    }

    /// Reject a rename whose target already holds memories. The comparison
    /// ignores case, as `summary_hash` does, except against the source
    /// itself so `foo -> Foo` still works.
    fn ensure_rename_target_free(&self, from: &str, into: &str) -> IcmResult<()> {
        let into_n = normalize_topic(into);
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT topic FROM memories WHERE topic != ?1")
            .map_err(db_err)?;
        let topics = stmt
            .query_map(params![from], |row| row.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        if let Some(existing) = topics.iter().find(|t| normalize_topic(t) == into_n) {
            return Err(IcmError::InvalidInput(format!(
                "target topic {existing:?} already exists; use `topic merge` to combine topics"
            )));
        }
        Ok(())
    }

    /// Transactional core of [`Self::merge_topics`]. Caller owns the
    /// transaction and the rollback on error.
    fn merge_topics_inner(
        &self,
        from: &str,
        into: &str,
        dedupe: bool,
    ) -> IcmResult<TopicMergeStats> {
        let scanned = self.count_topic(from)?;
        if scanned == 0 {
            return Err(IcmError::NotFound(format!("topic not found: {from}")));
        }
        let target_before = self.count_topic(into)?;

        let planned = self.plan_topic_move(from, into)?;
        let holders = self.existing_hash_holders(from, into, &planned)?;
        let collisions = count_collisions(&planned, &holders);
        // Abort before any write so the caller's data is untouched; the
        // count tells them whether `--dedupe` would resolve it.
        if collisions > 0 && !dedupe {
            return Err(IcmError::InvalidInput(format!(
                "merge would create {collisions} duplicate(s) in topic {into:?}; \
                 rerun with --dedupe to fold them into the existing rows"
            )));
        }

        let (moved, folded) = self.apply_topic_move(into, planned, holders)?;
        for (dropped, kept) in &folded {
            self.fold_duplicate_into(dropped, kept)?;
        }
        self.move_topic_side_tables(from, into)?;

        Ok(TopicMergeStats {
            scanned,
            moved,
            duplicates_skipped: folded.len(),
            target_before,
            target_after: self.count_topic(into)?,
        })
    }

    fn count_topic(&self, topic: &str) -> IcmResult<usize> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM memories WHERE topic = ?1",
                params![topic],
                |row| row.get(0),
            )
            .map_err(db_err)
    }

    /// Read the source rows and compute the hash each will carry in `into`.
    fn plan_topic_move(&self, from: &str, into: &str) -> IcmResult<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, summary FROM memories WHERE topic = ?1 ORDER BY rowid")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![from], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, summary)| {
                let hash = summary_hash(into, &summary);
                (id, hash)
            })
            .collect())
    }

    /// Rows outside the source that already own a hash the move would
    /// write, keyed by hash. `summary_hash` lowercases the topic and the
    /// unique index is on the hash alone, so the lookup goes by hash rather
    /// than by `topic = into`: a row in `b` blocks a move into `B`. Legacy
    /// rows predate `summary_hash` (NULL), so theirs is computed from the
    /// summary when their topic matches the target case-insensitively —
    /// otherwise a duplicate could slip past the partial unique index.
    fn existing_hash_holders(
        &self,
        from: &str,
        into: &str,
        planned: &[(String, String)],
    ) -> IcmResult<HashMap<String, String>> {
        let mut holders = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id FROM memories
                      WHERE summary_hash = ?1 AND topic != ?2
                      ORDER BY rowid LIMIT 1",
                )
                .map_err(db_err)?;
            for (_, hash) in planned {
                if holders.contains_key(hash) {
                    continue;
                }
                let holder = stmt
                    .query_row(params![hash, from], |row| row.get::<_, String>(0))
                    .optional()
                    .map_err(db_err)?;
                if let Some(id) = holder {
                    holders.insert(hash.clone(), id);
                }
            }
        }

        let into_n = normalize_topic(into);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, topic, summary FROM memories
                  WHERE summary_hash IS NULL AND topic != ?1
                  ORDER BY rowid",
            )
            .map_err(db_err)?;
        let legacy = stmt
            .query_map(params![from], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        for (id, topic, summary) in legacy {
            if normalize_topic(&topic) == into_n {
                holders.entry(summary_hash(into, &summary)).or_insert(id);
            }
        }
        Ok(holders)
    }

    /// Write the planned moves. `claimed` starts as the existing holders
    /// and grows with each move, so a duplicate is detected even when the
    /// source itself contains two rows with the same summary. Returns the
    /// number moved and the `(dropped, kept)` pairs to fold.
    fn apply_topic_move(
        &self,
        into: &str,
        planned: Vec<(String, String)>,
        mut claimed: HashMap<String, String>,
    ) -> IcmResult<(usize, Vec<(String, String)>)> {
        let mut moved = 0usize;
        let mut folded = Vec::new();
        for (id, new_hash) in planned {
            if let Some(kept) = claimed.get(&new_hash) {
                folded.push((id, kept.clone()));
                continue;
            }
            self.conn
                .execute(
                    "UPDATE memories SET topic = ?1, summary_hash = ?2 WHERE id = ?3",
                    params![into, new_hash, id],
                )
                .map_err(db_err)?;
            claimed.insert(new_hash, id);
            moved += 1;
        }
        Ok((moved, folded))
    }

    /// Fold a dropped duplicate into the row that is kept: the kept row
    /// takes the stronger metadata of the two (highest importance and
    /// weight, summed access count, union of keywords and links, latest
    /// access), every `related_ids` reference to the dropped id is
    /// redirected to the kept id, then the dropped row and its vector are
    /// deleted — the same no-orphan contract as `delete`.
    fn fold_duplicate_into(&self, dropped: &str, kept: &str) -> IcmResult<()> {
        let d = self.fold_meta(dropped)?;
        let k = self.fold_meta(kept)?;

        let importance = icm_core::max_importance(k.importance, d.importance);
        let access_count = k.access_count.saturating_add(d.access_count);
        let weight = k.weight.max(d.weight);
        let last_accessed = if parse_dt(&d.last_accessed) > parse_dt(&k.last_accessed) {
            d.last_accessed
        } else {
            k.last_accessed
        };
        let keywords = union_ordered(k.keywords, d.keywords, &[]);
        let related = union_ordered(k.related_ids, d.related_ids, &[kept, dropped]);

        self.conn
            .execute(
                "DELETE FROM vec_memories WHERE memory_id = ?1",
                params![dropped],
            )
            .map_err(db_err)?;
        self.conn
            .execute("DELETE FROM memories WHERE id = ?1", params![dropped])
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE memories
                    SET importance = ?1, access_count = ?2, weight = ?3,
                        last_accessed = ?4, keywords = ?5, related_ids = ?6
                  WHERE id = ?7",
                params![
                    importance.to_string(),
                    access_count,
                    weight,
                    last_accessed,
                    serde_json::to_string(&keywords)?,
                    serde_json::to_string(&related)?,
                    kept
                ],
            )
            .map_err(db_err)?;
        self.redirect_related_ids(dropped, kept)
    }

    fn fold_meta(&self, id: &str) -> IcmResult<FoldMeta> {
        self.conn
            .query_row(
                "SELECT importance, access_count, weight, last_accessed, keywords, related_ids
                   FROM memories WHERE id = ?1",
                params![id],
                |row| {
                    let importance: String = row.get(0)?;
                    let keywords: Option<String> = row.get(4)?;
                    let related: Option<String> = row.get(5)?;
                    Ok(FoldMeta {
                        importance: importance.parse().unwrap_or(Importance::Medium),
                        access_count: row.get(1)?,
                        weight: row.get(2)?,
                        last_accessed: row.get(3)?,
                        keywords: parse_string_list(keywords),
                        related_ids: parse_string_list(related),
                    })
                },
            )
            .map_err(db_err)
    }

    /// Rewrite every `related_ids` array that mentions `dropped` so it
    /// points at `kept` instead, without duplicates or a self-link. The
    /// `LIKE` prefilter matches the JSON-quoted id, as in `delete`.
    fn redirect_related_ids(&self, dropped: &str, kept: &str) -> IcmResult<()> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, related_ids FROM memories
                  WHERE related_ids LIKE '%\"' || ?1 || '\"%'",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![dropped], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        for (id, related) in rows {
            let redirected: Vec<String> = parse_string_list(related)
                .into_iter()
                .map(|r| if r == dropped { kept.to_string() } else { r })
                .collect();
            let cleaned = union_ordered(redirected, Vec::new(), &[id.as_str()]);
            self.conn
                .execute(
                    "UPDATE memories SET related_ids = ?1 WHERE id = ?2",
                    params![serde_json::to_string(&cleaned)?, id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// `topic` is also a column on the feedback and consolidation-queue
    /// tables; move those so the topics stay consistent.
    fn move_topic_side_tables(&self, from: &str, into: &str) -> IcmResult<()> {
        self.conn
            .execute(
                "UPDATE feedback SET topic = ?1 WHERE topic = ?2",
                params![into, from],
            )
            .map_err(db_err)?;
        // One pending job per topic (see `enqueue_pending_consolidation`):
        // when the target is already queued, the source's pending job would
        // only make the target consolidate twice, so drop it. Finished
        // (done/failed) rows are history and move as-is.
        self.conn
            .execute(
                "DELETE FROM pending_consolidations
                  WHERE topic = ?2 AND status = 'pending'
                    AND EXISTS (SELECT 1 FROM pending_consolidations
                                 WHERE topic = ?1 AND status = 'pending')",
                params![into, from],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE pending_consolidations SET topic = ?1 WHERE topic = ?2",
                params![into, from],
            )
            .map_err(db_err)?;
        Ok(())
    }
}

/// Metadata folded from a dropped duplicate into the kept row.
struct FoldMeta {
    importance: Importance,
    access_count: u32,
    weight: f64,
    last_accessed: String,
    keywords: Vec<String>,
    related_ids: Vec<String>,
}

/// The topic normalization `summary_hash` applies.
fn normalize_topic(topic: &str) -> String {
    topic.trim().to_lowercase()
}

/// Planned rows that would land on a hash already owned by a row outside
/// the source, or by an earlier source row.
fn count_collisions(planned: &[(String, String)], holders: &HashMap<String, String>) -> usize {
    let mut seen = HashSet::new();
    planned
        .iter()
        .filter(|(_, hash)| holders.contains_key(hash) || !seen.insert(hash.as_str()))
        .count()
}

fn parse_string_list(json: Option<String>) -> Vec<String> {
    json.and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

/// `first` then `second`, first occurrence wins, skipping `exclude`.
fn union_ordered(first: Vec<String>, second: Vec<String>, exclude: &[&str]) -> Vec<String> {
    let mut seen = HashSet::new();
    first
        .into_iter()
        .chain(second)
        .filter(|v| !exclude.contains(&v.as_str()) && seen.insert(v.clone()))
        .collect()
}

/// A UNIQUE violation on `summary_hash` means a duplicate the planner did
/// not anticipate; never surface the raw SQL error to the user.
fn friendly_constraint_error(e: IcmError, into: &str) -> IcmError {
    match e {
        IcmError::Database(msg) if msg.contains("UNIQUE constraint failed") => {
            IcmError::InvalidInput(format!(
                "moving memories into topic {into:?} would duplicate an existing memory; \
                 rerun `topic merge` with --dedupe to fold duplicates (nothing was changed)"
            ))
        }
        other => other,
    }
}
