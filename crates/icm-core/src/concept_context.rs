//! Graph context for a recall: the memoir concepts a query is about, with
//! their direct relations.
//!
//! A recall returns memories, which are flat text. When the same knowledge
//! also lives in a memoir, the concept carries what the memories do not:
//! typed relations to other concepts (`api --depends_on--> redis`,
//! `outage --caused_by--> deploy-v42`). Appending them lets the agent follow
//! the structure instead of reconstructing it from prose.

use std::collections::HashMap;

use crate::error::IcmResult;
use crate::memoir::{Concept, ConceptLink};
use crate::memoir_store::MemoirStore;

/// How many relations are shown per concept, outgoing and incoming together.
/// No ranking or filtering: the first ones the store returns, outgoing
/// before incoming.
pub const MAX_LINKS_PER_CONCEPT: usize = 8;

/// Most characters of a concept definition shown (flattened to one line).
pub const MAX_DEFINITION_CHARS: usize = 300;

/// Most characters of the whole rendered section, header included. Items
/// past the cap are dropped and a truncation marker is appended.
pub const MAX_CONTEXT_CHARS: usize = 2_000;

/// One concept with its direct relations, ready to render.
#[derive(Debug, Clone)]
pub struct ConceptContext {
    pub memoir: String,
    pub concept: Concept,
    /// `(source name, relation, target name)` of the first links found,
    /// outgoing first.
    pub links: Vec<(String, String, String)>,
}

/// Up to `limit` concepts relevant to `query`, each with its first
/// [`MAX_LINKS_PER_CONCEPT`] relations (outgoing, then incoming).
pub fn concept_context<S: MemoirStore + ?Sized>(
    store: &S,
    query: &str,
    limit: usize,
) -> IcmResult<Vec<ConceptContext>> {
    let concepts = store.rank_concepts(query, limit)?;
    let mut memoir_names: HashMap<String, String> = HashMap::new();
    let mut concept_names: HashMap<String, String> = HashMap::new();
    let mut out = Vec::with_capacity(concepts.len());

    for concept in concepts {
        let memoir = match memoir_names.get(&concept.memoir_id) {
            Some(n) => n.clone(),
            None => {
                let n = store
                    .get_memoir(&concept.memoir_id)?
                    .map(|m| m.name)
                    .unwrap_or_else(|| "?".to_string());
                memoir_names.insert(concept.memoir_id.clone(), n.clone());
                n
            }
        };
        concept_names.insert(concept.id.clone(), concept.name.clone());

        let mut raw: Vec<ConceptLink> = store.get_links_from(&concept.id)?;
        raw.extend(store.get_links_to(&concept.id)?);
        raw.truncate(MAX_LINKS_PER_CONCEPT);

        let mut links = Vec::with_capacity(raw.len());
        for l in raw {
            let src = name_of(store, &mut concept_names, &l.source_id)?;
            let tgt = name_of(store, &mut concept_names, &l.target_id)?;
            links.push((src, l.relation.to_string(), tgt));
        }
        out.push(ConceptContext {
            memoir,
            concept,
            links,
        });
    }
    Ok(out)
}

fn name_of<S: MemoirStore + ?Sized>(
    store: &S,
    cache: &mut HashMap<String, String>,
    id: &str,
) -> IcmResult<String> {
    if let Some(n) = cache.get(id) {
        return Ok(n.clone());
    }
    let n = store
        .get_concept(id)?
        .map(|c| c.name)
        .unwrap_or_else(|| "?".to_string());
    cache.insert(id.to_string(), n.clone());
    Ok(n)
}

/// Plain-text rendering, appended after the memories of a recall. Empty
/// string when there is nothing to show. Each definition is capped at
/// [`MAX_DEFINITION_CHARS`] and the whole section at [`MAX_CONTEXT_CHARS`],
/// so a memoir with long definitions cannot blow up the recall output.
pub fn format_concept_context(items: &[ConceptContext]) -> String {
    if items.is_empty() {
        return String::new();
    }
    const TRUNCATED: &str = "- ... (more concepts truncated)\n";
    let mut out = String::from("\nRelated concepts (memoirs):\n");
    // Room for the marker is always reserved, so the total never exceeds
    // the cap, marker included.
    let marker_len = TRUNCATED.chars().count();
    let mut used = out.chars().count();
    for (shown, item) in items.iter().enumerate() {
        let labels = item.concept.format_labels();
        let labels = if labels.is_empty() {
            String::new()
        } else {
            format!(" ({labels})")
        };
        let mut block = format!(
            "- [{}] {}{}: {}\n",
            item.memoir,
            item.concept.name,
            labels,
            truncate_chars(&one_line(&item.concept.definition), MAX_DEFINITION_CHARS)
        );
        for (src, rel, tgt) in &item.links {
            block.push_str(&format!("    {src} --{rel}--> {tgt}\n"));
        }
        let len = block.chars().count();
        if used + len + marker_len > MAX_CONTEXT_CHARS {
            // Keep a cut first item rather than a header with nothing under it.
            if shown == 0 {
                let room = MAX_CONTEXT_CHARS.saturating_sub(used + marker_len + 1);
                let cut: String = block.chars().take(room).collect();
                out.push_str(cut.trim_end());
                out.push('\n');
            }
            out.push_str(TRUNCATED);
            break;
        }
        out.push_str(&block);
        used += len;
    }
    out
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `max` chars of `s` (char-boundary safe), with `...` appended
/// when something was cut.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max).collect();
    t.push_str("...");
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memoir::Label;

    #[test]
    fn formatting_lists_concepts_and_links() {
        let mut c = Concept::new("m".into(), "api".into(), "Public\nHTTP API".into());
        c.labels.push(Label::new("type", "service"));
        let items = vec![ConceptContext {
            memoir: "ops".into(),
            concept: c,
            links: vec![("api".into(), "depends_on".into(), "redis".into())],
        }];
        let text = format_concept_context(&items);
        assert!(
            text.contains("- [ops] api (type:service): Public HTTP API"),
            "{text}"
        );
        assert!(text.contains("    api --depends_on--> redis"), "{text}");
        assert_eq!(format_concept_context(&[]), "");
    }

    fn item(name: &str, definition: String) -> ConceptContext {
        ConceptContext {
            memoir: "ops".into(),
            concept: Concept::new("m".into(), name.into(), definition),
            links: vec![],
        }
    }

    #[test]
    fn long_definition_is_capped_on_a_char_boundary() {
        // Multi-byte chars: a byte-based cut would panic or split a char.
        let text = format_concept_context(&[item("api", "é".repeat(5_000))]);
        assert!(text.contains(&format!("{}...", "é".repeat(MAX_DEFINITION_CHARS))));
        assert!(!text.contains(&"é".repeat(MAX_DEFINITION_CHARS + 1)));
    }

    #[test]
    fn whole_section_is_capped() {
        let items: Vec<_> = (0..50)
            .map(|i| item(&format!("c{i}"), "x".repeat(1_000)))
            .collect();
        let text = format_concept_context(&items);
        assert!(text.chars().count() <= MAX_CONTEXT_CHARS, "{}", text.len());
        assert!(text.contains("- [ops] c0:"), "{text}");
        assert!(text.ends_with("(more concepts truncated)\n"), "{text}");

        // A single oversized item is cut, not dropped.
        let huge = item(&"n".repeat(5_000), "short".into());
        let text = format_concept_context(&[huge]);
        assert!(text.chars().count() <= MAX_CONTEXT_CHARS);
        assert!(text.contains("- [ops] nnn"), "{text}");
    }
}
