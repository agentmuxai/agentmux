// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! GitHub Copilot CLI's session data: `~/.copilot/session-state/<session>/`, one directory per session.
//! Its complete record is `events.jsonl`: one JSON event per line, starting with `session.start` and then
//! `user.message` prompts, `assistant.message` replies (with `toolRequests`), and `tool.execution_complete`
//! results. `workspace.yaml` is rewritten in place and `~/.copilot/session-store.db` is only a search
//! index, so neither is read here (§6.3). The event format is versioned in `session.start.data.version`;
//! a directory without `events.jsonl` (a pruned transcript) or a version this build does not know is
//! refused with its reason rather than guessed at.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, text_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

/// The event format version this build reads (`session.start.data.version`).
const FORMAT_VERSION: i64 = 1;

pub fn session_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        // `.session-operation-locks` and other hidden state directories are not sessions.
        if path.is_dir() && !name.to_string_lossy().starts_with('.') {
            out.push(path);
        }
    }
}

pub fn parse(dir: &Path) -> Result<Parsed, String> {
    let events = dir.join("events.jsonl");
    if !events.is_file() {
        return Err(
            "no events.jsonl in this session directory (the transcript is gone or the session recorded no events)".to_string(),
        );
    }
    let dir_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("session");
    let mut session = blank(Tool::Copilot, dir, dir_name.to_string());
    // The transcript is the record that was read; scratch folders beside it are not part of the session.
    session.bytes = std::fs::metadata(&events).map(|m| m.len()).unwrap_or(0);
    let mut tool_names: HashMap<String, String> = HashMap::new();
    let mut version_error: Option<String> = None;
    let stats = for_each_record(&events, &mut |event| {
        if version_error.is_none() {
            read(&mut session, &mut tool_names, &event, &mut version_error);
        }
    })?;
    if let Some(reason) = version_error {
        return Err(reason);
    }
    if session.messages.is_empty() {
        return Err("no messages in this Copilot session".to_string());
    }
    Ok(Parsed { sessions: vec![session], warnings: stats.report(&events).into_iter().collect() })
}

/// One event: the session header, a user or assistant message, or a tool call or its result. Lifecycle,
/// harness instructions, usage and reasoning records carry no conversation text and are left out.
fn read(session: &mut Session, tools: &mut HashMap<String, String>, event: &Value, version_error: &mut Option<String>) {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    let data = event.get("data").unwrap_or(&Value::Null);
    let at = ms_of(event.get("timestamp"));
    match kind {
        "session.start" => {
            if let Some(version) = data.get("version").and_then(Value::as_i64) {
                if version != FORMAT_VERSION {
                    *version_error = Some(format!(
                        "Copilot session format version {version} is not one this build reads (it reads version {FORMAT_VERSION})"
                    ));
                    return;
                }
            }
            if let Some(id) = data.get("sessionId").and_then(Value::as_str) {
                session.session_id = id.to_string();
            }
            if let Some(cwd) = data.pointer("/context/cwd").and_then(Value::as_str) {
                session.cwd = Some(cwd.to_string());
            }
            session.started_ms = ms_of(data.get("startTime")).or(at);
        }
        "session.resume" => {
            if session.cwd.is_none() {
                if let Some(cwd) = data.pointer("/context/cwd").and_then(Value::as_str) {
                    session.cwd = Some(cwd.to_string());
                }
            }
        }
        "user.message" => {
            // A prompt the person typed (or another session / a sub-agent sent): runtime notices and harness
            // injections (autopilot, system, skill-*) are not the conversation.
            let source = data.get("source").and_then(Value::as_str).unwrap_or("");
            let typed = source.is_empty() || source == "user" || source.starts_with("agent-");
            let content = data.get("content").and_then(Value::as_str).unwrap_or("");
            if typed && !is_runtime_notice(content) {
                push(session, Role::User, content.to_string(), None, at);
            }
        }
        "assistant.message" => {
            let requests = data.get("toolRequests").and_then(Value::as_array);
            let mut calls: Vec<String> = Vec::new();
            if let Some(requests) = requests {
                for request in requests {
                    let Some(name) = request.get("name").and_then(Value::as_str) else { continue };
                    if let Some(call_id) = request.get("toolCallId").and_then(Value::as_str) {
                        tools.insert(call_id.to_string(), name.to_string());
                    }
                    calls.push(name.to_string());
                }
            }
            // The visible text and the first call share one assistant message, like Claude's content blocks;
            // extra parallel calls follow as their own tool-name messages. Empty streaming placeholders add nothing.
            let content = data.get("content").and_then(Value::as_str).unwrap_or("");
            let mut calls = calls.into_iter();
            if !content.is_empty() {
                push(session, Role::Assistant, content.to_string(), calls.next(), at);
            }
            for name in calls {
                push(session, Role::Assistant, String::new(), Some(name), at);
            }
        }
        "tool.execution_complete" => {
            let call_id = data.get("toolCallId").and_then(Value::as_str).unwrap_or("");
            let name = data
                .get("toolName")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| tools.get(call_id).cloned());
            let success = data.get("success").and_then(Value::as_bool).unwrap_or(false);
            let text = if success {
                result_text(data.get("result").unwrap_or(&Value::Null))
            } else {
                data.pointer("/error/message").and_then(Value::as_str).map(str::to_string).unwrap_or_default()
            };
            push(session, Role::Tool, text, name, at);
        }
        "tool.user_requested" => {
            // A `!` command the person ran themselves: the request is their turn, and its output arrives
            // in the matching `tool.execution_complete`.
            let name = data.get("toolName").and_then(Value::as_str).map(str::to_string);
            if let (Some(call_id), Some(name)) = (data.get("toolCallId").and_then(Value::as_str), &name) {
                tools.insert(call_id.to_string(), name.clone());
            }
            let text = tool_text(data.get("arguments").unwrap_or(&Value::Null));
            push(session, Role::User, text, name, at);
        }
        "session.shutdown" => {
            if let Some(at) = at {
                session.ended_ms = Some(session.ended_ms.map_or(at, |ended| ended.max(at)));
            }
        }
        _ => {}
    }
}

/// A runtime notice wrapped end to end in `<system_notification>` tags: not something the person typed.
fn is_runtime_notice(content: &str) -> bool {
    let trimmed = content.trim();
    trimmed.starts_with("<system_notification>") && trimmed.ends_with("</system_notification>")
}

/// A tool result's text: `result.content` (a string, or content blocks), or the error message when the tool
/// failed.
fn result_text(result: &Value) -> String {
    match result.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(_)) => text_of(result.get("content").unwrap_or(&Value::Null)),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The text of a tool's arguments: the command for a shell call, its intent, or the arguments as written.
fn tool_text(arguments: &Value) -> String {
    match arguments {
        Value::String(text) => text.clone(),
        _ => arguments
            .get("command")
            .or_else(|| arguments.get("intent"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| arguments.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENTS: &str = concat!(
        r#"{"type":"session.start","data":{"sessionId":"c1","version":1,"producer":"copilot-agent","copilotVersion":"1.0.122","startTime":"2026-12-14T07:02:53.758Z","context":{"cwd":"C:\\work\\api"}},"id":"e1","timestamp":"2026-12-14T07:02:53.972Z","parentId":null}"#,
        "\n",
        r#"{"type":"session.model_change","data":{"newModel":"gpt-5.6"},"id":"e2","timestamp":"2026-12-14T07:02:54.707Z","parentId":"e1"}"#,
        "\n",
        r#"{"type":"user.message","data":{"content":"why 500s"},"id":"e3","timestamp":"2026-12-14T07:02:55.630Z","parentId":"e2"}"#,
        "\n",
        r#"{"type":"assistant.turn_start","data":{"turnId":"0"},"id":"e4","timestamp":"2026-12-14T07:02:55.647Z","parentId":"e3"}"#,
        "\n",
        r#"{"type":"assistant.message","data":{"messageId":"m1","model":"gpt-5.6","content":"I will check","toolRequests":[{"toolCallId":"t1","name":"powershell","arguments":{"command":"ls"}}],"reasoningText":"private reasoning"},"id":"e5","timestamp":"2026-12-14T07:02:59.147Z","parentId":"e4"}"#,
        "\n",
        r#"{"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"powershell"},"id":"e6","timestamp":"2026-12-14T07:02:59.150Z","parentId":"e5"}"#,
        "\n",
        r#"{"type":"tool.execution_complete","data":{"toolCallId":"t1","toolName":"powershell","success":true,"result":{"content":"file.txt"}},"id":"e7","timestamp":"2026-12-14T07:03:01.000Z","parentId":"e6"}"#,
        "\n",
        r#"{"type":"assistant.message","data":{"messageId":"m2","model":"gpt-5.6","content":"it is a bug","toolRequests":[]},"id":"e8","timestamp":"2026-12-14T07:03:02.000Z","parentId":"e7"}"#,
        "\n",
        r#"{"type":"assistant.turn_end","data":{"turnId":"0"},"id":"e9","timestamp":"2026-12-14T07:03:02.010Z","parentId":"e8"}"#,
        "\n",
        r#"{"type":"session.shutdown","data":{"shutdownType":"exit"},"id":"e10","timestamp":"2026-12-14T07:03:03.000Z","parentId":"e9"}"#,
        "\n"
    );

    fn session_dir(dir: &Path, events: &str) -> PathBuf {
        let session = dir.join("c1");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("events.jsonl"), events).unwrap();
        session
    }

    #[test]
    fn a_session_reads_its_messages_id_folder_and_tool_result() {
        let dir = tempfile::tempdir().unwrap();
        let session = session_dir(dir.path(), EVENTS);
        std::fs::write(session.join("workspace.yaml"), "id: c1\n").unwrap();
        let parsed = parse(&session).unwrap();
        assert!(parsed.warnings.is_empty());
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "c1");
        assert_eq!(s.cwd.as_deref(), Some("C:\\work\\api"));
        assert_eq!(s.bytes, EVENTS.len() as u64);
        assert_eq!(s.messages.len(), 4, "{:?}", s.messages);
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "why 500s"));
        assert_eq!(s.messages[1].text, "I will check");
        assert_eq!(s.messages[1].tool.as_deref(), Some("powershell"));
        assert_eq!(s.messages[2].role, Role::Tool);
        assert_eq!(s.messages[2].text, "file.txt");
        assert_eq!(s.messages[2].tool.as_deref(), Some("powershell"));
        assert_eq!(s.messages[3].text, "it is a bug");
        // Reasoning and lifecycle records add no message.
        assert!(!s.messages.iter().any(|m| m.text.contains("private reasoning")));
        assert_eq!(s.started_ms, Some(1_797_231_773_758));
        assert_eq!(s.date_range().0, Some(1_797_231_775_630));
    }

    #[test]
    fn a_failed_tool_call_keeps_its_error_message() {
        let dir = tempfile::tempdir().unwrap();
        let events = concat!(
            r#"{"type":"session.start","data":{"sessionId":"c2","version":1,"copilotVersion":"1.0.122","startTime":"2026-12-14T07:02:53.758Z","context":{"cwd":"/w"}},"id":"e1","timestamp":"2026-12-14T07:02:53.972Z","parentId":null}"#,
            "\n",
            r#"{"type":"assistant.message","data":{"messageId":"m1","content":"","toolRequests":[{"toolCallId":"t1","name":"view","arguments":{"path":"gone.txt"}}]},"id":"e2","timestamp":"2026-12-14T07:02:59.000Z","parentId":"e1"}"#,
            "\n",
            r#"{"type":"tool.execution_complete","data":{"toolCallId":"t1","success":false,"error":{"code":"failure","message":"path does not exist"}},"id":"e3","timestamp":"2026-12-14T07:03:00.000Z","parentId":"e2"}"#,
            "\n"
        );
        let session = dir.path().join("c2");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("events.jsonl"), events).unwrap();
        let s = &parse(&session).unwrap().sessions[0];
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].role, s.messages[0].tool.as_deref()), (Role::Assistant, Some("view")));
        assert_eq!((s.messages[1].role, s.messages[1].text.as_str()), (Role::Tool, "path does not exist"));
        assert_eq!(s.messages[1].tool.as_deref(), Some("view"));
    }

    #[test]
    fn runtime_injections_and_empty_placeholders_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let events = concat!(
            r#"{"type":"session.start","data":{"sessionId":"c3","version":1,"copilotVersion":"1.0.122","startTime":"2026-12-14T07:02:53.758Z","context":{"cwd":"/w"}},"id":"e1","timestamp":"2026-12-14T07:02:53.972Z","parentId":null}"#,
            "\n",
            r#"{"type":"user.message","data":{"content":"<system_notification>background agent done</system_notification>"},"id":"e2","timestamp":"2026-12-14T07:02:54.000Z","parentId":"e1"}"#,
            "\n",
            r#"{"type":"user.message","data":{"source":"skill-review","content":"skill prompt"},"id":"e3","timestamp":"2026-12-14T07:02:54.100Z","parentId":"e2"}"#,
            "\n",
            r#"{"type":"assistant.message","data":{"messageId":"m0","content":"","toolRequests":[]},"id":"e4","timestamp":"2026-12-14T07:02:54.200Z","parentId":"e3"}"#,
            "\n",
            r#"{"type":"user.message","data":{"content":"real prompt"},"id":"e5","timestamp":"2026-12-14T07:02:55.000Z","parentId":"e4"}"#,
            "\n",
            r#"{"type":"assistant.message","data":{"messageId":"m1","content":"real reply","toolRequests":[]},"id":"e6","timestamp":"2026-12-14T07:02:56.000Z","parentId":"e5"}"#,
            "\n"
        );
        let session = dir.path().join("c3");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("events.jsonl"), events).unwrap();
        let s = &parse(&session).unwrap().sessions[0];
        assert_eq!(s.messages.len(), 2, "{:?}", s.messages);
        assert_eq!((s.messages[0].text.as_str(), s.messages[1].text.as_str()), ("real prompt", "real reply"));
    }

    #[test]
    fn a_directory_without_events_or_with_an_unknown_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(empty.join("workspace.yaml"), "id: empty\n").unwrap();
        assert!(parse(&empty).unwrap_err().contains("no events.jsonl"));
        let unknown = dir.path().join("v2");
        std::fs::create_dir_all(&unknown).unwrap();
        std::fs::write(
            unknown.join("events.jsonl"),
            r#"{"type":"session.start","data":{"sessionId":"v2","version":2,"startTime":"2026-12-14T07:02:53.758Z"},"id":"e1","timestamp":"2026-12-14T07:02:53.972Z","parentId":null}"#,
        )
        .unwrap();
        assert!(parse(&unknown).unwrap_err().contains("format version 2"));
    }

    #[test]
    fn only_session_directories_are_listed_and_hidden_locks_are_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("6c1a66f8-1111")).unwrap();
        std::fs::create_dir_all(dir.path().join(".session-operation-locks")).unwrap();
        std::fs::write(dir.path().join("not-a-session.lock"), b"").unwrap();
        let mut files = Vec::new();
        session_dirs(dir.path(), &mut files);
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("6c1a66f8-1111"));
    }
}
