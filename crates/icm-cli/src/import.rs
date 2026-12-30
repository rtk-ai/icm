//! Import conversations from external sources into ICM.
//!
//! Supported formats:
//! - Claude.ai JSON export
//! - ChatGPT conversations.json
//! - Claude Code JSONL sessions
//! - Slack JSON export
//! - Plain text files
//!
//! Zero dependencies beyond serde_json (already in icm-cli).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};

use icm_core::{Memory, MemorySource, MemoryStore};
use icm_store::Store;

use crate::extract;
use crate::extract_semantic::SemanticScorer;

// ── Data structures ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Exchange {
    pub role: Role,
    pub content: String,
    #[allow(dead_code)]
    pub timestamp: Option<DateTime<Utc>>,
}

/// One conversation: its exchanges and the id its memories are attributed to.
type Conversation = (Vec<Exchange>, String);

#[derive(Debug, Clone, PartialEq)]
pub enum Role {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImportFormat {
    ClaudeAi,
    ChatGpt,
    ClaudeCode,
    Slack,
    Text,
}

// ── Format detection ─────────────────────────────────────────────────────

/// Detect format from file extension and content peek.
pub fn detect_format(path: &Path) -> Result<ImportFormat> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    match ext.as_str() {
        "jsonl" => return Ok(ImportFormat::ClaudeCode),
        "txt" | "md" => return Ok(ImportFormat::Text),
        "json" => {}
        _ => return Ok(ImportFormat::Text),
    }

    // Peek JSON content to discriminate formats
    let content =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let peek = crate::truncate_at_char_boundary(&content, 4096);

    if peek.contains("chat_messages") || (peek.contains("\"uuid\"") && peek.contains("\"sender\""))
    {
        Ok(ImportFormat::ClaudeAi)
    } else if peek.contains("\"mapping\"") && peek.contains("\"conversation_id\"") {
        Ok(ImportFormat::ChatGpt)
    } else if peek.contains("\"messages\"")
        && (peek.contains("\"subtype\"") || peek.contains("\"client_msg_id\""))
    {
        Ok(ImportFormat::Slack)
    } else {
        Ok(ImportFormat::Text)
    }
}

// ── Parsers ──────────────────────────────────────────────────────────────

/// Parse Claude.ai JSON export.
/// Format: {"uuid":"...", "chat_messages":[{"sender":"human"|"assistant","text":"..."}]}
/// Or array of such objects. Returns one entry per conversation.
pub fn parse_claude_ai(content: &str) -> Result<Vec<Conversation>> {
    let val: serde_json::Value = serde_json::from_str(content).context("invalid Claude.ai JSON")?;

    // Could be a single conversation or an array
    let conversations = if val.is_array() {
        val.as_array().unwrap().clone()
    } else {
        vec![val]
    };

    let mut parsed = Vec::new();

    for convo in &conversations {
        let mut exchanges = Vec::new();
        let thread_id = convo
            .get("uuid")
            .and_then(|v| v.as_str())
            .unwrap_or("claude-ai")
            .to_string();

        let messages = convo
            .get("chat_messages")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        for msg in &messages {
            let sender = msg.get("sender").and_then(|v| v.as_str()).unwrap_or("");
            let text = msg.get("text").and_then(|v| v.as_str()).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let role = match sender {
                "human" => Role::User,
                "assistant" => Role::Assistant,
                _ => Role::System,
            };
            exchanges.push(Exchange {
                role,
                content: text.to_string(),
                timestamp: None,
            });
        }

        parsed.push((exchanges, thread_id));
    }

    Ok(parsed)
}

/// Parse ChatGPT conversations.json export.
/// Format: {"conversation_id":"...", "mapping":{"node_id":{"message":{"author":{"role":"..."},"content":{"parts":["..."]}}}}}
/// Or array of such objects. Returns one entry per conversation.
pub fn parse_chatgpt(content: &str) -> Result<Vec<Conversation>> {
    let val: serde_json::Value = serde_json::from_str(content).context("invalid ChatGPT JSON")?;

    // Could be array of conversations or single
    let conversations = if val.is_array() {
        val.as_array().unwrap().clone()
    } else {
        vec![val]
    };

    let mut parsed = Vec::new();

    for convo in &conversations {
        let mut exchanges = Vec::new();
        let thread_id = convo
            .get("conversation_id")
            .and_then(|v| v.as_str())
            .unwrap_or("chatgpt")
            .to_string();

        let mapping = match convo.get("mapping").and_then(|v| v.as_object()) {
            Some(m) => m,
            None => continue,
        };

        // Collect nodes with create_time for sorting
        let mut nodes: Vec<(f64, &serde_json::Value)> = mapping
            .values()
            .filter_map(|node| {
                let msg = node.get("message")?;
                let ct = msg
                    .get("create_time")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                Some((ct, msg))
            })
            .collect();
        // Guard against NaN create_time (would otherwise panic the import).
        nodes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        for (_, msg) in &nodes {
            let role_str = msg
                .pointer("/author/role")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let parts = msg
                .pointer("/content/parts")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let text: String = parts
                .iter()
                .filter_map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if text.is_empty() {
                continue;
            }
            let role = match role_str {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => Role::System,
            };
            exchanges.push(Exchange {
                role,
                content: text,
                timestamp: None,
            });
        }

        parsed.push((exchanges, thread_id));
    }

    Ok(parsed)
}

/// Parse Claude Code JSONL session.
/// Each line: {"type":"user"|"assistant"|"result","message":{"role":"...","content":[{"type":"text","text":"..."}]}}
pub fn parse_claude_code(content: &str) -> Result<(Vec<Exchange>, String)> {
    let mut exchanges = Vec::new();

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let entry: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let msg_type = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let role = match msg_type {
            "user" | "human" => Role::User,
            "assistant" => Role::Assistant,
            _ => continue,
        };

        let msg_content = entry.pointer("/message/content");
        let text = match msg_content {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(arr)) => arr
                .iter()
                .filter_map(|item| {
                    if item.get("type").and_then(|v| v.as_str()) == Some("text") {
                        item.get("text").and_then(|v| v.as_str()).map(String::from)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };

        if !text.is_empty() {
            exchanges.push(Exchange {
                role,
                content: text,
                timestamp: None,
            });
        }
    }

    // Thread ID from first line's session_id or fallback
    let thread_id = content
        .lines()
        .next()
        .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .and_then(|v| {
            v.get("session_id")
                .and_then(|s| s.as_str())
                .map(String::from)
        })
        .unwrap_or_else(|| "claude-code".to_string());

    Ok((exchanges, thread_id))
}

/// Parse Slack JSON export.
/// Format: [{"user":"U123","text":"...","ts":"1234567.890"}] or {"messages":[...]}
pub fn parse_slack(content: &str) -> Result<(Vec<Exchange>, String)> {
    let val: serde_json::Value = serde_json::from_str(content).context("invalid Slack JSON")?;

    let messages = if val.is_array() {
        val.as_array().unwrap().clone()
    } else if let Some(msgs) = val.get("messages").and_then(|v| v.as_array()) {
        msgs.clone()
    } else {
        bail!("no messages found in Slack export");
    };

    let mut exchanges = Vec::new();
    let thread_id = "slack".to_string();

    for msg in &messages {
        let text = msg.get("text").and_then(|v| v.as_str()).unwrap_or("");
        if text.is_empty() {
            continue;
        }
        let subtype = msg.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
        // Skip join/leave/bot messages
        if !subtype.is_empty() {
            continue;
        }
        exchanges.push(Exchange {
            role: Role::User, // Slack messages are all "user" from ICM perspective
            content: text.to_string(),
            timestamp: None,
        });
    }

    Ok((exchanges, thread_id))
}

/// Parse plain text file as a single user exchange.
pub fn parse_text(content: &str, path: &Path) -> Result<(Vec<Exchange>, String)> {
    let thread_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("text")
        .to_string();

    // Check if text has > markers (transcript format)
    let lines: Vec<&str> = content.lines().collect();
    let quote_count = lines
        .iter()
        .filter(|l| l.trim_start().starts_with('>'))
        .count();

    if quote_count >= 3 {
        // Parse as transcript: > lines are user, rest is assistant
        let mut exchanges = Vec::new();
        let mut current_role = Role::Assistant;
        let mut current_text = String::new();

        for line in &lines {
            let trimmed = line.trim();
            if trimmed.starts_with('>') {
                if !current_text.is_empty() {
                    exchanges.push(Exchange {
                        role: current_role.clone(),
                        content: current_text.trim().to_string(),
                        timestamp: None,
                    });
                    current_text.clear();
                }
                current_role = Role::User;
                current_text.push_str(trimmed.trim_start_matches('>').trim());
                current_text.push('\n');
            } else {
                if current_role == Role::User && !current_text.is_empty() {
                    exchanges.push(Exchange {
                        role: Role::User,
                        content: current_text.trim().to_string(),
                        timestamp: None,
                    });
                    current_text.clear();
                    current_role = Role::Assistant;
                }
                current_text.push_str(trimmed);
                current_text.push('\n');
            }
        }
        if !current_text.is_empty() {
            exchanges.push(Exchange {
                role: current_role,
                content: current_text.trim().to_string(),
                timestamp: None,
            });
        }
        return Ok((exchanges, thread_id));
    }

    // Default: entire file as single user message
    Ok((
        vec![Exchange {
            role: Role::User,
            content: content.to_string(),
            timestamp: None,
        }],
        thread_id,
    ))
}

// ── File collection ──────────────────────────────────────────────────────

const IMPORT_EXTENSIONS: &[&str] = &["json", "jsonl", "txt", "md"];

fn collect_importable_files(path: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let canonical_root = path
        .canonicalize()
        .with_context(|| format!("resolving {}", path.display()))?;
    collect_recursive(path, &canonical_root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_recursive(dir: &Path, canonical_root: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        // Audit finding: symlink-following with no containment check let a
        // directory tree containing a symlink to elsewhere on disk get
        // silently walked and its files imported as memories, outside the
        // tree the user pointed at. Canonicalize and require containment
        // within the originally-requested root (same pattern as
        // learn.rs::expand_workspace_glob, round 3 #369) - this also
        // naturally handles symlink loops, since a loop's canonicalized
        // target is unreachable (the OS's own ELOOP limit surfaces as an
        // Err here, which we skip rather than recursing into).
        let Ok(canonical) = path.canonicalize() else {
            continue;
        };
        if !canonical.starts_with(canonical_root) {
            continue;
        }
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.') || name == "node_modules" || name == "__pycache__" {
                continue;
            }
            collect_recursive(&path, canonical_root, files)?;
        } else {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if IMPORT_EXTENSIONS.contains(&ext) {
                files.push(path);
            }
        }
    }
    Ok(())
}

// ── Exchange → text ──────────────────────────────────────────────────────

fn exchanges_to_text(exchanges: &[Exchange]) -> String {
    let mut text = String::new();
    for ex in exchanges {
        if ex.role == Role::System {
            continue;
        }
        let label = match ex.role {
            Role::User => "[user]",
            Role::Assistant => "[assistant]",
            Role::System => continue,
        };
        text.push_str(label);
        text.push_str(": ");
        text.push_str(&ex.content);
        text.push('\n');
    }
    text
}

// ── Main import command ──────────────────────────────────────────────────

/// Extract the facts of one conversation and store them, or print them on a
/// dry run. Returns the number of facts.
fn import_conversation(
    store: &Store,
    exchanges: &[Exchange],
    thread_id: &str,
    project: &str,
    dry_run: bool,
    semantic: Option<(&dyn icm_core::Embedder, &SemanticScorer)>,
) -> Result<usize> {
    let text = exchanges_to_text(exchanges);
    let facts = extract::extract_and_classify_with_embedder(&text, project, semantic);
    let fact_count = facts.len();

    for (topic, content, importance, extra_kw) in facts {
        if dry_run {
            let kind_tags: Vec<&str> = extra_kw
                .iter()
                .filter(|k: &&String| k.starts_with("kind:"))
                .map(|s: &String| s.as_str())
                .collect();
            let entity_tags: Vec<&str> = extra_kw
                .iter()
                .filter(|k: &&String| k.starts_with("entity:"))
                .map(|s: &String| s.as_str())
                .collect();
            println!(
                "  [{importance}] ({topic}) {content}{}{}",
                if kind_tags.is_empty() {
                    String::new()
                } else {
                    format!(" {}", kind_tags.join(" "))
                },
                if entity_tags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", entity_tags.join(", "))
                },
            );
        } else {
            let mut mem = Memory::new(topic, content, importance);
            mem.source = MemorySource::Conversation {
                thread_id: thread_id.to_string(),
            };
            mem.keywords = extra_kw;
            let raw = crate::truncate_at_char_boundary(&text, 500);
            mem.raw_excerpt = Some(raw.to_string());
            store.store(mem)?;
        }
    }

    Ok(fact_count)
}

pub fn cmd_import(
    store: &Store,
    path: PathBuf,
    format: Option<ImportFormat>,
    project: String,
    dry_run: bool,
    embedder: Option<&dyn icm_core::Embedder>,
) -> Result<()> {
    let files = if path.is_dir() {
        collect_importable_files(&path)?
    } else {
        vec![path]
    };

    if files.is_empty() {
        println!("No importable files found.");
        return Ok(());
    }

    // Built once for the whole import: every build embeds all the anchors.
    let scorer = embedder.and_then(|emb| SemanticScorer::new(emb).ok());
    let semantic = embedder.zip(scorer.as_ref());

    let mut total_facts = 0;
    let mut total_files = 0;

    for file in &files {
        let fmt = match format {
            Some(f) => f,
            None => detect_format(file)?,
        };

        let content =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;

        if content.trim().is_empty() {
            continue;
        }

        let conversations = match fmt {
            ImportFormat::ClaudeAi => parse_claude_ai(&content)?,
            ImportFormat::ChatGpt => parse_chatgpt(&content)?,
            ImportFormat::ClaudeCode => vec![parse_claude_code(&content)?],
            ImportFormat::Slack => vec![parse_slack(&content)?],
            ImportFormat::Text => vec![parse_text(&content, file)?],
        };

        // One export file can hold every conversation of an account. Extract
        // from each on its own, so `max_facts`, the source and the excerpt
        // belong to that conversation, as when each has its own file.
        let mut fact_count = 0;
        for (exchanges, thread_id) in &conversations {
            fact_count +=
                import_conversation(store, exchanges, thread_id, &project, dry_run, semantic)?;
        }

        if fact_count == 0 {
            continue;
        }

        let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("?");
        total_facts += fact_count;
        total_files += 1;

        if dry_run {
            println!("  -- {file_name}: {fact_count} facts (format: {fmt:?})\n");
        }
    }

    if dry_run {
        println!("Would import {total_facts} facts from {total_files} files (dry run).");
    } else {
        println!("Imported {total_facts} facts from {total_files} files.");
    }

    Ok(())
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_format_jsonl() {
        let path = Path::new("session.jsonl");
        assert_eq!(detect_format(path).unwrap(), ImportFormat::ClaudeCode);
    }

    #[test]
    fn test_detect_format_txt() {
        let path = Path::new("notes.txt");
        assert_eq!(detect_format(path).unwrap(), ImportFormat::Text);
    }

    #[test]
    fn test_detect_format_md() {
        let path = Path::new("README.md");
        assert_eq!(detect_format(path).unwrap(), ImportFormat::Text);
    }

    #[test]
    fn test_parse_claude_ai_json() {
        let sample = r#"{"uuid":"abc-123","chat_messages":[
            {"sender":"human","text":"Hello, how are you?"},
            {"sender":"assistant","text":"I am doing well, thank you!"}
        ]}"#;
        let conversations = parse_claude_ai(sample).unwrap();
        assert_eq!(conversations.len(), 1);
        let (exchanges, thread_id) = &conversations[0];
        assert_eq!(exchanges.len(), 2);
        assert_eq!(thread_id, "abc-123");
        assert_eq!(exchanges[0].role, Role::User);
        assert_eq!(exchanges[1].role, Role::Assistant);
        assert!(exchanges[0].content.contains("Hello"));
    }

    #[test]
    fn test_parse_chatgpt_json() {
        let sample = r#"{
            "conversation_id": "conv-456",
            "mapping": {
                "n1": {"message": {"author": {"role": "user"}, "content": {"parts": ["We decided to use Rust"]}, "create_time": 1.0}},
                "n2": {"message": {"author": {"role": "assistant"}, "content": {"parts": ["Good choice!"]}, "create_time": 2.0}}
            }
        }"#;
        let conversations = parse_chatgpt(sample).unwrap();
        assert_eq!(conversations.len(), 1);
        let (exchanges, thread_id) = &conversations[0];
        assert_eq!(exchanges.len(), 2);
        assert_eq!(thread_id, "conv-456");
        assert_eq!(exchanges[0].role, Role::User);
        assert!(exchanges[0].content.contains("Rust"));
    }

    #[test]
    fn test_parse_claude_code_jsonl() {
        let sample = concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Fix the bug in auth module"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"I fixed the authentication error in middleware.rs"}]}}"#
        );
        let (exchanges, _) = parse_claude_code(sample).unwrap();
        assert_eq!(exchanges.len(), 2);
        assert_eq!(exchanges[0].role, Role::User);
        assert!(exchanges[0].content.contains("bug"));
        assert_eq!(exchanges[1].role, Role::Assistant);
    }

    #[test]
    fn test_parse_slack_json() {
        let sample = r#"[
            {"user":"U001","text":"We should switch to GraphQL","ts":"1234.0"},
            {"user":"U002","text":"I agree, REST is getting complex","ts":"1235.0"},
            {"subtype":"channel_join","text":"joined the channel","ts":"1236.0"}
        ]"#;
        let (exchanges, _) = parse_slack(sample).unwrap();
        assert_eq!(exchanges.len(), 2); // channel_join skipped
        assert!(exchanges[0].content.contains("GraphQL"));
    }

    #[test]
    fn test_parse_text_plain() {
        let (exchanges, thread_id) =
            parse_text("Just some project notes", Path::new("notes.txt")).unwrap();
        assert_eq!(exchanges.len(), 1);
        assert_eq!(exchanges[0].role, Role::User);
        assert_eq!(thread_id, "notes");
    }

    #[test]
    fn test_parse_text_transcript() {
        let content = "> What is the status of the deploy?\nDeploy is running.\n> Any errors?\nNo errors found.\n> Great, ship it.\nDone.";
        let (exchanges, _) = parse_text(content, Path::new("chat.txt")).unwrap();
        assert!(exchanges.len() >= 3); // At least 3 user turns
        assert!(exchanges.iter().any(|e| e.role == Role::User));
    }

    #[test]
    fn test_exchanges_to_text() {
        let exchanges = vec![
            Exchange {
                role: Role::User,
                content: "Hello".into(),
                timestamp: None,
            },
            Exchange {
                role: Role::Assistant,
                content: "Hi there".into(),
                timestamp: None,
            },
        ];
        let text = exchanges_to_text(&exchanges);
        assert!(text.contains("[user]: Hello"));
        assert!(text.contains("[assistant]: Hi there"));
    }

    #[test]
    fn test_raw_excerpt_handles_multibyte_at_boundary() {
        // Regression for #199: panic when byte 500 falls inside a multibyte UTF-8 char.
        // Build a string where the 3-byte char `→` straddles offset 500.
        let mut text = "a".repeat(498);
        text.push('→'); // bytes 498..501
        text.push_str(&"b".repeat(100));

        // Pre-condition: byte 500 is inside the multibyte char.
        assert!(!text.is_char_boundary(500));

        // Must not panic, and must return a valid &str ≤ 500 bytes.
        let raw = crate::truncate_at_char_boundary(&text, 500);
        assert!(raw.len() <= 500);
        assert!(raw.is_char_boundary(raw.len()));
    }

    #[test]
    fn test_detect_format_peek_handles_multibyte() {
        // Same shape as #199 but for the JSON-peek slice at offset 4096.
        let mut content = "x".repeat(4094);
        content.push('→'); // bytes 4094..4097
        content.push_str(&"y".repeat(10));
        let peek = crate::truncate_at_char_boundary(&content, 4096);
        assert!(peek.len() <= 4096);
        assert!(peek.is_char_boundary(peek.len()));
    }

    #[test]
    fn test_cmd_import_does_not_panic_on_multibyte_at_boundary() {
        // End-to-end regression for #199. To trigger the raw_excerpt slice
        // path the test needs (a) extract_and_classify to return >= 1 fact,
        // (b) joined text > 500 bytes, (c) byte 500 of the joined text inside
        // a multibyte char. exchanges_to_text prefixes user content with
        // "[user]: " (8 bytes), so we place `→` at inner byte 490 so it lands
        // at joined bytes 498..501 — byte 500 strictly inside the char. The
        // decision sentence ensures the multilingual scorer extracts a fact.
        let prefix = "We decided to use Rust for the storage layer because of safety. ";
        assert!(prefix.len() < 490);
        let mut text = String::new();
        text.push_str(prefix);
        text.push_str(&"a".repeat(490 - prefix.len()));
        text.push('→'); // inner bytes 490..493 -> joined bytes 498..501
        text.push_str(&"b".repeat(60));

        let line = format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}}}}"#
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        std::fs::write(&path, line).unwrap();

        let store = Store::in_memory().unwrap();
        // Pre-fix this panicked with "byte index 500 is not a char boundary".
        cmd_import(&store, path, None, "test".into(), false, None).unwrap();
    }

    #[test]
    fn test_import_roundtrip() {
        let store = Store::in_memory().unwrap();
        let jsonl = concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"We decided to use SQLite instead of Postgres because we need zero external dependencies. Sarah agreed with the decision."}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Good choice. SQLite is embedded and requires no server process."}]}}"#,
        );
        let (exchanges, thread_id) = parse_claude_code(jsonl).unwrap();
        let text = exchanges_to_text(&exchanges);
        let facts = extract::extract_and_classify_with_embedder(&text, "test", None);

        // Should extract at least one fact (decision + entities)
        assert!(!facts.is_empty(), "should extract facts from conversation");

        // Store them
        for (topic, content, importance, extra_kw) in &facts {
            let mut mem = Memory::new(topic.clone(), content.clone(), *importance);
            mem.source = MemorySource::Conversation {
                thread_id: thread_id.clone(),
            };
            mem.keywords = extra_kw.clone();
            store.store(mem).unwrap();
        }

        // Recall
        let results = store.search_fts("SQLite decision", 5).unwrap();
        assert!(!results.is_empty(), "should recall imported facts");
    }

    const FACTS_PER_CHAT: usize = 20;

    /// A user message of `FACTS_PER_CHAT` facts, none similar to another.
    fn decisions(chat: &str) -> String {
        (10..10 + FACTS_PER_CHAT)
            .map(|i| format!("We decided {chat} service{i} listens on port 40{i}."))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Import `path` and return `(source, excerpt, summary)` of every memory.
    fn imported(path: PathBuf, format: ImportFormat) -> Vec<(String, String, String)> {
        let store = Store::in_memory().unwrap();
        cmd_import(&store, path, Some(format), "test".into(), false, None).unwrap();
        let mut rows: Vec<_> = store
            .list_all()
            .unwrap()
            .into_iter()
            .map(|m| {
                let MemorySource::Conversation { thread_id } = m.source else {
                    panic!("imported memory without a conversation source");
                };
                (thread_id, m.raw_excerpt.unwrap_or_default(), m.summary)
            })
            .collect();
        rows.sort();
        rows
    }

    /// An account export is one array holding every conversation. It must give
    /// the same memories as the same conversations saved one per file.
    fn assert_export_matches_separate_files(format: ImportFormat, chats: &[serde_json::Value]) {
        let dir = tempfile::tempdir().unwrap();
        let export = dir.path().join("conversations.json");
        std::fs::write(&export, serde_json::to_string(chats).unwrap()).unwrap();
        let one_per_file = dir.path().join("chats");
        std::fs::create_dir(&one_per_file).unwrap();
        for (i, chat) in chats.iter().enumerate() {
            std::fs::write(one_per_file.join(format!("{i}.json")), chat.to_string()).unwrap();
        }

        let rows = imported(export, format);
        assert_eq!(rows, imported(one_per_file, format));
        // Together the two chats hold more facts than the default cap of 30.
        for chat in ["alpha", "beta"] {
            let of_chat: Vec<_> = rows.iter().filter(|r| r.2.contains(chat)).collect();
            assert_eq!(of_chat.len(), FACTS_PER_CHAT, "facts kept from {chat}");
            for (thread_id, excerpt, _) in of_chat {
                assert_eq!(thread_id, chat);
                assert!(excerpt.contains(chat), "excerpt of another chat: {excerpt}");
            }
        }
    }

    #[test]
    fn claude_ai_export_is_imported_per_conversation() {
        let chat = |id: &str| {
            serde_json::json!({
                "uuid": id,
                "name": "Service ports",
                "chat_messages": [
                    {"sender": "human", "text": decisions(id)},
                    {"sender": "assistant", "text": "Noted."},
                ],
            })
        };
        assert_export_matches_separate_files(
            ImportFormat::ClaudeAi,
            &[chat("alpha"), chat("beta")],
        );
    }

    #[test]
    fn chatgpt_export_is_imported_per_conversation() {
        let chat = |id: &str| {
            serde_json::json!({
                "title": "Service ports",
                "mapping": {
                    "root": {"id": "root", "message": null, "parent": null, "children": ["q"]},
                    "q": {"id": "q", "parent": "root", "children": ["a"], "message": {
                        "author": {"role": "user"}, "create_time": 1.0,
                        "content": {"content_type": "text", "parts": [decisions(id)]}}},
                    "a": {"id": "a", "parent": "q", "children": [], "message": {
                        "author": {"role": "assistant"}, "create_time": 2.0,
                        "content": {"content_type": "text", "parts": ["Noted."]}}},
                },
                "current_node": "a",
                "conversation_id": id,
            })
        };
        assert_export_matches_separate_files(ImportFormat::ChatGpt, &[chat("alpha"), chat("beta")]);
    }

    /// Building the semantic scorer embeds every anchor, so an export of a
    /// thousand conversations must not build it a thousand times.
    #[test]
    fn import_builds_the_semantic_scorer_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Default)]
        struct CountingEmbedder(AtomicUsize);
        impl icm_core::Embedder for CountingEmbedder {
            fn embed(&self, _text: &str) -> icm_core::IcmResult<Vec<f32>> {
                Ok(vec![1.0, 0.0])
            }
            fn embed_batch(&self, texts: &[&str]) -> icm_core::IcmResult<Vec<Vec<f32>>> {
                self.0.fetch_add(1, Ordering::Relaxed);
                texts.iter().map(|t| self.embed(t)).collect()
            }
            fn dimensions(&self) -> usize {
                2
            }
        }

        let chats: Vec<_> = ["alpha", "beta", "gamma"]
            .iter()
            .map(|id| {
                serde_json::json!({
                    "uuid": id,
                    "chat_messages": [{"sender": "human", "text": decisions(id)}],
                })
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conversations.json");
        std::fs::write(&path, serde_json::to_string(&chats).unwrap()).unwrap();

        let embedder = CountingEmbedder::default();
        let store = Store::in_memory().unwrap();
        cmd_import(&store, path, None, "test".into(), false, Some(&embedder)).unwrap();

        // Two batches of anchors (positive, negative), then one per chat.
        assert_eq!(embedder.0.load(Ordering::Relaxed), 2 + chats.len());
    }

    /// Audit regression: `collect_recursive` followed symlinks with no
    /// containment check, so a directory tree containing a symlink to
    /// elsewhere on disk got silently walked and its files imported as
    /// memories - outside the tree the user pointed the import at.
    #[test]
    #[cfg(unix)]
    fn collect_importable_files_does_not_follow_symlinks_outside_the_root() {
        let tmp = tempfile::TempDir::new().unwrap();

        // A file outside the import root that must never be reached.
        let outside_dir = tmp.path().join("outside");
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(outside_dir.join("secret.md"), "should never be imported").unwrap();

        // The import root, containing a symlink pointing at `outside`.
        let root = tmp.path().join("import-root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("real.md"), "this one is fine").unwrap();
        std::os::unix::fs::symlink(&outside_dir, root.join("escape-link")).unwrap();

        let files = collect_importable_files(&root).unwrap();
        assert_eq!(
            files.len(),
            1,
            "must only collect the real file inside the root, not the symlinked escape: {files:?}"
        );
        assert!(files[0].ends_with("real.md"));
    }
}
