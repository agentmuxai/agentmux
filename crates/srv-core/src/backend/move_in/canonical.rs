// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An imported session in the shape the history store already reads (§7.1, §7.2): one NDJSON record per
//! message, `type` and `message.content` as the store's own provider copy uses them, so the history view,
//! its searches, its kinds counter and the framer work on an imported session without a second reader.
//!
//! This is the derived, text-only record; the source file is not copied and stays where the tool kept it, so
//! provider-specific fields that the canonical form does not carry (for example a tool call's arguments) are
//! not in the store. The hash is the session's identity for dedupe, and `amx.source` stamps which tool, file
//! and session it came from, so an imported line can never be taken for one of the agent's own turns.

use serde_json::{json, Value};

use super::session::{Message, Role, Session};

/// The `amx.source` version a session's lines are stamped with. Claude Code's moved to 2 when its tool results,
/// summaries and command notes stopped being written as the person's own lines.
fn source_version(tool: &str) -> u32 {
    if tool == "claude_code" {
        2
    } else {
        1
    }
}

/// Whether a stored line's source stamp says its `user` lines are the person's own. A Claude Code import written at
/// version 1 put tool output in them, so none of its `user` lines is read as the person's until it is imported again.
pub fn user_lines_are_the_persons(tool: &str, version: u64) -> bool {
    !(tool == "claude_code" && version < 2)
}

/// A session as the store's line format: one JSON object per line, each ending in a newline (the last line
/// too, as every append does).
pub fn ndjson(session: &Session) -> Vec<u8> {
    let mut out = String::new();
    for line in lines(session) {
        out.push_str(&line);
        out.push('\n');
    }
    out.into_bytes()
}

/// The session's records, without their newlines.
pub fn lines(session: &Session) -> Vec<String> {
    let mut out = Vec::new();
    let mut tool_id: Option<String> = None;
    for (index, message) in session.messages.iter().enumerate() {
        let at = message.at_ms;
        match message.role {
            Role::System => out.push(record("system", session, json!({ "role": "system", "content": message.text }), at)),
            Role::User => out.push(record("user", session, json!({ "role": "user", "content": message.text }), at)),
            Role::Assistant => {
                let mut blocks: Vec<Value> = Vec::new();
                if !message.text.is_empty() {
                    blocks.push(json!({ "type": "text", "text": message.text }));
                }
                if let Some(tool) = &message.tool {
                    let id = format!("tool-{index}");
                    blocks.push(json!({ "type": "tool_use", "id": id, "name": tool }));
                    tool_id = Some(id);
                }
                out.push(record("assistant", session, json!({ "role": "assistant", "content": blocks }), at));
            }
            Role::Tool => {
                let id = tool_id.clone().unwrap_or_else(|| format!("tool-{index}"));
                let blocks = json!([{ "type": "tool_result", "tool_use_id": id, "content": message.text }]);
                out.push(record("user", session, json!({ "role": "user", "content": blocks }), at));
            }
        }
    }
    out
}

/// One stored record: the store's `type`/`message` shape, the source stamp, the folder and a time when the
/// source gave one.
fn record(kind: &str, session: &Session, message: Value, at_ms: Option<i64>) -> String {
    let mut record = json!({
        "type": kind,
        "session_id": session.session_id,
        "cwd": session.cwd,
        "amx": {
            "source": {
                "tool": session.tool,
                "path": session.path,
                "session": session.session_id,
                "version": source_version(&session.tool)
            }
        },
        "message": message,
    });
    if let Some(at) = at_ms.and_then(iso) {
        record["timestamp"] = json!(at);
    }
    record.to_string()
}

/// Unix milliseconds as the RFC 3339 form the store's lines use.
fn iso(ms: i64) -> Option<String> {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// A message as the canonical line it is written as, for the tests and the report.
pub fn one(message: &Message, session: &Session) -> String {
    let single = Session { messages: vec![message.clone()], ..session.clone() };
    lines(&single).into_iter().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(messages: Vec<Message>) -> Session {
        Session {
            tool: "claude_code".into(),
            session_id: "s1".into(),
            path: "/h/s1.jsonl".into(),
            cwd: Some("/work/site".into()),
            started_ms: None,
            ended_ms: None,
            messages,
            bytes: 1,
            dropped_messages: 0,
        }
    }

    fn m(role: Role, text: &str, tool: Option<&str>, at: Option<i64>) -> Message {
        Message { role, text: text.into(), tool: tool.map(str::to_string), at_ms: at }
    }

    #[test]
    fn a_session_becomes_the_stores_own_record_shape() {
        let s = session(vec![
            m(Role::User, "why is it slow?", None, Some(1_796_119_200_000)),
            m(Role::Assistant, "an index is missing", Some("Bash"), Some(1_796_119_201_000)),
            m(Role::Tool, "ok", None, Some(1_796_119_202_000)),
        ]);
        let text = String::from_utf8(ndjson(&s)).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["type"], "user");
        assert_eq!(lines[0]["message"]["content"], "why is it slow?");
        assert_eq!(lines[0]["timestamp"], "2026-12-01T10:00:00.000Z");
        assert_eq!(lines[0]["amx"]["source"]["tool"], "claude_code");
        assert_eq!(lines[0]["cwd"], "/work/site");
        assert_eq!(lines[1]["type"], "assistant");
        assert_eq!(lines[1]["message"]["content"][1]["type"], "tool_use");
        assert_eq!(lines[1]["message"]["content"][1]["name"], "Bash");
        // The tool result is a user-shaped line with the tool call's own id.
        assert_eq!(lines[2]["type"], "user");
        assert_eq!(lines[2]["message"]["content"][0]["type"], "tool_result");
        assert_eq!(lines[2]["message"]["content"][0]["tool_use_id"], "tool-1");
    }

    #[test]
    fn the_result_carries_the_id_of_the_call_before_it() {
        let s = session(vec![
            m(Role::Assistant, "run it", Some("Shell"), None),
            m(Role::Tool, "done", None, None),
            m(Role::Assistant, "re-run", Some("Read"), None),
            m(Role::Tool, "contents", None, None),
        ]);
        let lines = lines(&s);
        let field = |want: &str, key: &str| -> Vec<String> {
            lines
                .iter()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter_map(|v| {
                    let blocks = v.pointer("/message/content")?.as_array()?.clone();
                    blocks.iter().find(|b| b.get("type").and_then(Value::as_str) == Some(want))?.get(key).and_then(Value::as_str).map(str::to_string)
                })
                .collect()
        };
        assert_eq!(field("tool_use", "id"), vec!["tool-0", "tool-2"]);
        assert_eq!(field("tool_result", "tool_use_id"), vec!["tool-0", "tool-2"]);
    }

    #[test]
    fn a_unicode_timestamp_is_optional_and_a_text_only_assistant_has_one_block() {
        let s = session(vec![m(Role::Assistant, "hello", None, None)]);
        let v: Value = serde_json::from_str(&lines(&s)[0]).unwrap();
        assert!(v.get("timestamp").is_none());
        assert_eq!(v["message"]["content"].as_array().unwrap().len(), 1);
        assert_eq!(v["message"]["content"][0]["type"], "text");
    }
}
