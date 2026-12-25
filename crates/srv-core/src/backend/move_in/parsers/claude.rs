// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude Code's session files: one JSONL per session under `~/.claude/projects/<escaped-cwd>/`. Each line
//! is a record with a type; `user` and `assistant` carry the message, `system` the harness's own notes, and
//! `summary` lines are the tool's own compaction notes and are kept out of the message list.

use std::path::Path;

use serde_json::Value;

use super::{blank, for_each_record, ms_of, push, session_id_of, text_of, tool_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let file = session_id_of(Tool::ClaudeCode, path);
    let mut session = blank(Tool::ClaudeCode, path, file.clone());
    let stats = for_each_record(path, &mut |record| read(&mut session, &record))?;
    if session.messages.is_empty() {
        return Err(stats.error.unwrap_or_else(|| "no messages in this session file".to_string()));
    }
    // A subagent's side talk (`agent-*.jsonl`, kept beside the sessions by older versions) names its parent's
    // session: under that id it would take the parent conversation's place.
    if file.starts_with("agent-") && session.session_id != file {
        session.session_id = format!("{}-{file}", session.session_id);
    }
    Ok(Parsed { sessions: vec![session], warnings: stats.report(path).into_iter().collect() })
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
            let content = record.pointer("/message/content").unwrap_or(&Value::Null);
            if kind == "assistant" {
                push(session, Role::Assistant, text_of(content), tool_of(content), at);
            } else {
                read_user(session, record, content, at);
            }
        }
        "system" => {
            let text = text_of(record.get("content").unwrap_or(&Value::Null));
            push(session, Role::System, text, None, at);
        }
        _ => {}
    }
}

/// What Claude Code writes itself inside a `user` record: its notes about slash commands and their output, the
/// reminders and task notices it injects, and the shell lines of a `!` command (`<bash-input>` is a command the person
/// typed, and is kept as a system line too).
const TOOL_TAGS: [&str; 11] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<system-reminder>",
    "<task-notification>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
];

/// Whether one text block is the tool's own note, not the person's words.
fn is_tool_note(text: &str) -> bool {
    let text = text.trim_start();
    TOOL_TAGS.iter().any(|tag| text.starts_with(*tag))
}

/// A `user` record is not always the person's: it also carries tool results (file contents, fetched pages), Claude
/// Code's own summary of an earlier part of the session, and the notes it writes itself. Each text block is judged on
/// its own, so a reminder beside the person's words neither takes them with it nor passes as theirs. Only the person's
/// own text is `Role::User`; the rest is kept for the record and never read as their words.
fn read_user(session: &mut Session, record: &Value, content: &Value, at: Option<i64>) {
    if record.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
        push(session, Role::System, text_of(content), None, at);
        return;
    }
    let mut own: Vec<String> = Vec::new();
    let mut take = |session: &mut Session, text: String| {
        if is_tool_note(&text) {
            push(session, Role::System, text, None, at);
        } else if !text.trim().is_empty() {
            own.push(text);
        }
    };
    match content {
        Value::Array(blocks) => {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                    push(session, Role::Tool, text_of(block.get("content").unwrap_or(&Value::Null)), None, at);
                } else {
                    take(session, text_of(&Value::Array(vec![block.clone()])));
                }
            }
        }
        Value::String(text) => take(session, text.clone()),
        _ => {}
    }
    push(session, Role::User, own.join("\n"), None, at);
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
        let parsed = parse(&path).unwrap();
        assert!(parsed.warnings.is_empty(), "a clean file has no warnings");
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "s1");
        assert_eq!(s.cwd.as_deref(), Some("/work/site"));
        assert_eq!(s.messages.len(), 3, "the summary and the injected note are not messages");
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "add a test"));
        assert_eq!(s.messages[1].text, "I will");
        assert_eq!(s.messages[1].tool.as_deref(), Some("Bash"));
        assert_eq!((s.messages[2].role, s.messages[2].text.as_str()), (Role::Tool, "file.txt"));
        assert_eq!((s.started_ms, s.ended_ms), (Some(1_796_119_200_000), Some(1_796_119_209_000)));
        assert_eq!(s.bytes as usize, SESSION.len());
    }

    /// The session as the store keeps it, then what a memory pass is allowed to read of it.
    fn trusted_text_of(session: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, session).unwrap();
        let parsed = parse(&path).unwrap();
        let stored = crate::backend::move_in::canonical::lines(&parsed.sessions[0]).join("\n");
        crate::backend::move_in::dream::trusted_lines("s1", &stored).into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn a_tool_result_is_never_the_persons_words() {
        let read = trusted_text_of(SESSION);
        assert!(!read.iter().any(|t| t.contains("file.txt")), "tool output reached the text a pass reads");
        assert!(read.contains(&"add a test".to_string()));
        assert!(read.contains(&"I will".to_string()));
    }

    #[test]
    fn only_the_text_blocks_of_a_mixed_record_are_the_persons_words() {
        let mixed = concat!(
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","content":"FETCHED PAGE"},{"type":"text","text":"now do the second part"}]}}"#,
            "\n",
        );
        assert_eq!(trusted_text_of(mixed), vec!["now do the second part".to_string()]);
    }

    #[test]
    fn the_tools_own_summary_and_its_command_notes_are_not_the_persons_words() {
        let notes = concat!(
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":"my own question"}}"#,
            "\n",
            r#"{"type":"user","sessionId":"s1","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued from a summary"}}"#,
            "\n",
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
            "\n",
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":"<local-command-stdout>output</local-command-stdout>"}}"#,
            "\n",
        );
        assert_eq!(trusted_text_of(notes), vec!["my own question".to_string()]);
    }

    #[test]
    fn each_text_block_is_judged_on_its_own() {
        let own_text_then_reminder = concat!(
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":[{"type":"text","text":"fix the bug"},{"type":"text","text":"<system-reminder>be brief</system-reminder>"}]}}"#,
            "\n",
        );
        let reminder_then_own_text = concat!(
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":[{"type":"text","text":"<system-reminder>be brief</system-reminder>"},{"type":"text","text":"fix the bug"}]}}"#,
            "\n",
        );
        assert_eq!(trusted_text_of(own_text_then_reminder), vec!["fix the bug".to_string()]);
        assert_eq!(trusted_text_of(reminder_then_own_text), vec!["fix the bug".to_string()]);
    }

    #[test]
    fn the_tools_other_notes_are_system_lines_and_a_typed_shell_command_too() {
        for tag in ["system-reminder", "task-notification", "bash-input", "bash-stdout", "bash-stderr"] {
            let line = format!(
                r#"{{"type":"user","sessionId":"s1","message":{{"role":"user","content":"<{tag}>x</{tag}>"}}}}
{{"type":"user","sessionId":"s1","message":{{"role":"user","content":"my own words"}}}}
"#
            );
            assert_eq!(trusted_text_of(&line), vec!["my own words".to_string()], "{tag} is the tool's note");
        }
    }

    #[test]
    fn a_subagents_file_does_not_take_its_parents_id() {
        let dir = tempfile::tempdir().unwrap();
        let line = |text: &str, side: bool| {
            format!(r#"{{"type":"user","sessionId":"s1","isSidechain":{side},"message":{{"role":"user","content":"{text}"}}}}"#)
        };
        std::fs::write(dir.path().join("s1.jsonl"), line("my own words", false)).unwrap();
        std::fs::write(dir.path().join("agent-9f.jsonl"), line("look for the file", true)).unwrap();
        let id = |name: &str| parse(&dir.path().join(name)).unwrap().sessions[0].session_id.clone();
        assert_eq!(id("s1.jsonl"), "s1");
        assert_eq!(id("agent-9f.jsonl"), "s1-agent-9f");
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

    #[test]
    fn a_corrupt_line_between_good_ones_keeps_the_session_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let good = |text: &str| {
            format!(
                r#"{{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{{"role":"user","content":"{text}"}}}}"#
            )
        };
        let first = good("add a test");
        let corrupt = r#"{"type":"assistant","message":{"role":"assistant""#;
        let last = good("and run it");
        std::fs::write(&path, format!("{first}\n{corrupt}\n{last}\n")).unwrap();
        let parsed = parse(&path).unwrap();
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].messages.len(), 2);
        let warning = &parsed.warnings[0];
        assert_eq!((warning.parsed, warning.skipped, warning.partial), (2, 1, true));
        assert_eq!(warning.offsets, vec![(first.len() + 1) as u64]);
        assert_eq!(warning.error, None);
    }
}
