// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude Code's session files: one JSONL per session under `~/.claude/projects/<escaped-cwd>/`. Each line
//! is a record with a type; `user` and `assistant` carry the message, `system` the harness's own notes, and
//! `summary` lines are the tool's own compaction notes and are kept out of the message list.

use std::path::Path;

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, session_id_of, text_of, tool_of};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn parse(path: &Path) -> Result<Vec<Session>, String> {
    let mut session = blank(Tool::ClaudeCode, path, session_id_of(Tool::ClaudeCode, path));
    for_each_record(path, &mut |record| read(&mut session, &record))?;
    if session.messages.is_empty() {
        return Err("no messages in this session file".to_string());
    }
    Ok(vec![session])
}

/// One record: its ids and folder, and the message it contributes.
fn read(session: &mut Session, record: &Value) {
    if let Some(id) = record.get("sessionId").and_then(Value::as_str) {
        session.session_id = id.to_string();
    }
    if session.cwd.is_none() {
        session.cwd = record.get("cwd").and_then(Value::as_str).map(str::to_string);
    }
    let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
    let at = ms_of(record.get("timestamp"));
    match kind {
        "user" | "assistant" => {
            // The tool's own injected notes are marked: they are not the person's words.
            if record.get("isMeta").and_then(Value::as_bool) == Some(true) {
                return;
            }
            let role = if kind == "user" { Role::User } else { Role::Assistant };
            let content = record.pointer("/message/content").unwrap_or(&Value::Null);
            push(session, role, text_of(content), tool_of(content), at);
        }
        "system" => {
            let text = text_of(record.get("content").unwrap_or(&Value::Null));
            push(session, Role::System, text, None, at);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = r#"{"type":"summary","summary":"a note","leafUuid":"x"}
{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"add a test"}}
{"type":"assistant","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"text","text":"I will"},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}
{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:09.000Z","message":{"role":"user","content":[{"type":"tool_result","content":[{"type":"text","text":"file.txt"}]}]}}
{"type":"user","sessionId":"s1","cwd":"/work/site","isMeta":true,"timestamp":"2026-12-01T10:00:10.000Z","message":{"role":"user","content":"injected note"}}
"#;

    #[test]
    fn a_session_reads_its_messages_its_folder_and_its_range() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, SESSION).unwrap();
        let sessions = parse(&path).unwrap();
        let s = &sessions[0];
        assert_eq!(s.session_id, "s1");
        assert_eq!(s.cwd.as_deref(), Some("/work/site"));
        assert_eq!(s.messages.len(), 3, "the summary and the injected note are not messages");
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "add a test"));
        assert_eq!(s.messages[1].text, "I will");
        assert_eq!(s.messages[1].tool.as_deref(), Some("Bash"));
        assert_eq!(s.messages[2].text, "file.txt");
        assert_eq!((s.started_ms, s.ended_ms), (Some(1_796_119_200_000), Some(1_796_119_209_000)));
        assert_eq!(s.bytes as usize, SESSION.len());
    }

    #[test]
    fn a_file_with_no_message_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.jsonl");
        std::fs::write(&path, r#"{"type":"summary","summary":"only a note"}"#).unwrap();
        assert!(parse(&path).unwrap_err().contains("no messages"));
        let broken = dir.path().join("b.jsonl");
        std::fs::write(&broken, "garbage\n").unwrap();
        assert!(parse(&broken).unwrap_err().contains("not readable"));
    }
}
