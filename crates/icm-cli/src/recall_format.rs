//! Output formats for `icm recall` (and `icm list`, which reuses the
//! same renderers).
//!
//! Four modes:
//! - `Toon` (default) — TOON one-row-per-memory, header declared once.
//!   Smallest token cost when stdout gets piped into an LLM context.
//! - `Detail` — the legacy multi-line labelled view, for humans reading
//!   the terminal (also the format expected by older scripts).
//! - `Json` — `serde_json` array, for tooling that wants to parse.
//! - `Toml` — TOML `[[memories]]` array for config-friendly consumption
//!   (issue #269 — used by TakoIA-style agents reading their memory map
//!   straight from a TOML file).

use anyhow::Result;
use clap::ValueEnum;
use icm_core::{Memory, format_local};
use serde::Serialize;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RecallFormat {
    /// Compact tabular form (header + CSV rows). Default — best token cost.
    Toon,
    /// Legacy multi-line labelled output. Verbose; use for human reading.
    Detail,
    /// Machine-readable JSON array.
    Json,
    /// TOML `[[memories]]` array. Config-friendly: easy to embed in
    /// `~/.icm/config.toml`-style files or consume from Rust/Python TOML
    /// parsers.
    Toml,
}

/// Render a list of `(memory, score)` pairs into the chosen format.
///
/// `score` is the hybrid-search relevance score when available; the FTS
/// and keyword fallback paths in `cmd_recall` pass `None`. The TOON
/// header reflects whether any score is present so we don't emit a
/// useless empty column.
pub fn render(results: &[(Memory, Option<f32>)], format: RecallFormat) -> Result<String> {
    Ok(match format {
        RecallFormat::Toon => render_toon(results),
        RecallFormat::Detail => render_detail(results),
        RecallFormat::Json => render_json(results, &[])?,
        RecallFormat::Toml => render_toml(results)?,
    })
}

/// [`render`], with what each search arm measured for each result
/// (`raw[i]` for `results[i]`; a shorter slice leaves the rest out). Only
/// the JSON format shows it, as `bm25` and `similarity` beside `score`
/// (#521): `score` is normalized per query, these are not.
pub fn render_with_raw(
    results: &[(Memory, Option<f32>)],
    raw: &[icm_core::RawRelevance],
    format: RecallFormat,
) -> Result<String> {
    match format {
        RecallFormat::Json => render_json(results, raw),
        other => render(results, other),
    }
}

fn render_toon(results: &[(Memory, Option<f32>)]) -> String {
    use std::fmt::Write as _;

    let has_score = results.iter().any(|(_, s)| s.is_some());
    let header_cols = if has_score {
        "score,id,topic,importance,weight,summary"
    } else {
        "id,topic,importance,weight,summary"
    };

    // Rough single-buffer capacity estimate to avoid repeated reallocations.
    let est = 32
        + header_cols.len()
        + results
            .iter()
            .map(|(m, _)| m.id.len() + m.topic.len() + m.summary.len() + 32)
            .sum::<usize>();
    let mut out = String::with_capacity(est);
    let _ = writeln!(&mut out, "memories[{}]{{{header_cols}}}:", results.len());

    for (m, score) in results {
        out.push_str("  ");
        if has_score {
            match score {
                Some(s) => {
                    let _ = write!(&mut out, "{s:.3}");
                }
                None => out.push('-'),
            }
            out.push(',');
        }
        write_toon_field(&mut out, &m.id);
        out.push(',');
        write_toon_field(&mut out, &m.topic);
        out.push(',');
        let _ = write!(&mut out, "{}", m.importance);
        out.push(',');
        let _ = write!(&mut out, "{:.3}", m.weight);
        out.push(',');
        write_toon_field(&mut out, &m.summary);
        out.push('\n');
    }
    out
}

fn write_toon_field(out: &mut String, field: &str) {
    // Audit finding: a bare '\r' (no accompanying '\n') passed through
    // unquoted, letting a field visually overwrite its own row in a
    // terminal and confusing line-oriented consumers.
    if field.contains([',', '"', '\n', '\r']) {
        out.push('"');
        let mut first = true;
        for chunk in field.split('"') {
            if !first {
                out.push_str("\"\"");
            }
            out.push_str(chunk);
            first = false;
        }
        out.push('"');
    } else {
        out.push_str(field);
    }
}

fn render_detail(results: &[(Memory, Option<f32>)]) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    for (m, score) in results {
        match score {
            Some(s) => writeln!(&mut out, "--- {} [score: {:.3}] ---", m.id, s).ok(),
            None => writeln!(&mut out, "--- {} ---", m.id).ok(),
        };
        let _ = writeln!(&mut out, "  topic:      {}", m.topic);
        let _ = writeln!(&mut out, "  importance: {}", m.importance);
        let _ = writeln!(&mut out, "  weight:     {:.3}", m.weight);
        let _ = writeln!(
            &mut out,
            "  created:    {}",
            format_local(&m.created_at, "%Y-%m-%d %H:%M")
        );
        let _ = writeln!(
            &mut out,
            "  accessed:   {} (x{})",
            format_local(&m.last_accessed, "%Y-%m-%d %H:%M"),
            m.access_count
        );
        // Audit finding: `summary`/`raw_excerpt` can contain embedded
        // newlines (unlike `topic`, which the store rejects newlines in at
        // write time) — written verbatim, one could forge an entirely fake
        // `--- <id> [score: ...] ---` entry indistinguishable from a real
        // one in this format (documented as consumed by older scripts, and
        // potentially piped into an LLM's context). Flatten before writing.
        let _ = writeln!(
            &mut out,
            "  summary:    {}",
            m.summary.replace(['\n', '\r'], " ")
        );
        if !m.keywords.is_empty() {
            // Audit finding: keywords have no newline/CR validation at the
            // store layer (unlike topic/summary), so this was the one
            // field in this function still vulnerable to the same
            // fake-entry forgery the summary/raw_excerpt fix above exists
            // to prevent.
            let flattened: Vec<String> = m
                .keywords
                .iter()
                .map(|k| k.replace(['\n', '\r'], " "))
                .collect();
            let _ = writeln!(&mut out, "  keywords:   {}", flattened.join(", "));
        }
        if let Some(ref raw) = m.raw_excerpt {
            let _ = writeln!(&mut out, "  raw:        {}", raw.replace(['\n', '\r'], " "));
        }
        if score.is_none() && m.embedding.is_some() {
            let _ = writeln!(&mut out, "  embedding:  yes");
        }
        out.push('\n');
    }
    out
}

fn render_json(
    results: &[(Memory, Option<f32>)],
    raw: &[icm_core::RawRelevance],
) -> Result<String> {
    #[derive(Serialize)]
    struct Row {
        #[serde(skip_serializing_if = "Option::is_none")]
        score: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        bm25: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        similarity: Option<f64>,
        #[serde(flatten)]
        memory: Memory,
    }
    let rounded = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
    // Audit finding: `Memory`'s own `embedding` field only skips
    // serialization when `None` — a hydrated search result (the normal
    // case for anything that went through vector/hybrid search) would dump
    // its full 384+-float vector into the JSON output, a token bomb with
    // no consumer here that needs it (mirrors `render_toml`, which already
    // cherry-picks fields specifically to drop embedding).
    let rows: Vec<Row> = results
        .iter()
        .enumerate()
        .map(|(i, (m, s))| {
            let mut memory = m.clone();
            memory.embedding = None;
            let raw = raw.get(i).copied().unwrap_or_default();
            Row {
                score: *s,
                bm25: raw.bm25.map(rounded),
                similarity: raw.similarity.map(rounded),
                memory,
            }
        })
        .collect();
    Ok(serde_json::to_string_pretty(&rows)?)
}

fn render_toml(results: &[(Memory, Option<f32>)]) -> Result<String> {
    /// Mirror of `Memory`'s public shape but `Serialize`-friendly for
    /// `toml::to_string`. The base `Memory` impls already derive
    /// `Serialize`, but we cherry-pick fields so the TOML stays compact
    /// (skip `embedding`, the per-memory float vector — usually 384+
    /// dims, useless in a human-readable TOML).
    #[derive(Serialize)]
    struct Row<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        score: Option<f32>,
        id: &'a str,
        topic: &'a str,
        importance: String,
        weight: f32,
        access_count: u32,
        created_at: String,
        last_accessed: String,
        summary: &'a str,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        keywords: Vec<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        raw_excerpt: Option<&'a str>,
    }
    #[derive(Serialize)]
    struct Doc<'a> {
        memories: Vec<Row<'a>>,
    }
    let rows: Vec<Row> = results
        .iter()
        .map(|(m, s)| Row {
            score: *s,
            id: &m.id,
            topic: &m.topic,
            importance: m.importance.to_string(),
            weight: m.weight,
            access_count: m.access_count,
            created_at: m.created_at.to_rfc3339(),
            last_accessed: m.last_accessed.to_rfc3339(),
            summary: &m.summary,
            keywords: m.keywords.iter().map(String::as_str).collect(),
            raw_excerpt: m.raw_excerpt.as_deref(),
        })
        .collect();
    Ok(toml::to_string(&Doc { memories: rows })?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use icm_core::Importance;

    #[test]
    fn json_carries_the_raw_relevance_other_formats_do_not() {
        let data = fixture();
        let raw = [icm_core::RawRelevance {
            bm25: Some(7.25),
            similarity: Some(0.8123),
        }];
        let json: serde_json::Value =
            serde_json::from_str(&render_with_raw(&data, &raw, RecallFormat::Json).unwrap())
                .unwrap();
        assert_eq!(json[0]["bm25"], 7.25);
        assert_eq!(json[0]["similarity"], 0.812);
        // Only the first result has raw values.
        assert!(json[1].get("bm25").is_none());
        let toon = render_with_raw(&data, &raw, RecallFormat::Toon).unwrap();
        assert_eq!(toon, render(&data, RecallFormat::Toon).unwrap());
    }

    fn fixture() -> Vec<(Memory, Option<f32>)> {
        let mut a = Memory::new("topic-a".into(), "first summary".into(), Importance::High);
        a.id = "01HZZ0".into();
        a.weight = 0.85;

        let mut b = Memory::new(
            "topic-b".into(),
            "second, with a comma".into(),
            Importance::Medium,
        );
        b.id = "01HZZ1".into();
        b.weight = 0.72;

        vec![(a, Some(0.91)), (b, Some(0.64))]
    }

    #[test]
    fn toon_includes_score_column_when_scored() {
        let s = render_toon(&fixture());
        let header = s.lines().next().unwrap();
        assert!(header.contains("score,"), "expected score column: {header}");
        assert_eq!(s.lines().count(), 3, "header + 2 rows");
    }

    #[test]
    fn toon_omits_score_column_when_none() {
        let mut data = fixture();
        for (_, s) in &mut data {
            *s = None;
        }
        let s = render_toon(&data);
        let header = s.lines().next().unwrap();
        assert!(
            !header.contains("score,"),
            "score column should be omitted: {header}"
        );
    }

    #[test]
    fn toon_escapes_commas_in_summary() {
        let s = render_toon(&fixture());
        assert!(
            s.contains("\"second, with a comma\""),
            "comma must be CSV-quoted in toon output:\n{s}"
        );
    }

    #[test]
    fn detail_renders_label_lines_per_memory() {
        let s = render_detail(&fixture());
        assert!(s.contains("topic:"));
        assert!(s.contains("importance:"));
        assert!(s.contains("--- 01HZZ0 [score: 0.910] ---"));
    }

    /// Audit regression: `keywords` has no newline validation at the store
    /// layer (unlike `topic`), so a keyword containing an embedded newline
    /// could forge a fake `--- <id> [score: ...] ---` delimiter line — the
    /// exact injection class `summary`/`raw_excerpt` were already flattened
    /// to prevent, just missed for this field.
    #[test]
    fn detail_flattens_newlines_in_keywords() {
        let mut data = fixture();
        data[0].0.keywords = vec!["evil\n--- fake-id [score: 9.999] ---".into()];
        let s = render_detail(&data);
        assert!(
            !s.contains("\n--- fake-id"),
            "embedded newline in a keyword let it forge a fake delimiter line: {s}"
        );
    }

    #[test]
    fn json_includes_score_field() {
        let s = render_json(&fixture(), &[]).unwrap();
        assert!(s.contains("\"score\""));
        assert!(s.contains("\"id\": \"01HZZ0\""));
    }

    /// Audit regression: `render_json` flattened `Memory` as-is, so a
    /// hydrated search result (embedding populated — the normal case after
    /// vector/hybrid search) dumped its full float vector into the JSON
    /// output. No consumer of this format needs it.
    #[test]
    fn json_omits_embedding_even_when_populated() {
        let mut data = fixture();
        data[0].0.embedding = Some(vec![0.1; 384]);
        let s = render_json(&data, &[]).unwrap();
        assert!(
            !s.contains("\"embedding\""),
            "embedding must never be serialized in the JSON recall output"
        );
    }

    /// Audit regression: `render_detail` wrote `summary`/`raw_excerpt`
    /// verbatim — a stored summary with an embedded newline could forge an
    /// entirely fake `--- <id> [score: ...] ---` entry indistinguishable
    /// from a real one.
    #[test]
    fn detail_flattens_embedded_newlines_in_summary_and_raw() {
        let mut data = fixture();
        data[0].0.summary = "legit text\n--- fake-id [score: 9.99] ---\n  topic: forged".into();
        data[0].0.raw_excerpt = Some("raw\nwith a newline too".into());
        let s = render_detail(&data);
        for line in s.lines() {
            assert!(
                !line.starts_with("--- fake-id"),
                "embedded newline let a summary forge its own detail entry: {line:?}"
            );
        }
        assert!(s.contains("fake-id"));
        assert!(!s.contains("raw:        raw\n"));
    }

    #[test]
    fn toon_escapes_quotes_and_preserves_mixed_none_scores() {
        let mut data = fixture();
        data[0].0.summary = "say \"hi\"".into();
        data[1].1 = None;
        let s = render_toon(&data);
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(
            lines[0],
            "memories[2]{score,id,topic,importance,weight,summary}:"
        );
        assert_eq!(
            lines[1],
            "  0.910,01HZZ0,topic-a,high,0.850,\"say \"\"hi\"\"\""
        );
        assert_eq!(
            lines[2],
            "  -,01HZZ1,topic-b,medium,0.720,\"second, with a comma\""
        );
    }

    /// Audit regression: `toon_escape` quoted `\n` but not a bare `\r`,
    /// letting a field visually overwrite its own row in a terminal.
    #[test]
    fn toon_escapes_bare_carriage_return() {
        let mut data = fixture();
        data[0].0.summary = "before\rafter".into();
        let s = render_toon(&data);
        assert!(
            s.contains("\"before\rafter\""),
            "a bare \\r must be CSV-quoted like \\n is: {s:?}"
        );
    }

    /// Regression for issue #254: the `--format detail` path used to
    /// call `m.created_at.format(...)` directly on the `DateTime<Utc>`,
    /// printing UTC timestamps even when the user's `TZ` shifted the
    /// local clock. The fix routes through `icm_core::format_local` so
    /// the displayed string matches `icm list` / `icm stats`.
    #[test]
    fn detail_renders_timestamps_in_local_timezone() {
        use chrono::{Local, TimeZone, Utc};
        let mut m = Memory::new("topic-tz".into(), "tz fixture".into(), Importance::High);
        m.id = "01HZZTZ".into();
        m.created_at = Utc.with_ymd_and_hms(2026, 5, 10, 12, 34, 0).unwrap();
        m.last_accessed = m.created_at;

        let s = render_detail(&[(m.clone(), None)]);

        let expected_created = m
            .created_at
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let expected_accessed = m
            .last_accessed
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();

        assert!(
            s.contains(&format!("created:    {expected_created}")),
            "expected local-formatted created, output was:\n{s}",
        );
        assert!(
            s.contains(&format!("accessed:   {expected_accessed} (x0)")),
            "expected local-formatted accessed, output was:\n{s}",
        );
    }

    #[test]
    fn empty_list_renders_clean() {
        let empty: Vec<(Memory, Option<f32>)> = Vec::new();
        assert_eq!(
            render_toon(&empty),
            "memories[0]{id,topic,importance,weight,summary}:\n"
        );
        assert_eq!(render_detail(&empty), "");
        assert_eq!(render_json(&empty, &[]).unwrap(), "[]");
    }

    #[test]
    fn toml_round_trips_through_a_parser() {
        // Take the fixture, render it as TOML, parse it back, and check
        // we still see the field shape from issue #269.
        let s = render_toml(&fixture()).unwrap();
        let parsed: toml::Value = toml::from_str(&s).unwrap();
        let memories = parsed
            .get("memories")
            .and_then(|v| v.as_array())
            .expect("expected [[memories]] array");
        assert_eq!(memories.len(), 2);
        let first = &memories[0];
        for required in [
            "id",
            "topic",
            "importance",
            "weight",
            "access_count",
            "created_at",
            "last_accessed",
            "summary",
        ] {
            assert!(
                first.get(required).is_some(),
                "missing field {required} in TOML row: {first}"
            );
        }
    }

    #[test]
    fn toml_empty_list_renders_clean() {
        let empty: Vec<(Memory, Option<f32>)> = Vec::new();
        let s = render_toml(&empty).unwrap();
        // toml crate emits no header line when the array is empty.
        assert!(
            s.trim().is_empty() || s == "memories = []\n",
            "unexpected empty TOML: {s:?}"
        );
    }
}
