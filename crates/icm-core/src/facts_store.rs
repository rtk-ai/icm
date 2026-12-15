//! Storage trait for the structured-facts layer.

use crate::error::IcmResult;
use crate::facts::{Fact, FactsStats};

/// Read/write API for the `facts` table.
///
/// Implementations enforce one **active** row per `(entity, key)` slot:
/// [`set_fact`] either inserts a new row or supersedes any existing
/// active one. [`get_fact`] returns the active row only;
/// [`history`] returns the full chain of supersessions for an audit
/// trail.
pub trait FactsStore {
    /// Insert or supersede: if an active row exists for the same
    /// `(entity, key)` and its `value` differs, mark it superseded
    /// now and insert a new active row carrying the new value.
    /// If `value` is unchanged, the call is a no-op (returns the
    /// existing row's id). Returns the active row's id after the
    /// operation.
    fn set_fact(&self, entity: &str, key: &str, value: &str, source: &str) -> IcmResult<String>;

    /// Return the active fact for `(entity, key)`, or `None` if no
    /// row matches or the most-recent row was forgotten.
    fn get_fact(&self, entity: &str, key: &str) -> IcmResult<Option<Fact>>;

    /// List **active** facts for an entity, optionally filtered to
    /// keys with the given prefix. Keys are returned alphabetically
    /// so output is stable across runs.
    fn list_facts(&self, entity: &str, key_prefix: Option<&str>) -> IcmResult<Vec<Fact>>;

    /// List the full supersession history for `(entity, key)`,
    /// newest first. Useful for "when did the value change?"
    /// audits.
    fn history(&self, entity: &str, key: &str) -> IcmResult<Vec<Fact>>;

    /// Hard-delete every row (active + history) for `(entity, key)`.
    fn forget_fact(&self, entity: &str, key: &str) -> IcmResult<usize>;

    /// Aggregate stats for the `icm facts stats` command.
    fn facts_stats(&self) -> IcmResult<FactsStats>;
}

/// Most facts [`concept_facts`] returns for one concept, all entities
/// together. `list_facts` has no LIMIT of its own, so the cap is applied
/// here and keeps `memoir inspect` output bounded.
pub const MAX_CONCEPT_FACTS: usize = 50;

/// Active facts of every entity a concept stands for (see
/// [`crate::Concept::fact_entities`]), grouped in that order, keys sorted,
/// at most [`MAX_CONCEPT_FACTS`].
pub fn concept_facts<S: FactsStore + ?Sized>(
    store: &S,
    concept: &crate::Concept,
) -> IcmResult<Vec<Fact>> {
    let mut out = Vec::new();
    for entity in concept.fact_entities() {
        if out.len() >= MAX_CONCEPT_FACTS {
            break;
        }
        out.extend(store.list_facts(&entity, None)?);
    }
    out.truncate(MAX_CONCEPT_FACTS);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory stub: every entity has `n` facts.
    struct ManyFacts(usize);

    impl FactsStore for ManyFacts {
        fn set_fact(&self, _: &str, _: &str, _: &str, _: &str) -> IcmResult<String> {
            Ok(String::new())
        }
        fn get_fact(&self, _: &str, _: &str) -> IcmResult<Option<Fact>> {
            Ok(None)
        }
        fn list_facts(&self, entity: &str, _: Option<&str>) -> IcmResult<Vec<Fact>> {
            Ok((0..self.0)
                .map(|i| Fact {
                    id: format!("{entity}-{i}"),
                    entity: entity.to_string(),
                    key: format!("k{i}"),
                    value: "v".into(),
                    source: "test".into(),
                    created_at: chrono::Utc::now(),
                    superseded_at: None,
                })
                .collect())
        }
        fn history(&self, _: &str, _: &str) -> IcmResult<Vec<Fact>> {
            Ok(vec![])
        }
        fn forget_fact(&self, _: &str, _: &str) -> IcmResult<usize> {
            Ok(0)
        }
        fn facts_stats(&self) -> IcmResult<FactsStats> {
            Err(crate::IcmError::Unsupported("stub".into()))
        }
    }

    #[test]
    fn concept_facts_are_capped() {
        let mut c = crate::Concept::new("m".into(), "api".into(), "d".into());
        c.labels.push(crate::Label::new("entity", "service:api"));
        let facts = concept_facts(&ManyFacts(40), &c).unwrap();
        assert_eq!(facts.len(), MAX_CONCEPT_FACTS);
        assert_eq!(facts[0].entity, "service:api");
        assert_eq!(concept_facts(&ManyFacts(3), &c).unwrap().len(), 6);
    }
}
