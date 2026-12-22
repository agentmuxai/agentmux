// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Gemini CLI's chats: `~/.gemini/tmp/<project>/chats/session-*.json` in the older envelope (one object
//! with a `messages` array) or `.jsonl` in newer builds (a header line, then one message per line). Both
//! shapes exist across versions and both are read here.

use std::path::Path;

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, read_text, session_id_of, text_of, ParseReport, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

/// The most a single chat file may be to be read whole; a chat above it is refused and listed.
const MAX_CHAT_BYTES: u64 = 512 * 1024 * 1024;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let mut session = blank(Tool::Gemini, path, session_id_of(Tool::Gemini, path));
    let warning = if path.to_string_lossy().ends_with(".jsonl") {
        // The newer `.jsonl` is streamed: it is never read whole to decide its shape.
        read_jsonl(&mut session, path)?
    } else {
        let text = read_text(path, MAX_CHAT_BYTES)?;
        let trimmed = text.trim_start();
        if trimmed.starts_with('{') {
            let value: Value = serde_json::from_str(&text).map_err(|e| format!("not readable as JSON: {e}"))?;
            if let Some(id) = value.get("sessionId").and_then(Value::as_str) {
                session.session_id = id.to_string();
            }
            if let Some(messages) = value.get("messages").and_then(Value::as_array) {
                for m in messages {
                    read_message(&mut session, m);
                }
            }
            None
        } else {
            read_jsonl(&mut session, path)?
        }
    };
    if session.messages.is_empty() {
        return Err("no messages in this chat".to_string());
    }
    Ok(Parsed { sessions: vec![session], warnings: warning.into_iter().collect() })
}

/// The newer `.jsonl`: a header line, then one message per line or `$set` deltas, read as a stream.
fn read_jsonl(session: &mut Session, path: &Path) -> Result<Option<ParseReport>, String> {
    let mut index = 0usize;
    let stats = for_each_record(path, &mut |value| {
        let first = index == 0;
        index += 1;
        if first {
            if let Some(id) = value.get("sessionId").and_then(Value::as_str) {
                session.session_id = id.to_string();
            }
        }
        // The newer file is a header plus deltas: each `$set` carries the messages written so far.
        if let Some(messages) = value.pointer("/$set/messages").and_then(Value::as_array) {
            // A `$set` replaces the list with the messages written so far, so the newest one is the whole
            // session; appending each delta would repeat every earlier message.
            session.messages.clear();
            for message in messages {
                read_message(session, message);
            }
            return;
        }
        if value.get("$set").is_some() {
            return;
        }
        read_message(session, &value);
    })?;
    Ok(stats.report(path))
}

fn read_message(session: &mut Session, value: &Value) {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let role = match kind {
        "user" => Role::User,
        "gemini" | "model" | "assistant" => Role::Assistant,
        "info" | "error" => return,
        _ => return,
    };
    let content = value.get("content").or_else(|| value.get("message")).unwrap_or(&Value::Null);
    push(session, role, text_of(content), None, ms_of(value.get("timestamp")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_legacy_envelope_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-2026-06-02T10-00-abc123.json");
        std::fs::write(
            &path,
            r#"{"sessionId":"g1","projectHash":"p","startTime":"2026-06-02T10:00:00.000Z","messages":[
                {"type":"user","content":"explain this","timestamp":"2026-06-02T10:00:01.000Z"},
                {"type":"gemini","content":[{"text":"it parses"}],"timestamp":"2026-06-02T10:00:02.000Z"},
                {"type":"info","content":"context left"}
            ]}"#,
        )
        .unwrap();
        let s = &parse(&path).unwrap().sessions[0];
        assert_eq!(s.session_id, "g1");
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[1].role, s.messages[1].text.as_str()), (Role::Assistant, "it parses"));
    }

    #[test]
    fn the_newer_jsonl_reads_with_the_header_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-2026-06-02T10-00-def456.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"sessionId":"g2","startTime":"2026-06-02T10:00:00.000Z","kind":"main"}"#,
                "\n",
                r#"{"type":"user","content":"hi","timestamp":"2026-06-02T10:00:01.000Z"}"#,
                "\n",
                r#"{"type":"gemini","content":"hello","timestamp":"2026-06-02T10:00:02.000Z"}"#,
                "\n"
            ),
        )
        .unwrap();
        let s = &parse(&path).unwrap().sessions[0];
        assert_eq!(s.session_id, "g2");
        assert_eq!(s.messages.len(), 2);
    }

    #[test]
    fn a_chat_with_nothing_readable_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-x.json");
        std::fs::write(&path, r#"{"sessionId":"g3","messages":[]}"#).unwrap();
        assert!(parse(&path).unwrap_err().contains("no messages"));
    }
}
