// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The digest of a conversation that is not Claude's stream-json: the same entries (`[user] …`, `[assistant] …`,
//! `[tool] Name`, `[error] …`, oldest first), read from the lines each other harness writes into the agent's record.
//!
//! The record's lines have a few shapes, and each is told apart by the line itself, not by the pane's format name, so a
//! harness that borrows another's wire is read the same:
//! - the pane's own message, written for every harness: `{"type":"user","message":{"content":"…"}}`;
//! - ACP and Muse: JSON-RPC `session/update` notifications (`agent_message_chunk`, `tool_call`, `tool_call_update`) and the
//!   answer to the prompt (`result.stopReason`);
//! - Codex's app server and Muse's session protocol: `item/completed` for a message or a tool (the item's `type`, or
//!   Muse's `kind`), `turn/completed`; Muse's carry `jsonrpc` too, so a notification with a method other than
//!   `session/update` is read this way, not as ACP;
//! - Codex's exec stream: the same items as `item.completed` with snake_case types, and `turn.completed`, `turn.failed`;
//! - Gemini's stream: `message` with a role (in deltas), `tool_use`, `tool_result`, `result`.
//!
//! Reasoning is left out, as it is for Claude. A line that is not JSON (a window that starts mid-line) is skipped.

use serde_json::Value;

/// The output formats a pane records for the harnesses read here (Claude's, which `digest::reads_output_format` names,
/// are read by the main extractor).
pub fn neutral_format(agent_output_format: &str) -> bool {
    matches!(agent_output_format, "codex-json" | "gemini-json" | "acp" | "opencode-acp" | "msp")
}

/// How much of a tool's name or an error is kept.
const NAME_MAX_CHARS: usize = 80;
const ERROR_MAX_CHARS: usize = 120;

/// The entries in `lines` (oldest first), one per message, tool call and error.
pub(crate) fn extract_neutral_parts(lines: &[&str]) -> Vec<String> {
    let mut reader = Reader::default();
    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
        reader.read(&value);
    }
    reader.finish()
}

#[derive(Default)]
struct Reader {
    parts: Vec<String>,
    /// The assistant's reply, streamed in pieces, until something else ends it.
    reply: String,
    /// A hidden memory reinjection's turn is being read: nothing of it is shown, up to the next real message.
    hiding: bool,
}

impl Reader {
    fn read(&mut self, v: &Value) {
        if v.get("type").and_then(Value::as_str) == Some("user") {
            return self.user(v);
        }
        if self.hiding {
            return;
        }
        if let Some(method) = v.get("method").and_then(Value::as_str) {
            return if method == "session/update" { self.json_rpc(v) } else { self.codex(method, v) };
        }
        // A JSON-RPC answer to a request: the end of a prompt, or an error.
        if v.get("jsonrpc").is_some() {
            return self.json_rpc(v);
        }
        match v.get("type").and_then(Value::as_str) {
            Some("item.completed") => {
                if let Some(item) = v.get("item") {
                    self.item(item);
                }
            }
            Some("turn.completed") => self.flush(),
            Some("turn.failed") => {
                self.flush();
                self.error(v.pointer("/error/message").and_then(Value::as_str).unwrap_or("the turn failed"));
            }
            _ => self.gemini(v),
        }
    }

    /// The pane's own message: a string, or blocks of text.
    fn user(&mut self, v: &Value) {
        let content = v.pointer("/message/content");
        let text = match content {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string(),
            _ => String::new(),
        };
        if text.is_empty() {
            return;
        }
        self.flush();
        if super::digest::is_hidden_reinjection_text(&text) {
            self.hiding = true;
            return;
        }
        self.hiding = false;
        // A catch-up turn's input is AgentMux's, but its reply is read.
        if crate::backend::memory::delivery::is_catch_up_text(&text) {
            return;
        }
        self.parts.push(format!("[user] {text}"));
    }

    fn json_rpc(&mut self, v: &Value) {
        if v.get("method").and_then(Value::as_str) == Some("session/update") {
            let Some(update) = v.pointer("/params/update") else { return };
            match update.get("sessionUpdate").and_then(Value::as_str) {
                Some("agent_message_chunk") => {
                    if update.pointer("/content/type").and_then(Value::as_str) == Some("text") {
                        if let Some(text) = update.pointer("/content/text").and_then(Value::as_str) {
                            self.reply.push_str(text);
                        }
                    }
                }
                Some("tool_call") => {
                    self.flush();
                    let name = ["title", "kind"].iter().find_map(|k| update.get(*k).and_then(Value::as_str)).unwrap_or("tool");
                    self.tool(name);
                }
                Some("tool_call_update") if update.get("status").and_then(Value::as_str) == Some("failed") => {
                    self.flush();
                    self.parts.push("[error] a tool call failed".to_string());
                }
                _ => {}
            }
            return;
        }
        // The answer to the prompt ends the reply; an error answer says why it ended.
        if v.pointer("/result/stopReason").is_some() {
            self.flush();
        } else if let Some(message) = v.pointer("/error/message").and_then(Value::as_str) {
            self.flush();
            self.error(message);
        }
    }

    fn codex(&mut self, method: &str, v: &Value) {
        match method {
            "item/completed" => {
                if let Some(item) = v.pointer("/params/item") {
                    self.item(item);
                }
            }
            "turn/completed" => {
                self.flush();
                // Codex says it in the turn; Muse in the notification's own `error`.
                let failed = v.pointer("/params/turn/status").and_then(Value::as_str) == Some("failed");
                let error = v.pointer("/params/turn/error").or_else(|| v.pointer("/params/error")).filter(|e| e.is_object());
                if failed || error.is_some() {
                    let message = error.and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("the turn failed");
                    self.error(message);
                }
            }
            _ => {}
        }
    }

    /// A finished item of Codex's or Muse's transcript: a message, or a tool. The kind is the item's `type` (Codex) or
    /// `kind` (Muse); the exec stream spells them in snake_case.
    fn item(&mut self, item: &Value) {
        let kind = ["type", "kind"].iter().find_map(|k| item.get(*k).and_then(Value::as_str)).unwrap_or("");
        match kind {
            "agentMessage" | "agent_message" => {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    self.reply.clear();
                    self.reply.push_str(text);
                    self.flush();
                }
            }
            // An assistant message in blocks, as the exec stream can write one.
            "message" if item.get("role").and_then(Value::as_str) == Some("assistant") => {
                let text: Vec<&str> = item.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(|b| b.get("text").and_then(Value::as_str)).collect();
                self.reply.clear();
                self.reply.push_str(&text.join("\n"));
                self.flush();
            }
            // The user's message is the pane's own line; reasoning is not shown.
            "userMessage" | "user_message" | "message" | "reasoning" | "" => {}
            "mcpToolCall" | "mcp_tool_call" | "dynamicToolCall" | "toolCall" => {
                self.flush();
                let name = item.get("tool").and_then(Value::as_str).unwrap_or("tool");
                self.tool(name);
            }
            other => {
                self.flush();
                self.tool(other);
            }
        }
    }

    fn gemini(&mut self, v: &Value) {
        match v.get("type").and_then(Value::as_str) {
            Some("message") if v.get("role").and_then(Value::as_str) == Some("assistant") => {
                if let Some(text) = v.get("content").and_then(Value::as_str) {
                    self.reply.push_str(text);
                }
            }
            Some("tool_use") => {
                self.flush();
                let name = v.get("tool_name").and_then(Value::as_str).unwrap_or("tool");
                self.tool(name);
            }
            Some("tool_result") if v.get("status").and_then(Value::as_str) == Some("error") => {
                self.flush();
                self.parts.push("[error] a tool call failed".to_string());
            }
            Some("result") => self.flush(),
            Some("error") => {
                self.flush();
                let message = v.get("message").and_then(Value::as_str).unwrap_or("an error");
                self.error(message);
            }
            _ => {}
        }
    }

    fn tool(&mut self, name: &str) {
        let name: String = name.lines().next().unwrap_or("").trim().chars().take(NAME_MAX_CHARS).collect();
        self.parts.push(format!("[tool] {}", if name.is_empty() { "tool" } else { &name }));
    }

    fn error(&mut self, message: &str) {
        let message: String = message.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(ERROR_MAX_CHARS).collect();
        self.parts.push(format!("[error] {message}"));
    }

    fn flush(&mut self) {
        let text = self.reply.trim();
        if !text.is_empty() {
            self.parts.push(format!("[assistant] {text}"));
        }
        self.reply.clear();
    }

    fn finish(mut self) -> Vec<String> {
        self.flush();
        self.parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lines(values: Vec<Value>) -> Vec<String> {
        values.into_iter().map(|v| v.to_string()).collect()
    }

    fn parts(values: Vec<Value>) -> Vec<String> {
        let owned = lines(values);
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        extract_neutral_parts(&refs)
    }

    fn user(text: &str) -> Value {
        json!({ "type": "user", "message": { "role": "user", "content": text } })
    }

    fn update(u: Value) -> Value {
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": u } })
    }

    #[test]
    fn an_acp_turn_reads_as_a_message_a_tool_and_the_reply_joined_from_its_chunks() {
        let got = parts(vec![
            user("fix it"),
            update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "thinking" } })),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reading " } })),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "the file." } })),
            update(json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "read src/main.rs", "status": "pending" })),
            update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed" })),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done." } })),
            json!({ "jsonrpc": "2.0", "id": 4, "result": { "stopReason": "end_turn" } }),
        ]);
        assert_eq!(got, vec!["[user] fix it", "[assistant] Reading the file.", "[tool] read src/main.rs", "[assistant] Done."]);
    }

    #[test]
    fn a_failed_tool_call_and_an_error_answer_are_errors() {
        let got = parts(vec![
            user("go"),
            update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "failed" })),
            json!({ "jsonrpc": "2.0", "id": 4, "error": { "code": -32603, "message": "quota\nreached" } }),
        ]);
        assert_eq!(got, vec!["[user] go", "[error] a tool call failed", "[error] quota reached"]);
    }

    #[test]
    fn a_codex_turn_reads_its_completed_items_and_not_the_deltas() {
        let got = parts(vec![
            user("fix it"),
            json!({ "method": "turn/started", "params": { "turn": { "id": "u1" } } }),
            json!({ "method": "item/agentMessage/delta", "params": { "itemId": "i1", "delta": "an ans" } }),
            json!({ "method": "item/completed", "params": { "item": { "id": "i0", "type": "commandExecution", "command": "ls" } } }),
            json!({ "method": "item/completed", "params": { "item": { "id": "i1", "type": "agentMessage", "text": "an answer" } } }),
            json!({ "method": "item/completed", "params": { "item": { "id": "i2", "type": "reasoning" } } }),
            json!({ "method": "turn/completed", "params": { "turn": { "id": "u1", "status": "completed" } } }),
        ]);
        assert_eq!(got, vec!["[user] fix it", "[tool] commandExecution", "[assistant] an answer"]);
        let failed = parts(vec![json!({ "method": "turn/completed", "params": { "turn": { "id": "u1", "status": "failed", "error": { "message": "boom" } } } })]);
        assert_eq!(failed, vec!["[error] boom"]);
    }

    #[test]
    fn a_muse_turn_is_read_by_its_kind_though_its_lines_are_json_rpc() {
        let note = |method: &str, item: Value| json!({ "jsonrpc": "2.0", "method": method, "params": { "item": item } });
        let got = parts(vec![
            user("fix it"),
            note("item/completed", json!({ "itemId": "i0", "kind": "toolCall", "tool": "read_file", "args": "{}" })),
            note("item/completed", json!({ "itemId": "i1", "kind": "agentMessage", "text": "an answer" })),
            note("item/completed", json!({ "itemId": "i2", "kind": "reasoning" })),
            json!({ "jsonrpc": "2.0", "method": "turn/completed", "params": { "error": { "message": "boom" } } }),
        ]);
        assert_eq!(got, vec!["[user] fix it", "[tool] read_file", "[assistant] an answer", "[error] boom"]);
    }

    #[test]
    fn a_codex_exec_turn_reads_its_dotted_items() {
        let got = parts(vec![
            user("fix it"),
            json!({ "type": "item.started", "item": { "id": "c1", "type": "command_execution", "command": "ls" } }),
            json!({ "type": "item.completed", "item": { "id": "c1", "type": "command_execution", "command": "ls" } }),
            json!({ "type": "item.completed", "item": { "id": "m1", "type": "agent_message", "text": "an answer" } }),
            json!({ "type": "item.completed", "item": { "id": "m2", "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "more" }] } }),
            json!({ "type": "item.completed", "item": { "id": "u1", "type": "message", "role": "user", "content": [] } }),
            json!({ "type": "turn.completed", "usage": { "input_tokens": 3 } }),
            json!({ "type": "turn.failed", "error": { "message": "quota exceeded" } }),
        ]);
        assert_eq!(got, vec!["[user] fix it", "[tool] command_execution", "[assistant] an answer", "[assistant] more", "[error] quota exceeded"]);
    }

    #[test]
    fn a_gemini_turn_joins_its_deltas_and_ends_at_the_result() {
        let got = parts(vec![
            json!({ "type": "init", "session_id": "g" }),
            user("fix it"),
            json!({ "type": "message", "role": "assistant", "content": "an ans", "delta": true }),
            json!({ "type": "message", "role": "assistant", "content": "wer", "delta": true }),
            json!({ "type": "tool_use", "tool_name": "run_shell_command" }),
            json!({ "type": "tool_result", "status": "error" }),
            json!({ "type": "result", "status": "success" }),
        ]);
        assert_eq!(got, vec!["[user] fix it", "[assistant] an answer", "[tool] run_shell_command", "[error] a tool call failed"]);
    }

    #[test]
    fn a_reply_with_no_end_line_is_still_read_and_a_cut_first_line_is_skipped() {
        let owned = vec![
            r#"ent_message_chunk","content":{"type":"text","text":"cut"}}}}"#.to_string(),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Half a reply" } })).to_string(),
        ];
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        assert_eq!(extract_neutral_parts(&refs), vec!["[assistant] Half a reply"]);
    }

    #[test]
    fn a_hidden_reinjection_turn_and_its_reply_are_not_shown() {
        let hidden = format!("<system-reminder>{}", crate::backend::memory::delivery::REINJECTION_SIGNATURE);
        let got = parts(vec![
            user("real question"),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "real answer" } })),
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "stopReason": "end_turn" } }),
            user(&hidden),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "secret memory reply" } })),
            json!({ "jsonrpc": "2.0", "id": 2, "result": { "stopReason": "end_turn" } }),
        ]);
        assert_eq!(got, vec!["[user] real question", "[assistant] real answer"]);
    }

    #[test]
    fn the_neutral_formats_are_the_non_claude_harnesses() {
        for f in ["codex-json", "gemini-json", "acp", "opencode-acp", "msp"] {
            assert!(neutral_format(f), "{f}");
        }
        for f in ["", "claude-stream-json", "raw", "kimi-stream-json"] {
            assert!(!neutral_format(f), "{f}");
        }
    }
}
