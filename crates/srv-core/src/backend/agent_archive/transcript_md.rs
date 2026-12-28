// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The conversation as one readable file (`history/transcript.md`): what an agent that cannot resume the old thread
//! reads to know what was said (spec section 7.3). It reads the compact form line by line and keeps the words of
//! the person and of the agent. A tool call is one short line naming the tool; a tool's output is a note of how long
//! it was, because the output is in the conversation files and a fresh thread needs the decisions, not the logs.

use serde_json::Value;

use crate::backend::reactive::held_notes;

/// The most of one text the file keeps, so one huge paste cannot be most of it.
const MAX_TEXT_CHARS: usize = 20_000;
/// The most of a tool call's input shown on its line.
const MAX_INPUT_CHARS: usize = 160;

/// Renders `compact` (newline-delimited JSON, one message per line) under `title`. A line that is not JSON, or has a
/// shape this does not know, is skipped.
pub fn render(title: &str, compact: &str) -> String {
    let mut out = format!("# {title}\n");
    for line in compact.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("type").and_then(Value::as_str) {
            Some("user") => user(&v, &mut out),
            Some("assistant") => assistant(&v, &mut out),
            _ => {}
        }
    }
    out
}

fn user(v: &Value, out: &mut String) {
    let content = &v["message"]["content"];
    let mut text = String::new();
    let mut results = 0usize;
    match content {
        Value::String(s) => text.push_str(s),
        Value::Array(blocks) => {
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                    Some("tool_result") => results += 1,
                    _ => {}
                }
            }
        }
        _ => {}
    }
    if !text.trim().is_empty() {
        let who = sender(v, &text);
        // What AgentMux added after the person's own words is not theirs.
        let text = if who == PERSON { held_notes::strip_attached(&text).to_string() } else { text };
        section(out, who, &text);
    } else if results > 0 {
        out.push_str(&format!("\n_{results} tool result{} not shown_\n", if results == 1 { "" } else { "s" }));
    }
}

/// The heading of the person's own words.
const PERSON: &str = "Person";
/// The heading where nothing says whose words these are.
const UNKNOWN_SENDER: &str = "Sent to the agent";

/// Whose words a user line holds: by the origin srv recorded on it, and for a line with none by the mark it starts
/// with. Only a recorded origin makes it the person's, so another agent's words are never read as theirs.
fn sender(v: &Value, said: &str) -> &'static str {
    // Words written with no key to sign them keep only the mark that confines them: they are not the person's.
    if v["amx"]["restricted"] == true {
        return UNKNOWN_SENDER;
    }
    match v["amx"]["origin"]["kind"].as_str() {
        Some("user" | "broadcast") => PERSON,
        Some("agent") => "Another agent",
        Some("service") => "A service",
        Some("schedule") => "A schedule",
        Some("task") => "A background task",
        Some("supervisor" | "system") => "AgentMux",
        Some(_) => UNKNOWN_SENDER,
        None if said.starts_with("[JEKT:") || said.starts_with("[KANBAN:") => "Another agent",
        None if said.starts_with("[AgentMux] ") => "AgentMux",
        None => UNKNOWN_SENDER,
    }
}

fn assistant(v: &Value, out: &mut String) {
    let interrupted = v.get("interrupted").and_then(Value::as_bool).unwrap_or(false);
    let Some(blocks) = v["message"]["content"].as_array() else { return };
    let mut text = String::new();
    let mut tools: Vec<String> = Vec::new();
    for b in blocks {
        match b.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                }
            }
            Some("tool_use") => tools.push(tool_line(b)),
            _ => {}
        }
    }
    if !text.trim().is_empty() {
        section(out, if interrupted { "Agent (cut off)" } else { "Agent" }, &text);
    }
    for t in tools {
        out.push_str(&format!("\n_{t}_\n"));
    }
}

fn tool_line(b: &Value) -> String {
    let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
    let input = &b["input"];
    let first = ["command", "file_path", "path", "pattern", "url", "query", "description"].iter().find_map(|k| input.get(*k).and_then(Value::as_str));
    match first {
        Some(s) => format!("tool: {name} {}", clip(&s.replace('\n', " "), MAX_INPUT_CHARS)),
        None => format!("tool: {name}"),
    }
}

fn section(out: &mut String, who: &str, text: &str) {
    out.push_str(&format!("\n## {who}\n\n{}\n", clip(text.trim(), MAX_TEXT_CHARS)));
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut} [cut: {} more characters]", s.chars().count() - max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_words_of_both_sides_are_kept_and_tool_output_is_not() {
        let compact = [
            json!({ "type": "user", "message": { "role": "user", "content": "fix the build" }, "amx": { "v": 1, "origin": { "kind": "user" } } }),
            json!({ "type": "assistant", "message": { "content": [
                { "type": "text", "text": "Looking." },
                { "type": "tool_use", "name": "Bash", "input": { "command": "cargo check" } } ] } }),
            json!({ "type": "user", "message": { "content": [ { "type": "tool_result", "content": "a very long log" } ] } }),
            json!({ "type": "assistant", "interrupted": true, "message": { "content": [ { "type": "text", "text": "Half an ans" } ] } }),
            json!({ "type": "system", "subtype": "init" }),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let md = render("Agent5", &compact);
        assert!(md.contains("## Person\n\nfix the build"), "{md}");
        assert!(md.contains("## Agent\n\nLooking."), "{md}");
        assert!(md.contains("_tool: Bash cargo check_"), "{md}");
        assert!(md.contains("_1 tool result not shown_") && !md.contains("a very long log"), "{md}");
        assert!(md.contains("## Agent (cut off)\n\nHalf an ans"), "{md}");
        assert!(!md.contains("init"), "{md}");
    }

    #[test]
    fn only_a_line_recorded_as_the_persons_is_headed_person() {
        let said = |text: &str, amx: Value| render("T", &json!({ "type": "user", "message": { "content": text }, "amx": amx }).to_string());
        let origin = |kind: &str| json!({ "v": 1, "origin": { "kind": kind } });
        for (kind, heading) in [("user", "Person"), ("broadcast", "Person"), ("agent", "Another agent"), ("system", "AgentMux"), ("novel", "Sent to the agent")] {
            assert!(said("hello", origin(kind)).contains(&format!("## {heading}\n\nhello")), "{kind}");
        }
        assert!(said("[JEKT:FROM=x] do it", Value::Null).contains("## Another agent\n"), "a line from before origins goes by its mark");
        assert!(said("hello", Value::Null).contains("## Sent to the agent\n"));
        let restricted = json!({ "v": 1, "origin": { "kind": "user" }, "restricted": true });
        assert!(said("hello", restricted).contains("## Sent to the agent\n"));
    }

    #[test]
    fn a_line_that_is_not_json_is_skipped_and_a_huge_text_is_cut() {
        let big = "x".repeat(MAX_TEXT_CHARS + 50);
        let compact = format!("not json\n{}\n", json!({ "type": "user", "message": { "content": big } }));
        let md = render("T", &compact);
        assert!(md.contains("[cut: 50 more characters]"), "{}", &md[md.len() - 80..]);
    }
}
