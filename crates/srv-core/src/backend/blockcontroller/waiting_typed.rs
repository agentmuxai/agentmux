// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person typed that still waits in a controller's queue. Shutting an agent down ends the queue with the
//! controller, so these are taken first and put back in the message box (`Controller::take_waiting_typed`).

use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::message_origin::{is_cli_command, MessageOrigin, OriginRelation};
use crate::backend::reactive::sanitize::strip_user_mark;

/// The person's own words in a queued message, as they typed them; `None` for anything else. Only srv writes the user
/// mark, and only on the person's words. A command the harness runs itself goes without it, so for one `origin` (the
/// queued record's) says whose it is. `notes` are srv's own, appended behind the words.
pub(crate) fn typed_words(message: &str, notes: &[String], origin: Option<&MessageOrigin>) -> Option<String> {
    let words = strip_user_mark(message);
    if words.len() == message.len() {
        let persons = origin.is_some_and(|o| o.kind == TriggerKind::User && !o.person.as_ref().is_some_and(|p| p.relation == OriginRelation::Other));
        return (persons && is_cli_command(message)).then(|| message.to_string());
    }
    let appended = format!("\n\n{}", notes.join("\n"));
    Some(words.strip_suffix(&appended).filter(|_| !notes.is_empty()).unwrap_or(words).to_string())
}

/// The text of a stream-json input line (the persistent controller queues those).
pub(crate) fn text_of_line(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let content = &value["message"]["content"];
    Some(match content.as_str() {
        Some(text) => text.to_string(),
        None => content.as_array()?.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n"),
    })
}

/// [`typed_words`] of a stream-json input line.
pub(crate) fn typed_words_of_line(line: &str, notes: &[String], origin: Option<&MessageOrigin>) -> Option<String> {
    typed_words(&text_of_line(line)?, notes, origin)
}

/// Take what `wanted` answers for out of `queue` into `taken`, leaving the rest in place.
pub(crate) fn take_from<T, W>(queue: &mut std::collections::VecDeque<T>, taken: &mut Vec<W>, wanted: impl Fn(&T) -> Option<W>) {
    queue.retain(|item| {
        let found = wanted(item);
        let kept = found.is_none();
        taken.extend(found);
        kept
    });
}

#[cfg(test)]
#[path = "waiting_typed_tests.rs"]
mod tests;
