// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Codex CLI's rollouts: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl`, newer builds zstd
//! compressed. A `session_meta` record names the session and the folder, `response_item` records carry the
//! messages and the tool calls, and the other record kinds are the harness's own bookkeeping.

use std::path::Path;

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, session_id_of, text_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let mut session = blank(Tool::Codex, path, session_id_of(Tool::Codex, path));
    let stats = for_each_record(path, &mut |record| read(&mut session, &record))?;
    if session.messages.is_empty() {
        return Err(stats.error.unwrap_or_else(|| "no messages in this rollout".to_string()));
    }
    Ok(Parsed { sessions: vec![session], warnings: stats.report(path).into_iter().collect() })
}

/// One record: the session's identity and folder, a message, or a tool call or result.
fn read(session: &mut Session, record: &Value) {
    let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
    let payload = record.get("payload").unwrap_or(&Value::Null);
    let at = ms_of(record.get("timestamp"));
    match kind {
        "session_meta" => {
            // Newer builds name the session twice; `session_id` is the one the tool keeps.
            let id = payload.get("session_id").or_else(|| payload.get("id")).and_then(Value::as_str);
            if let Some(id) = id {
                session.session_id = id.to_string();
            }
            if session.cwd.is_none() {
                session.cwd = payload.get("cwd").and_then(Value::as_str).map(str::to_string);
            }
        }
        "turn_context" => {
            if session.cwd.is_none() {
                session.cwd = payload.get("cwd").and_then(Value::as_str).map(str::to_string);
            }
        }
        "response_item" => match payload.get("type").and_then(Value::as_str) {
            Some("message") => {
                let role = match payload.get("role").and_then(Value::as_str) {
                    Some("assistant") => Role::Assistant,
                    Some("user") => Role::User,
                    Some("system" | "developer") => Role::System,
                    _ => return,
                };
                push(session, role, text_of(payload.get("content").unwrap_or(&Value::Null)), None, at);
            }
            Some("function_call" | "custom_tool_call" | "local_shell_call") => {
                let name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .or_else(|| payload.get("action").and_then(|a| a.get("type")).and_then(Value::as_str))
                    .map(str::to_string);
                push(session, Role::Assistant, String::new(), name, at);
            }
            Some("function_call_output" | "custom_tool_call_output" | "local_shell_call_output") => {
                push(session, Role::Tool, text_of(payload.get("output").unwrap_or(&Value::Null)), None, at);
            }
            _ => {}
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLLOUT: &str = r#"{"timestamp":"2026-03-08T09:00:00.000Z","type":"session_meta","payload":{"id":"c0ffee","cwd":"/w/api","originator":"codex_cli"}}
{"timestamp":"2026-03-08T09:00:01.000Z","type":"turn_context","payload":{"cwd":"/w/api"}}
{"timestamp":"2026-03-08T09:00:02.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"why 500s"}]}}
{"timestamp":"2026-03-08T09:00:04.000Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}"}}
{"timestamp":"2026-03-08T09:00:05.000Z","type":"response_item","payload":{"type":"function_call_output","output":"boom"}}
{"timestamp":"2026-03-08T09:00:06.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"a bug"}]}}
{"timestamp":"2026-03-08T09:00:07.000Z","type":"event_msg","payload":{"type":"token_count"}}
"#;

    #[test]
    fn a_rollout_reads_its_id_folder_and_messages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-2026-03-08T09-00-00-c0ffee.jsonl");
        std::fs::write(&path, ROLLOUT).unwrap();
        let parsed = parse(&path).unwrap();
        assert!(parsed.warnings.is_empty());
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "c0ffee");
        assert_eq!(s.cwd.as_deref(), Some("/w/api"));
        assert_eq!(s.messages.len(), 4, "{:?}", s.messages);
        assert_eq!(s.messages[1].tool.as_deref(), Some("shell"));
        assert_eq!(s.messages[2].role, Role::Tool);
        assert_eq!(s.messages[3].text, "a bug");
    }

    #[test]
    fn a_zstd_rollout_is_read_through_the_compression() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-x.jsonl.zst");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = zstd::stream::write::Encoder::new(file, 3).unwrap();
        std::io::Write::write_all(&mut encoder, ROLLOUT.as_bytes()).unwrap();
        encoder.finish().unwrap();
        assert_eq!(parse(&path).unwrap().sessions[0].messages.len(), 4);
    }

    #[test]
    fn a_truncated_last_line_keeps_the_complete_records_and_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-truncated.jsonl");
        let truncated = r#"{"timestamp":"2026-03-08T09:00:08.000Z","type":"response_item","payload":{"type":"message""#;
        std::fs::write(&path, format!("{ROLLOUT}{truncated}")).unwrap();
        let parsed = parse(&path).unwrap();
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "c0ffee", "the complete session_meta record still names the session");
        assert_eq!(s.messages.len(), 4, "every complete record is kept");
        let warning = &parsed.warnings[0];
        assert_eq!((warning.parsed, warning.skipped, warning.partial), (7, 1, true));
        assert_eq!(warning.offsets, vec![ROLLOUT.len() as u64]);
        assert_eq!(warning.error, None);
    }
}
