// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Unfinished threads for the seeded board (§14.1): a session that ends on an open TODO, a failing test, an
//! unanswered question or a "next: ..." line becomes one card that cites the session and line it came from.
//!
//! Nothing is invented: the quote is the session's own trusted text (person and agent text, never tool output)
//! and the suggested first turn is a short frame around that quote with the citation. A session with none of
//! these endings gets no card.

use serde::{Deserialize, Serialize};

use super::dream::trusted_lines;

/// Where a thread came from, for the card's citation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSource {
    pub tool: String,
    pub session_id: String,
    /// The line in the stored canonical file, 1-based.
    pub line: usize,
    pub quote: String,
}

/// One unfinished thread found in a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    /// `todo`, `failing_test`, `question` or `next`.
    pub kind: String,
    pub title: String,
    pub source: ThreadSource,
    pub suggested_turn: String,
}

/// How many trailing trusted lines of a session are looked at for an unfinished ending.
const LOOK_BACK: usize = 4;
/// The longest quote a card keeps, in characters.
const MAX_QUOTE_CHARS: usize = 240;
/// The longest title a card keeps, in characters.
const MAX_TITLE_CHARS: usize = 88;

/// The unfinished thread a stored canonical session ends on, if any.
pub fn extract(tool: &str, session_id: &str, text: &str) -> Option<Thread> {
    let lines = trusted_lines(session_id, text);
    let last = lines.len().checked_sub(1)?;
    let start = last.saturating_sub(LOOK_BACK - 1);
    for index in (start..=last).rev() {
        let line = &lines[index];
        let Some(kind) = classify(&line.text, index == last) else { continue };
        let quote = collapse(&line.text, MAX_QUOTE_CHARS);
        if quote.is_empty() {
            continue;
        }
        let source = ThreadSource {
            tool: tool.to_string(),
            session_id: session_id.to_string(),
            line: line.line,
            quote: quote.clone(),
        };
        let title = format!("{}: {}", label_of(kind), collapse(&quote, MAX_TITLE_CHARS));
        let suggested_turn = suggested(kind, tool, session_id, line.line, &quote);
        return Some(Thread { kind: kind.to_string(), title, source, suggested_turn });
    }
    None
}

fn classify(text: &str, is_last: bool) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("failing test")
        || lower.contains("tests fail")
        || lower.contains("test failed")
        || lower.contains("tests are failing")
        || lower.contains("test is failing")
        || lower.contains("not passing")
    {
        return Some("failing_test");
    }
    let trimmed = lower.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '*' | '>' | '#'));
    if lower.contains("todo") || trimmed.starts_with("[ ]") || trimmed.starts_with("- [ ]") {
        return Some("todo");
    }
    if trimmed.starts_with("next:") || trimmed.starts_with("next :") || trimmed.starts_with("next step:") || lower.contains(" next: ") {
        return Some("next");
    }
    if is_last && is_question(text) {
        return Some("question");
    }
    None
}

fn is_question(text: &str) -> bool {
    let trimmed = text.trim_end().trim_end_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*' | ')' | ']'));
    trimmed.ends_with('?')
}

fn label_of(kind: &str) -> &'static str {
    match kind {
        "todo" => "TODO",
        "failing_test" => "Failing test",
        "question" => "Open question",
        _ => "Next step",
    }
}

fn suggested(kind: &str, tool: &str, session_id: &str, line: usize, quote: &str) -> String {
    let lead = match kind {
        "todo" => "Pick up the TODO",
        "failing_test" => "Look into the failing test",
        "question" => "Answer the open question",
        _ => "Continue with the next step",
    };
    format!("{lead} from {tool} session {session_id} (line {line}): {quote}")
}

/// Whitespace-collapsed text, cut at a character boundary with an ellipsis when over `max`.
fn collapse(text: &str, max: usize) -> String {
    let joined: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let cut: String = joined.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stored(messages: &[(&str, &str)]) -> String {
        messages
            .iter()
            .map(|(role, text)| {
                let content = if *role == "assistant" { json!([{ "type": "text", "text": text }]) } else { json!(text) };
                json!({ "type": role, "session_id": "s1", "message": { "role": role, "content": content } }).to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_session_ending_on_a_next_line_becomes_a_card_with_its_citation() {
        let text = stored(&[("user", "fix the build"), ("assistant", "Next: run the integration tests after the index change")]);
        let thread = extract("claude_code", "s1", &text).unwrap();
        assert_eq!(thread.kind, "next");
        assert_eq!(thread.source.tool, "claude_code");
        assert_eq!((thread.source.session_id.as_str(), thread.source.line), ("s1", 2));
        assert!(thread.title.contains("Next: run the integration tests"), "{}", thread.title);
        assert!(thread.suggested_turn.contains("claude_code session s1 (line 2)"), "the suggested turn cites the session and line");
        assert!(thread.suggested_turn.contains("Next: run the integration tests"), "the suggested turn carries the next line");
    }

    #[test]
    fn an_open_todo_and_a_failing_test_are_recognised() {
        let todo = extract("codex", "s1", &stored(&[("assistant", "- TODO: write the migration guide")])).unwrap();
        assert_eq!(todo.kind, "todo");
        let failing = extract("codex", "s1", &stored(&[("assistant", "Still one failing test in the auth module.")])).unwrap();
        assert_eq!(failing.kind, "failing_test");
        assert!(
            failing.suggested_turn.starts_with("Look into the failing test from codex session s1"),
            "the failing test names its source"
        );
    }

    #[test]
    fn an_unanswered_question_must_be_the_last_trusted_line() {
        let answered = stored(&[("assistant", "Should I use pnpm?"), ("user", "yes")]);
        assert!(extract("claude_code", "s1", &answered).is_none(), "a question that was answered is not open");
        let open = stored(&[("user", "clean this up"), ("assistant", "Should I remove the old config or keep it?")]);
        let thread = extract("claude_code", "s1", &open).unwrap();
        assert_eq!(thread.kind, "question");
        assert!(thread.title.starts_with("Open question:"), "{}", thread.title);
    }

    #[test]
    fn ordinary_chatter_and_tool_output_get_no_card() {
        let text = stored(&[("user", "thanks"), ("assistant", "Done. Everything is green.")]);
        assert!(extract("claude_code", "s1", &text).is_none());
        let tool_only = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "content": "TODO: from a tool" }] } }).to_string();
        assert!(extract("claude_code", "s1", &tool_only).is_none(), "tool output is never read");
    }

    #[test]
    fn a_long_quote_is_cut_at_a_character_boundary_and_titled_short() {
        let long = format!("TODO: {}", "word ".repeat(120));
        let text = stored(&[("assistant", &long)]);
        let thread = extract("claude_code", "s1", &text).unwrap();
        assert!(thread.source.quote.chars().count() <= MAX_QUOTE_CHARS);
        assert!(thread.title.chars().count() <= MAX_TITLE_CHARS + 20, "{}", thread.title);
    }
}
