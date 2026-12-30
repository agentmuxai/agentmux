// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The exports a person downloads from ChatGPT or Claude.ai: a zip whose `conversations.json` holds every
//! conversation, or that file picked directly. One export holds many conversations, so this parser returns
//! one session per conversation.
//!
//! ChatGPT writes a `mapping` tree (order is the tree's, not the file's, and only the branch the person was on
//! is the conversation), Claude.ai an ordered `chat_messages` array. Both shapes are read here; an unknown shape is refused with a reason rather than
//! guessed.

use std::io::Read;
use std::path::Path;

use serde_json::Value;

use super::{blank, ms_of, push, read_text, ParseReport, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

/// The most an export's conversations file may be to be read whole. A person's whole account can be large;
/// this is the cap the inventory reports, not a sample.
const MAX_EXPORT_BYTES: u64 = 512 * 1024 * 1024;

/// The deepest the ChatGPT tree is walked; a malformed file cannot make the reader loop.
const MAX_DEPTH: usize = 10_000;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let mut sessions = Vec::new();
    let warnings = parse_into(path, &mut |session| sessions.push(session))?;
    Ok(Parsed { sessions, warnings })
}

/// One conversation at a time, so a large export is never held as a list of sessions. A whole-document
/// store has no line records to skip, so it reports no per-line warnings.
pub fn parse_into(path: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    let text = source(path)?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("not readable as JSON: {e}"))?;
    let conversations: Vec<Value> = match value {
        Value::Array(items) => items,
        Value::Object(map) => match map.get("conversations").and_then(Value::as_array) {
            Some(list) => list.clone(),
            None => vec![Value::Object(map)],
        },
        _ => return Err("not a conversation export".to_string()),
    };
    if conversations.is_empty() {
        return Err("the export holds no conversations".to_string());
    }
    let mut any = false;
    for (index, conversation) in conversations.iter().enumerate() {
        let id = conversation
            .get("id")
            .or_else(|| conversation.get("uuid"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("conversation-{}", index + 1));
        let mut session = blank(Tool::Exports, path, id);
        if let Some(mapping) = conversation.get("mapping").and_then(Value::as_object) {
            chatgpt(&mut session, mapping, conversation.get("current_node").and_then(Value::as_str));
        } else if let Some(messages) = conversation.get("chat_messages").and_then(Value::as_array) {
            claude_ai(&mut session, messages);
        }
        if session.messages.is_empty() {
            continue;
        }
        session.started_ms = session.started_ms.or_else(|| ms_of(conversation.get("create_time")));
        f(session);
        any = true;
    }
    if !any {
        return Err("no conversation in this export could be read".to_string());
    }
    Ok(Vec::new())
}

/// ChatGPT's tree holds every branch: each regenerated answer and edited question. One branch is read, the one
/// ending at `current_node`; without it, the last child at each step from the root, which is the newest.
fn chatgpt(session: &mut Session, mapping: &serde_json::Map<String, Value>, current: Option<&str>) {
    let branch = match current.filter(|id| mapping.contains_key(*id)) {
        Some(leaf) => path_to(mapping, leaf),
        None => newest_path(mapping),
    };
    for message in branch.into_iter().filter_map(|node| node.get("message")) {
        chatgpt_message(session, message);
    }
}

/// The nodes from the root down to `leaf`, found by following `parent` upwards.
fn path_to<'a>(mapping: &'a serde_json::Map<String, Value>, leaf: &'a str) -> Vec<&'a Value> {
    let mut path = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = Some(leaf);
    while let Some(id) = next {
        if path.len() > MAX_DEPTH || !seen.insert(id) {
            break;
        }
        let Some(node) = mapping.get(id) else { break };
        path.push(node);
        next = node.get("parent").and_then(Value::as_str);
    }
    path.reverse();
    path
}

/// The nodes from the root down, taking the last child at each step.
fn newest_path(mapping: &serde_json::Map<String, Value>) -> Vec<&Value> {
    let referenced: std::collections::HashSet<&str> = mapping
        .values()
        .filter_map(|node| node.get("children").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let root = mapping
        .iter()
        .find(|(id, _)| !referenced.contains(id.as_str()))
        .or_else(|| mapping.iter().next());
    let mut path = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = root.map(|(id, _)| id.as_str());
    while let Some(id) = next {
        if path.len() > MAX_DEPTH || !seen.insert(id) {
            break;
        }
        let Some(node) = mapping.get(id) else { break };
        path.push(node);
        next = node
            .get("children")
            .and_then(Value::as_array)
            .and_then(|children| children.iter().rev().filter_map(Value::as_str).find(|child| mapping.contains_key(*child)));
    }
    path
}

fn chatgpt_message(session: &mut Session, message: &Value) {
    if message.is_null() {
        return;
    }
    let role = match message.pointer("/author/role").and_then(Value::as_str) {
        Some("user") => Role::User,
        Some("assistant") => Role::Assistant,
        Some("system") => Role::System,
        Some("tool") => Role::Tool,
        _ => return,
    };
    let parts = message.pointer("/content/parts").and_then(Value::as_array);
    let text = parts
        .map(|parts| {
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|t| !t.is_empty())
        .or_else(|| message.pointer("/content/text").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    push(session, role, text, None, ms_of(message.get("create_time")));
}

/// Claude.ai's ordered list: `sender` is `human` or `assistant`, the text in `text` or a `content` array.
fn claude_ai(session: &mut Session, messages: &[Value]) {
    for message in messages {
        let role = match message.get("sender").and_then(Value::as_str) {
            Some("human") => Role::User,
            Some("assistant") => Role::Assistant,
            Some("system") => Role::System,
            _ => continue,
        };
        let text = message
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| message.get("content").map(super::text_of))
            .unwrap_or_default();
        push(session, role, text, None, ms_of(message.get("created_at")));
    }
}

/// The export's JSON: read out of the zip's `conversations.json`, or the file itself.
fn source(path: &Path) -> Result<String, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    if !name.ends_with(".zip") {
        return read_text(path, MAX_EXPORT_BYTES);
    }
    let file = std::fs::File::open(path).map_err(|e| format!("could not open: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("not a readable zip: {e}"))?;
    let mut found: Option<String> = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|e| format!("a zip entry is unreadable: {e}"))?;
        if let Ok(name) = entry.name() {
            if name.rsplit('/').next() == Some("conversations.json") {
                found = Some(name.to_string());
                break;
            }
        }
    }
    let Some(name) = found else {
        return Err("the zip holds no conversations.json".to_string());
    };
    let mut entry = archive.by_name(&name).map_err(|e| format!("the file is unreadable: {e}"))?;
    if entry.size() > MAX_EXPORT_BYTES {
        return Err(format!("larger than the {} MiB this build reads whole", MAX_EXPORT_BYTES / (1024 * 1024)));
    }
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData {
            "the conversations file is not text".to_string()
        } else {
            format!("the file could not be read: {e}")
        }
    })?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        let path = dir.join("chatgpt-export.zip");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
        zip.finish().unwrap();
        path
    }

    /// A ChatGPT conversation: a root, then a user turn and an assistant turn, with the map's keys out of
    /// order on purpose.
    const CHATGPT: &str = r#"[{"id":"c1","create_time":1765000000.0,"mapping":{
        "b":{"id":"b","parent":"a","children":[],"message":{"author":{"role":"assistant"},"content":{"parts":["it works"]},"create_time":1765000010.0}},
        "a":{"id":"a","parent":null,"children":["b"],"message":{"author":{"role":"user"},"content":{"parts":["does it work?"]},"create_time":1765000005.0}},
        "x":{"id":"x","parent":null,"children":["a"],"message":null}
    }}]"#;

    const CLAUDE: &str = r#"[{"uuid":"k1","chat_messages":[
        {"sender":"human","text":"hello","created_at":"2026-11-02T10:00:00.000Z"},
        {"sender":"assistant","content":[{"type":"text","text":"hi"}],"created_at":"2026-11-02T10:00:01.000Z"}
    ]}]"#;

    #[test]
    fn a_chatgpt_export_is_read_in_tree_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = zip_with(dir.path(), "conversations.json", CHATGPT);
        let parsed = parse(&path).unwrap();
        assert!(parsed.warnings.is_empty());
        assert_eq!(parsed.sessions.len(), 1);
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "c1");
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "does it work?"));
        assert_eq!(s.messages[1].text, "it works");
        assert_eq!(s.started_ms, Some(1_765_000_005_000));
    }

    #[test]
    fn only_the_branch_the_person_was_on_is_read() {
        // One question answered twice: the answer was regenerated.
        let tree = |current: &str| {
            let node = |parent: Option<&str>, children: &[&str], role: &str, text: &str| {
                serde_json::json!({ "parent": parent, "children": children,
                    "message": { "author": { "role": role }, "content": { "parts": [text] } } })
            };
            let mut conversation = serde_json::json!({ "id": "c1", "mapping": {
                "q": node(None, &["a1", "a2"], "user", "which one?"),
                "a1": node(Some("q"), &[], "assistant", "the first answer"),
                "a2": node(Some("q"), &[], "assistant", "the second answer"),
            }});
            if !current.is_empty() {
                conversation["current_node"] = current.into();
            }
            serde_json::json!([conversation]).to_string()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conversations.json");
        for (current, answer) in [("a2", "the second answer"), ("a1", "the first answer"), ("", "the second answer")] {
            std::fs::write(&path, tree(current)).unwrap();
            let parsed = parse(&path).unwrap();
            let texts: Vec<&str> = parsed.sessions[0].messages.iter().map(|m| m.text.as_str()).collect();
            assert_eq!(texts, ["which one?", answer], "current_node {current:?}");
        }
    }

    #[test]
    fn a_claude_export_is_read_in_file_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conversations.json");
        std::fs::write(&path, CLAUDE).unwrap();
        let s = &parse(&path).unwrap().sessions[0];
        assert_eq!(s.session_id, "k1");
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].role, s.messages[1].text.as_str()), (Role::User, "hi"));
    }

    #[test]
    fn a_zip_with_no_conversations_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = zip_with(dir.path(), "readme.txt", "hello");
        assert!(parse(&path).unwrap_err().contains("no conversations.json"));
    }
}
