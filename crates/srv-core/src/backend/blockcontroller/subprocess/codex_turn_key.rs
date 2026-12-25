// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Codex numbers its items from `item_0` again in each turn, and the pane keys a tool row by that id. Each item line
//! is therefore stored with a key for its turn (`agentmux_turn`), so that live output, a reload and one line read
//! back alone all name a row the same way.

use std::borrow::Cow;

/// A key for one turn's lines.
pub(super) fn new_turn_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// `line` with the turn's key, when it is a Codex item line (`item.started`, `item.updated`, `item.completed`); any
/// other line as it was. The key goes in front, so the CLI's own bytes are kept.
pub(super) fn with_turn_key<'a>(line: &'a str, turn: &str) -> Cow<'a, str> {
    // Most lines of every provider are not item lines: don't parse them.
    if !line.contains("\"item.") {
        return Cow::Borrowed(line);
    }
    let is_item = serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| {
            v.get("type")
                .and_then(|t| t.as_str())
                .map(|t| t.starts_with("item."))
        })
        .unwrap_or(false);
    match line.strip_prefix('{') {
        Some(rest) if is_item => Cow::Owned(format!("{{\"agentmux_turn\":\"{turn}\",{rest}")),
        _ => Cow::Borrowed(line),
    }
}

/// Stores the lines of one turn under one key.
pub(super) fn tagger() -> impl Fn(&str) -> String {
    let key = new_turn_key();
    move |line: &str| with_turn_key(line, &key).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_line_gets_the_turns_key_and_keeps_the_rest() {
        let line = r#"{"type":"item.completed","item":{"id":"item_0","type":"command_execution"}}"#;
        let tagged = with_turn_key(line, "aaaa");
        assert_eq!(
            tagged,
            r#"{"agentmux_turn":"aaaa","type":"item.completed","item":{"id":"item_0","type":"command_execution"}}"#
        );
        assert!(serde_json::from_str::<serde_json::Value>(&tagged).is_ok());
    }

    #[test]
    fn other_lines_are_left_as_they_were() {
        for line in [
            r#"{"type":"turn.started"}"#,
            r#"{"type":"assistant","message":{"content":"say \"item.completed\""}}"#,
            r#"not json "item.started""#,
        ] {
            assert_eq!(with_turn_key(line, "aaaa"), line);
        }
    }

    #[test]
    fn each_turn_has_its_own_key() {
        assert_ne!(new_turn_key(), new_turn_key());
    }
}
