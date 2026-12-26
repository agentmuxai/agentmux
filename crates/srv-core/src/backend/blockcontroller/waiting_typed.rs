// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person typed that still waits in a controller's queue. Shutting an agent down ends the queue with the
//! controller, so these are taken first and put back in the message box (`Controller::take_waiting_typed`).

use crate::backend::reactive::sanitize::strip_user_mark;

/// The person's own words in a queued message, as they typed them; `None` for anything else. Only srv writes the user
/// mark, and only on the person's words. `notes` are srv's own, appended behind them.
pub(crate) fn typed_words(message: &str, notes: &[String]) -> Option<String> {
    let words = strip_user_mark(message);
    if words.len() == message.len() {
        return None;
    }
    let appended = format!("\n\n{}", notes.join("\n"));
    Some(words.strip_suffix(&appended).filter(|_| !notes.is_empty()).unwrap_or(words).to_string())
}

/// [`typed_words`] of a stream-json input line (the persistent controller queues those).
pub(crate) fn typed_words_of_line(line: &str, notes: &[String]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let content = &value["message"]["content"];
    let text = match content.as_str() {
        Some(text) => text.to_string(),
        None => content.as_array()?.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n"),
    };
    typed_words(&text, notes)
}

/// Take the person's messages out of `queue` into `words`, leaving the rest in place.
pub(crate) fn take_from<T>(queue: &mut std::collections::VecDeque<T>, words: &mut Vec<String>, typed: impl Fn(&T) -> Option<String>) {
    queue.retain(|item| {
        let found = typed(item);
        let kept = found.is_none();
        words.extend(found);
        kept
    });
}

#[cfg(test)]
#[path = "waiting_typed_tests.rs"]
mod tests;
