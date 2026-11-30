//! Tests for topic merge / rename (`store::tests`).

use super::*;

fn stored_hash(store: &SqliteStore, id: &str) -> String {
    store
        .conn
        .query_row(
            "SELECT summary_hash FROM memories WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .unwrap()
}

fn vec_count(store: &SqliteStore, id: &str) -> i64 {
    store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM vec_memories WHERE memory_id = ?1",
            params![id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn merge_moves_memories_and_recomputes_hash() {
    let store = test_store();
    let moved = store.store(make_memory("old", "shared fact")).unwrap();
    let also_moved = store.store(make_memory("old", "only in old")).unwrap();
    let target = store.store(make_memory("new", "already here")).unwrap();

    let stats = store.merge_topics("old", "new", false, false).unwrap();
    assert_eq!(stats.scanned, 2);
    assert_eq!(stats.moved, 2);
    assert_eq!(stats.duplicates_skipped, 0);
    assert_eq!(stats.target_before, 1);
    assert_eq!(stats.target_after, 3);

    assert_eq!(store.count_by_topic("old").unwrap(), 0);
    assert_eq!(store.count_by_topic("new").unwrap(), 3);

    // summary_hash encodes the topic; reusing the stored value would leave
    // the dedup index stale and silently break future INSERT OR IGNORE.
    assert_eq!(
        stored_hash(&store, &moved),
        crate::store::rows::summary_hash("new", "shared fact")
    );
    assert_eq!(
        stored_hash(&store, &also_moved),
        crate::store::rows::summary_hash("new", "only in old")
    );
    assert_eq!(
        stored_hash(&store, &target),
        crate::store::rows::summary_hash("new", "already here")
    );

    // The memories_au trigger must follow the move into FTS.
    let fts_hits: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'shared'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fts_hits, 1);
}

#[test]
fn merge_dry_run_changes_nothing() {
    let store = test_store();
    store.store(make_memory("old", "fact one")).unwrap();
    store.store(make_memory("new", "fact two")).unwrap();

    let stats = store.merge_topics("old", "new", false, true).unwrap();
    assert_eq!(stats.moved, 1);
    assert_eq!(stats.target_after, 2);

    assert_eq!(store.count_by_topic("old").unwrap(), 1);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
}

#[test]
fn merge_collision_aborts_without_write() {
    let store = test_store();
    store
        .store(make_memory("old", "duplicate summary"))
        .unwrap();
    store
        .store(make_memory("new", "duplicate summary"))
        .unwrap();

    let err = store.merge_topics("old", "new", false, false).unwrap_err();
    assert!(matches!(err, IcmError::InvalidInput(_)));

    // The abort must roll the whole transaction back.
    assert_eq!(store.count_by_topic("old").unwrap(), 1);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
}

#[test]
fn merge_dedupe_keeps_target_and_cleans_vectors() {
    let store = test_store();
    let mut dup = make_memory("old", "duplicate summary");
    dup.embedding = Some(vec![0.1; icm_core::DEFAULT_EMBEDDING_DIMS]);
    let dup_id = store.store(dup).unwrap();
    let mut target_mem = make_memory("new", "duplicate summary");
    target_mem.embedding = Some(vec![0.2; icm_core::DEFAULT_EMBEDDING_DIMS]);
    let target = store.store(target_mem).unwrap();

    let stats = store.merge_topics("old", "new", true, false).unwrap();
    assert_eq!(stats.scanned, 1);
    assert_eq!(stats.moved, 0);
    assert_eq!(stats.duplicates_skipped, 1);
    assert_eq!(stats.target_after, 1);

    assert_eq!(store.count_by_topic("old").unwrap(), 0);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
    assert_eq!(
        vec_count(&store, &dup_id),
        0,
        "dropped duplicate must not leave an orphaned vector"
    );
    assert_eq!(vec_count(&store, &target), 1);
}

#[test]
fn merge_dedupe_catches_legacy_target_without_hash() {
    let store = test_store();
    let legacy = store.store(make_memory("new", "legacy summary")).unwrap();
    store
        .conn
        .execute(
            "UPDATE memories SET summary_hash = NULL WHERE id = ?1",
            params![legacy],
        )
        .unwrap();
    store.store(make_memory("old", "legacy summary")).unwrap();

    let stats = store.merge_topics("old", "new", true, false).unwrap();
    assert_eq!(stats.duplicates_skipped, 1);
    assert_eq!(stats.moved, 0);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
}

#[test]
fn merge_moves_feedback_rows() {
    let store = test_store();
    store.store(make_memory("old", "memory in old")).unwrap();
    store
        .store_feedback(make_feedback("old", "ctx", "a", "b"))
        .unwrap();

    store.merge_topics("old", "new", false, false).unwrap();

    let moved = store.list_feedback(Some("new"), 10).unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].topic, "new");
    assert!(store.list_feedback(Some("old"), 10).unwrap().is_empty());
}

#[test]
fn rename_topic_moves_memories() {
    let store = test_store();
    let id = store.store(make_memory("old", "rename me")).unwrap();

    let stats = store.rename_topic("old", "new", false).unwrap();
    assert_eq!(stats.moved, 1);
    assert_eq!(store.count_by_topic("old").unwrap(), 0);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
    assert_eq!(
        stored_hash(&store, &id),
        crate::store::rows::summary_hash("new", "rename me")
    );
}

#[test]
fn rename_into_existing_topic_is_rejected() {
    let store = test_store();
    store.store(make_memory("old", "a")).unwrap();
    store.store(make_memory("new", "b")).unwrap();

    let err = store.rename_topic("old", "new", false).unwrap_err();
    assert!(matches!(err, IcmError::InvalidInput(_)));
    assert_eq!(store.count_by_topic("old").unwrap(), 1);
    assert_eq!(store.count_by_topic("new").unwrap(), 1);
}

#[test]
fn merge_missing_source_is_not_found() {
    let store = test_store();
    store.store(make_memory("new", "b")).unwrap();

    let err = store
        .merge_topics("missing", "new", false, false)
        .unwrap_err();
    assert!(matches!(err, IcmError::NotFound(_)));
}

#[test]
fn merge_same_topic_is_rejected() {
    let store = test_store();
    store.store(make_memory("same", "a")).unwrap();

    let err = store
        .merge_topics("same", "same", false, false)
        .unwrap_err();
    assert!(matches!(err, IcmError::InvalidInput(_)));
}

#[test]
fn merge_preserves_identity_and_metadata() {
    // A move must not rewrite anything the caller did not ask it to change:
    // IDs, timestamps, weight, access counters, keywords, source and the
    // existing embedding all have to survive untouched (issue #560 review).
    let store = test_store();
    let mut memory = make_memory("old", "preserve me");
    let id = memory.id.clone();
    let created_at = chrono::Utc::now() - chrono::Duration::days(30);
    let updated_at = chrono::Utc::now() - chrono::Duration::days(2);
    let last_accessed = chrono::Utc::now() - chrono::Duration::hours(5);
    memory.created_at = created_at;
    memory.updated_at = updated_at;
    memory.last_accessed = last_accessed;
    memory.access_count = 7;
    memory.weight = 2.5;
    memory.raw_excerpt = Some("verbatim excerpt".into());
    memory.keywords = vec!["alpha".into(), "beta".into()];
    memory.importance = icm_core::Importance::High;
    memory.source = icm_core::MemorySource::ClaudeCode {
        session_id: "sess-1".into(),
        file_path: Some("src/main.rs".into()),
    };
    memory.related_ids = vec!["related-1".into()];
    let embedding = vec![0.25_f32; icm_core::DEFAULT_EMBEDDING_DIMS];
    memory.embedding = Some(embedding.clone());
    store.store(memory).unwrap();

    store.merge_topics("old", "new", false, false).unwrap();

    let moved = store
        .get(&id)
        .unwrap()
        .expect("memory must survive the move");
    assert_eq!(moved.id, id);
    assert_eq!(moved.topic, "new");
    assert_eq!(moved.created_at, created_at);
    assert_eq!(moved.updated_at, updated_at);
    assert_eq!(moved.last_accessed, last_accessed);
    assert_eq!(moved.access_count, 7);
    assert_eq!(moved.weight, 2.5);
    assert_eq!(moved.raw_excerpt.as_deref(), Some("verbatim excerpt"));
    assert_eq!(moved.keywords, vec!["alpha", "beta"]);
    assert_eq!(moved.importance, icm_core::Importance::High);
    assert!(matches!(
        moved.source,
        icm_core::MemorySource::ClaudeCode {
            session_id,
            file_path: Some(ref path),
        } if session_id == "sess-1" && path == "src/main.rs"
    ));
    assert_eq!(moved.related_ids, vec!["related-1"]);
    assert_eq!(moved.embedding, Some(embedding));
    assert_eq!(
        vec_count(&store, &id),
        1,
        "the existing embedding row must be preserved, not re-created"
    );
}

#[test]
fn merge_empty_topic_is_rejected() {
    let store = test_store();
    store.store(make_memory("old", "a")).unwrap();

    let err = store.merge_topics("", "new", false, false).unwrap_err();
    assert!(matches!(err, IcmError::InvalidInput(_)));
}

#[test]
fn merge_dedupe_folds_stronger_metadata_into_kept_row() {
    // Repro (PR #561 review): the source duplicate was critical and heavily
    // used, the target low and untouched; the merge kept target low/0 and
    // silently downgraded a "never forget" memory.
    let store = test_store();
    let mut src = make_memory("src", "same fact");
    src.importance = Importance::Critical;
    src.access_count = 50;
    src.weight = 3.0;
    src.keywords = vec!["from-src".into(), "shared".into()];
    src.related_ids = vec!["linked-from-src".into()];
    let late = chrono::Utc::now() - chrono::Duration::hours(1);
    src.last_accessed = late;
    let src_id = store.store(src).unwrap();

    let mut dst = make_memory("dst", "same fact");
    dst.importance = Importance::Low;
    dst.access_count = 0;
    dst.weight = 0.5;
    dst.keywords = vec!["shared".into(), "from-dst".into()];
    dst.last_accessed = chrono::Utc::now() - chrono::Duration::days(10);
    let dst_id = store.store(dst).unwrap();

    let stats = store.merge_topics("src", "dst", true, false).unwrap();
    assert_eq!(stats.duplicates_skipped, 1);
    assert!(store.get(&src_id).unwrap().is_none());

    let kept = store.get(&dst_id).unwrap().expect("target row is kept");
    assert_eq!(kept.importance, Importance::Critical);
    assert_eq!(kept.access_count, 50);
    assert_eq!(kept.weight, 3.0);
    assert_eq!(kept.last_accessed, late);
    assert_eq!(kept.keywords, vec!["shared", "from-dst", "from-src"]);
    assert!(kept.related_ids.contains(&"linked-from-src".to_string()));
    assert!(!kept.related_ids.contains(&src_id));
    assert!(!kept.related_ids.contains(&dst_id));
}

#[test]
fn merge_dedupe_redirects_related_ids_to_kept_row() {
    let store = test_store();
    let src_id = store.store(make_memory("src", "same fact")).unwrap();
    let dst_id = store.store(make_memory("dst", "same fact")).unwrap();
    let mut other = make_memory("other", "another memory");
    other.related_ids = vec![src_id.clone()];
    let other_id = store.store(other).unwrap();
    let mut both = make_memory("other", "links both");
    both.related_ids = vec![src_id.clone(), dst_id.clone()];
    let both_id = store.store(both).unwrap();

    store.merge_topics("src", "dst", true, false).unwrap();

    let other = store.get(&other_id).unwrap().unwrap();
    assert_eq!(other.related_ids, vec![dst_id.clone()]);
    let both = store.get(&both_id).unwrap().unwrap();
    assert_eq!(
        both.related_ids,
        vec![dst_id.clone()],
        "redirected link must not duplicate an existing one"
    );
}

#[test]
fn merge_dedupe_handles_case_variant_target() {
    // summary_hash lowercases the topic and the unique index is on the hash
    // alone: "same fact" in `b` blocks moving "same fact" into `B`. This
    // used to surface as a raw "UNIQUE constraint failed" error.
    let store = test_store();
    let lower = store.store(make_memory("b", "same fact")).unwrap();
    let src = store.store(make_memory("a", "same fact")).unwrap();
    store.store(make_memory("a", "unique fact")).unwrap();

    let err = store.merge_topics("a", "B", false, false).unwrap_err();
    assert!(
        matches!(err, IcmError::InvalidInput(ref m) if m.contains("--dedupe")),
        "got {err:?}"
    );
    assert_eq!(store.count_by_topic("a").unwrap(), 2);

    let stats = store.merge_topics("a", "B", true, false).unwrap();
    assert_eq!(stats.moved, 1);
    assert_eq!(stats.duplicates_skipped, 1);
    assert!(store.get(&src).unwrap().is_none());
    assert!(store.get(&lower).unwrap().is_some());
    assert_eq!(store.count_by_topic("a").unwrap(), 0);
}

#[test]
fn merge_dedupes_pending_consolidation_jobs() {
    let store = test_store();
    store.store(make_memory("old", "fact old")).unwrap();
    store.store(make_memory("new", "fact new")).unwrap();
    store.enqueue_pending_consolidation("old", "").unwrap();
    let kept_job = store.enqueue_pending_consolidation("new", "").unwrap();

    store.merge_topics("old", "new", false, false).unwrap();

    let jobs = store.list_pending_consolidation_jobs(10).unwrap();
    assert_eq!(jobs.len(), 1, "target must be consolidated once");
    assert_eq!(jobs[0].id, kept_job);
    assert_eq!(jobs[0].topic, "new");
}

#[test]
fn merge_moves_pending_job_when_target_not_queued() {
    let store = test_store();
    store.store(make_memory("old", "fact old")).unwrap();
    store.enqueue_pending_consolidation("old", "").unwrap();

    store.merge_topics("old", "new", false, false).unwrap();

    let jobs = store.list_pending_consolidation_jobs(10).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].topic, "new");
}

#[test]
fn rename_into_case_variant_of_existing_topic_is_rejected() {
    let store = test_store();
    store.store(make_memory("old", "a")).unwrap();
    store.store(make_memory("new", "b")).unwrap();

    let err = store.rename_topic("old", "NEW", false).unwrap_err();
    assert!(matches!(err, IcmError::InvalidInput(ref m) if m.contains("already exists")));
    assert_eq!(store.count_by_topic("old").unwrap(), 1);
}

#[test]
fn rename_case_only_change_is_allowed() {
    let store = test_store();
    let id = store.store(make_memory("proj", "fact")).unwrap();

    let stats = store.rename_topic("proj", "Proj", false).unwrap();
    assert_eq!(stats.moved, 1);
    assert_eq!(store.get(&id).unwrap().unwrap().topic, "Proj");
}

#[test]
fn rename_rejection_leaves_no_open_transaction() {
    // The existence check now runs inside the transaction; a rejected
    // rename must roll back so the next write can start its own.
    let store = test_store();
    store.store(make_memory("old", "a")).unwrap();
    store.store(make_memory("new", "b")).unwrap();
    assert!(store.rename_topic("old", "new", false).is_err());
    store.rename_topic("old", "fresh", false).unwrap();
    assert_eq!(store.count_by_topic("fresh").unwrap(), 1);
}
