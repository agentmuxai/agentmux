// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Antigravity: the app's state is protobuf, which this build does not guess at, but the Antigravity CLI
//! writes a JSONL transcript of its own under `brain/<conversation>/.system_generated/logs/`. That
//! transcript is what is read; with no transcript the conversation is counted and listed as partial.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, text_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn session_files(dir: &Path, out: &mut Vec<PathBuf>) {
    transcripts(dir, out, 0);
}

/// A conversation's transcript files, at the depth its brain folder nests them.
fn transcripts(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            transcripts(&path, out, depth + 1);
        } else {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with("transcript") && name.ends_with(".jsonl") {
                out.push(path);
            }
        }
    }
}

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let mut session = blank(Tool::Antigravity, path, conversation_id(path));
    let stats = for_each_record(path, &mut |record| read_record(&mut session, &record))?;
    if session.messages.is_empty() {
        return Err(stats
            .error
            .unwrap_or_else(|| "the transcript holds no messages this build can read".to_string()));
    }
    Ok(Parsed { sessions: vec![session], warnings: stats.report(path).into_iter().collect() })
}

/// The conversation's id: the `brain/<id>` folder above the transcript, else the file's own name.
fn conversation_id(path: &Path) -> String {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.file_name().and_then(|n| n.to_str()) == Some("brain") {
            if let Some(conversation) = path
                .strip_prefix(d)
                .ok()
                .and_then(|rest| rest.iter().next())
                .and_then(|s| s.to_str())
            {
                return conversation.to_string();
            }
        }
        dir = d.parent();
    }
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("conversation")
        .to_string()
}

/// One transcript record. The CLI stamps who produced it in `source` and what it was in `type`; the text,
/// when there is any, is `content`. A tool step's own record is kept as a tool message, and anything this
/// build does not know is left out rather than guessed at.
fn read_record(session: &mut Session, record: &Value) {
    let source = record.get("source").and_then(Value::as_str).unwrap_or("");
    let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
    let role = match (source, kind) {
        ("USER_EXPLICIT", _) | (_, "USER_INPUT") => Role::User,
        ("MODEL", _) | (_, "PLANNER_RESPONSE") => Role::Assistant,
        ("SYSTEM" | "SYSTEM_SDK", _) => Role::System,
        (_, "SYSTEM_MESSAGE" | "ERROR_MESSAGE" | "CHECKPOINT" | "CONVERSATION_HISTORY") => Role::System,
        (_, "RUN_COMMAND" | "VIEW_FILE" | "CODE_ACTION" | "LIST_DIRECTORY" | "SEARCH_WEB" | "INVOKE_SUBAGENT" | "GENERIC") => Role::Tool,
        _ => return,
    };
    let tool = record
        .get("tool_calls")
        .and_then(Value::as_array)
        .and_then(|calls| calls.first())
        .and_then(|call| call.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let content = record.get("content").unwrap_or(&Value::Null);
    let at = ms_of(record.get("created_at")).or_else(|| ms_of(record.get("timestamp")));
    push(session, role, text_of(content), tool, at);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRANSCRIPT: &str = concat!(
        r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","content":"fix the build","created_at":"2026-08-01T10:00:00.000Z"}"#,
        "\n",
        r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"done","model":"m","tool_calls":[],"created_at":"2026-08-01T10:00:05.000Z"}"#,
        "\n",
        r#"{"step_index":2,"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","created_at":"2026-08-01T10:00:06.000Z"}"#,
        "\n"
    );

    #[test]
    fn the_clis_transcript_is_read_and_the_conversation_named() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir
            .path()
            .join("brain")
            .join("conv-7")
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript_full.jsonl"), TRANSCRIPT).unwrap();
        let mut files = Vec::new();
        session_files(dir.path(), &mut files);
        assert_eq!(files.len(), 1, "one conversation, one transcript");
        let s = &parse(&files[0]).unwrap().sessions[0];
        assert_eq!(s.session_id, "conv-7");
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].role, s.messages[1].text.as_str()), (Role::User, "done"));
    }

    #[test]
    fn a_transcript_with_no_readable_message_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        std::fs::write(&path, "{\"event\":\"start\"}\n").unwrap();
        assert!(parse(&path).unwrap_err().contains("no messages"));
    }
}
