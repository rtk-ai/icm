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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};

use icm_core::{Memory, MemorySource, MemoryStore};
use icm_store::Store;

use crate::extract;

// ── Data structures ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Exchange {
    pub role: Role,
    pub content: String,
    #[allow(dead_code)]
    pub timestamp: Option<DateTime<Utc>>,
}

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
/// Or array of such objects.
pub fn parse_claude_ai(content: &str) -> Result<(Vec<Exchange>, String)> {
    let val: serde_json::Value = serde_json::from_str(content).context("invalid Claude.ai JSON")?;

    // Could be a single conversation or an array
    let conversations = if val.is_array() {
        val.as_array().unwrap().clone()
    } else {
        vec![val]
    };

    let mut exchanges = Vec::new();
    let mut thread_id = String::from("claude-ai");

    for convo in &conversations {
        if let Some(uuid) = convo.get("uuid").and_then(|v| v.as_str()) {
            thread_id = uuid.to_string();
        }

        let messages = convo
            .get("chat_messages")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let messages =
            claude_ai_current_branch(convo, &messages).unwrap_or_else(|| messages.iter().collect());

        for msg in messages {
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
    }

    Ok((exchanges, thread_id))
}

/// Parse ChatGPT conversations.json export.
/// Format: {"conversation_id":"...", "mapping":{"node_id":{"message":{"author":{"role":"..."},"content":{"parts":["..."]}}}}}
pub fn parse_chatgpt(content: &str) -> Result<(Vec<Exchange>, String)> {
    let val: serde_json::Value = serde_json::from_str(content).context("invalid ChatGPT JSON")?;

    // Could be array of conversations or single
    let conversations = if val.is_array() {
        val.as_array().unwrap().clone()
    } else {
        vec![val]
    };

    let mut exchanges = Vec::new();
    let mut thread_id = String::from("chatgpt");

    for convo in &conversations {
        if let Some(cid) = convo.get("conversation_id").and_then(|v| v.as_str()) {
            thread_id = cid.to_string();
        }

        let mapping = match convo.get("mapping").and_then(|v| v.as_object()) {
            Some(m) => m,
            None => continue,
        };

        let messages = chatgpt_current_branch(convo, mapping)
            .unwrap_or_else(|| chatgpt_messages_by_time(mapping));

        for msg in messages {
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
    }

    Ok((exchanges, thread_id))
}

/// Ids from the root down to `leaf`, walking up the parents in `parent_of`
/// (`None` for a root). `None` if that path is broken: an id that isn't in
/// the export, or a loop.
fn path_to<'a>(
    leaf: &'a str,
    parent_of: &HashMap<&'a str, Option<&'a str>>,
) -> Option<Vec<&'a str>> {
    let mut path = Vec::new();
    let mut next = Some(leaf);
    while let Some(id) = next {
        if path.len() == parent_of.len() {
            return None;
        }
        next = *parent_of.get(id)?;
        path.push(id);
    }
    path.reverse();
    Some(path)
}

/// Messages of the branch the user kept in a Claude.ai conversation, oldest
/// first. Exports list every version of an edited prompt or retried reply,
/// linked by `parent_message_uuid`. Without a `current_leaf_message_uuid`, the
/// newest message ends the branch. `None` for older exports, without links.
fn claude_ai_current_branch<'a>(
    convo: &'a serde_json::Value,
    messages: &'a [serde_json::Value],
) -> Option<Vec<&'a serde_json::Value>> {
    let str_of = |msg: &'a serde_json::Value, key: &str| msg.get(key).and_then(|v| v.as_str());
    let parent = |msg| str_of(msg, "parent_message_uuid");
    let (first, rest) = messages.split_first()?;
    if !rest.iter().all(|msg| parent(msg).is_some()) {
        return None;
    }

    // First messages name a placeholder parent, the same for each version.
    let root = parent(first);
    let by_uuid: HashMap<&str, &serde_json::Value> = messages
        .iter()
        .filter_map(|msg| Some((str_of(msg, "uuid")?, msg)))
        .collect();
    let parent_of = by_uuid
        .iter()
        .map(|(uuid, msg)| (*uuid, parent(msg).filter(|id| Some(*id) != root)))
        .collect();
    let newest = || messages.iter().max_by_key(|msg| str_of(msg, "created_at"));
    let leaf = str_of(convo, "current_leaf_message_uuid")
        .filter(|uuid| by_uuid.contains_key(uuid))
        .or_else(|| str_of(newest()?, "uuid"))?;

    let path = path_to(leaf, &parent_of)?;
    Some(
        path.iter()
            .filter_map(|uuid| by_uuid.get(uuid).copied())
            .collect(),
    )
}

/// Messages of the branch the user kept in a ChatGPT conversation, oldest
/// first. Editing a prompt or regenerating a reply leaves the old one in
/// `mapping` as a sibling; `current_node` ends the branch shown on screen.
fn chatgpt_current_branch<'a>(
    convo: &'a serde_json::Value,
    mapping: &'a serde_json::Map<String, serde_json::Value>,
) -> Option<Vec<&'a serde_json::Value>> {
    let leaf = convo.get("current_node")?.as_str()?;
    let parent_of = mapping
        .iter()
        .map(|(id, node)| (id.as_str(), node.get("parent").and_then(|v| v.as_str())))
        .collect();
    let path = path_to(leaf, &parent_of)?;
    Some(
        path.iter()
            .filter_map(|id| mapping.get(*id)?.get("message"))
            .collect(),
    )
}

/// Every message in creation order, for exports without a usable `current_node`.
fn chatgpt_messages_by_time(
    mapping: &serde_json::Map<String, serde_json::Value>,
) -> Vec<&serde_json::Value> {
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
    nodes.into_iter().map(|(_, msg)| msg).collect()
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

        let (exchanges, thread_id) = match fmt {
            ImportFormat::ClaudeAi => parse_claude_ai(&content)?,
            ImportFormat::ChatGpt => parse_chatgpt(&content)?,
            ImportFormat::ClaudeCode => parse_claude_code(&content)?,
            ImportFormat::Slack => parse_slack(&content)?,
            ImportFormat::Text => parse_text(&content, file)?,
        };

        if exchanges.is_empty() {
            continue;
        }

        let text = exchanges_to_text(&exchanges);
        let facts = extract::extract_and_classify_with_embedder(&text, &project, embedder);

        if facts.is_empty() {
            continue;
        }

        let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("?");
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
                    thread_id: thread_id.clone(),
                };
                mem.keywords = extra_kw;
                let raw = crate::truncate_at_char_boundary(&text, 500);
                mem.raw_excerpt = Some(raw.to_string());
                store.store(mem)?;
            }
        }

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
        let (exchanges, thread_id) = parse_claude_ai(sample).unwrap();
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
        let (exchanges, thread_id) = parse_chatgpt(sample).unwrap();
        assert_eq!(exchanges.len(), 2);
        assert_eq!(thread_id, "conv-456");
        assert_eq!(exchanges[0].role, Role::User);
        assert!(exchanges[0].content.contains("Rust"));
    }

    /// The user edited the first prompt, then regenerated the reply to the
    /// new one. The export keeps all of it; the conversation on screen is the
    /// path from the root to `current_node`. `reply_2`, the reply that was
    /// kept, has the oldest `create_time` of all: the order comes from the
    /// tree, not from the clock.
    const EDITED_CHATGPT_CHAT: &str = r#"{
        "title": "Orders database",
        "mapping": {
            "root": {"id": "root", "message": null, "parent": null,
                "children": ["prompt_1", "prompt_2"]},
            "prompt_1": {"id": "prompt_1", "parent": "root", "children": ["reply_0"], "message": {
                "author": {"role": "user"}, "create_time": 10.0,
                "content": {"content_type": "text", "parts": ["We decided to use MongoDB for orders on port 27017."]}}},
            "reply_0": {"id": "reply_0", "parent": "prompt_1", "children": [], "message": {
                "author": {"role": "assistant"}, "create_time": 11.0,
                "content": {"content_type": "text", "parts": ["MongoDB it is."]}}},
            "prompt_2": {"id": "prompt_2", "parent": "root", "children": ["reply_1", "reply_2"], "message": {
                "author": {"role": "user"}, "create_time": 20.0,
                "content": {"content_type": "text", "parts": ["We decided to use PostgreSQL for orders on port 5432."]}}},
            "reply_1": {"id": "reply_1", "parent": "prompt_2", "children": [], "message": {
                "author": {"role": "assistant"}, "create_time": 21.0,
                "content": {"content_type": "text", "parts": ["PostgreSQL, with a pool of 10."]}}},
            "reply_2": {"id": "reply_2", "parent": "prompt_2", "children": [], "message": {
                "author": {"role": "assistant"}, "create_time": 1.0,
                "content": {"content_type": "text", "parts": ["PostgreSQL, with a pool of 20."]}}}
        },
        "current_node": "reply_2",
        "conversation_id": "conv-789"
    }"#;

    /// The same chat as Claude.ai exports it: a flat list, linked by
    /// `parent_message_uuid`. The kept reply is the newest message.
    const EDITED_CLAUDE_CHAT: &str = r#"{
        "uuid": "conv-790",
        "name": "Orders database",
        "chat_messages": [
            {"uuid": "prompt_1", "sender": "human", "created_at": "2026-01-01T10:00:00Z",
             "parent_message_uuid": "00000000-0000-4000-8000-000000000000",
             "text": "We decided to use MongoDB for orders on port 27017."},
            {"uuid": "reply_0", "sender": "assistant", "created_at": "2026-01-01T10:00:05Z",
             "parent_message_uuid": "prompt_1", "text": "MongoDB it is."},
            {"uuid": "prompt_2", "sender": "human", "created_at": "2026-01-01T10:01:00Z",
             "parent_message_uuid": "00000000-0000-4000-8000-000000000000",
             "text": "We decided to use PostgreSQL for orders on port 5432."},
            {"uuid": "reply_1", "sender": "assistant", "created_at": "2026-01-01T10:01:05Z",
             "parent_message_uuid": "prompt_2", "text": "PostgreSQL, with a pool of 10."},
            {"uuid": "reply_2", "sender": "assistant", "created_at": "2026-01-01T10:02:00Z",
             "parent_message_uuid": "prompt_2", "text": "PostgreSQL, with a pool of 20."}
        ]
    }"#;

    const POOL_OF_20: &str = "[user]: We decided to use PostgreSQL for orders on port 5432.\n\
                              [assistant]: PostgreSQL, with a pool of 20.\n";

    /// Import one export and return the text its facts were extracted from.
    fn imported_text(export: &str, format: ImportFormat) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conversations.json");
        std::fs::write(&path, export).unwrap();
        let store = Store::in_memory().unwrap();
        cmd_import(&store, path, Some(format), "test".into(), false, None).unwrap();
        store.list_all().unwrap()[0].raw_excerpt.clone().unwrap()
    }

    #[test]
    fn chatgpt_import_follows_the_branch_the_user_kept() {
        let text = imported_text(EDITED_CHATGPT_CHAT, ImportFormat::ChatGpt);
        assert_eq!(text, POOL_OF_20);
    }

    #[test]
    fn claude_ai_import_follows_the_branch_the_user_kept() {
        let text = imported_text(EDITED_CLAUDE_CHAT, ImportFormat::ClaudeAi);
        assert_eq!(text, POOL_OF_20);

        // The user went back to the first reply.
        let export = EDITED_CLAUDE_CHAT.replace(
            r#""name": "Orders database","#,
            r#""current_leaf_message_uuid": "reply_1","#,
        );
        let text = imported_text(&export, ImportFormat::ClaudeAi);
        assert_eq!(text, POOL_OF_20.replace("20", "10"));
    }

    /// Where the branch can't be followed, every message is still read:
    /// better an abandoned draft than half a conversation.
    #[test]
    fn import_reads_every_message_when_the_branch_is_broken() {
        for (from, to) in [
            (r#""current_node": "reply_2","#, ""),
            (r#""current_node": "reply_2""#, r#""current_node": "gone""#),
            (
                r#""parent": "root", "children": ["reply_1""#,
                r#""parent": "gone", "children": ["reply_1""#,
            ),
            (r#""parent": null"#, r#""parent": "reply_2""#),
        ] {
            assert!(EDITED_CHATGPT_CHAT.contains(from), "{from}");
            let export = EDITED_CHATGPT_CHAT.replace(from, to);
            let text = imported_text(&export, ImportFormat::ChatGpt);
            assert!(
                text.contains("MongoDB") && text.contains("pool of 20"),
                "{to}: {text}"
            );
        }
        for (from, to) in [
            ("parent_message_uuid", "unlinked"),
            (
                r#""parent_message_uuid": "prompt_2", "text": "PostgreSQL, with a pool of 20.""#,
                r#""parent_message_uuid": "gone", "text": "PostgreSQL, with a pool of 20.""#,
            ),
        ] {
            assert!(EDITED_CLAUDE_CHAT.contains(from), "{from}");
            let export = EDITED_CLAUDE_CHAT.replace(from, to);
            let text = imported_text(&export, ImportFormat::ClaudeAi);
            assert!(
                text.contains("MongoDB") && text.contains("pool of 20"),
                "{to}: {text}"
            );
        }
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
