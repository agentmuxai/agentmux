// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The documents open on one server, however many windows have them open. A server knows one document per
//! address, and each window counts only its own panes: it sends `didOpen` for its first pane on a file and
//! `didClose` for its last. srv sees every window, so it opens a file at the server for the first window and
//! closes it with the last.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

/// The open documents of one server, by [`key`]. It lives with the server's process, so a new one starts empty.
#[derive(Default)]
pub(super) struct Documents(HashMap<String, Document>);

struct Document {
    /// The address as the window that opened it wrote it; the server is always told this one.
    uri: String,
    windows: HashSet<String>,
    /// Rises with every change, whichever window made it.
    version: i64,
}

const METHODS: [&str; 3] = [
    "textDocument/didOpen",
    "textDocument/didChange",
    "textDocument/didClose",
];

/// `message_json` as a message that opens, changes or closes a document; `None` for any other. A message that
/// does not name one is not parsed.
pub(super) fn document_message(message_json: &str) -> Option<Value> {
    if !message_json.contains("textDocument/did") {
        return None;
    }
    let message: Value = serde_json::from_str(message_json).ok()?;
    METHODS
        .contains(&message.get("method")?.as_str()?)
        .then_some(message)
}

/// What an address is filed under: two spellings of one Windows drive address are one document.
fn key(uri: &str) -> String {
    let on_a_drive = uri.strip_prefix("file:///").is_some_and(
        |path| matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()),
    );
    if on_a_drive {
        uri.to_ascii_lowercase()
    } else {
        uri.to_string()
    }
}

fn did_close(uri: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": uri } } })
}

impl Documents {
    /// What the server is told when `window` sends `message`: the message, another in its place, or nothing.
    pub(super) fn from_client(&mut self, window: &str, mut message: Value) -> Option<Value> {
        let Some(uri) = message
            .pointer("/params/textDocument/uri")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Some(message);
        };
        let key = key(&uri);
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match method.as_str() {
            "textDocument/didOpen" => match self.0.get_mut(&key) {
                None => {
                    message["params"]["textDocument"]["version"] = json!(1);
                    self.0.insert(
                        key,
                        Document {
                            uri,
                            windows: HashSet::from([window.to_string()]),
                            version: 1,
                        },
                    );
                    Some(message)
                }
                // Open already: the server takes this window's text as a change, and reports on the file again,
                // which the new window hears.
                Some(document) => {
                    document.windows.insert(window.to_string());
                    document.version += 1;
                    let text = message
                        .pointer_mut("/params/textDocument/text")
                        .map(Value::take)
                        .unwrap_or_default();
                    Some(
                        json!({ "jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
                        "textDocument": { "uri": document.uri, "version": document.version },
                        "contentChanges": [{ "text": text }],
                    } }),
                    )
                }
            },
            "textDocument/didChange" => {
                if let Some(document) = self.0.get_mut(&key) {
                    // A window that changes a file has it open, also one that reconnected under a new name.
                    document.windows.insert(window.to_string());
                    document.version += 1;
                    message["params"]["textDocument"] =
                        json!({ "uri": document.uri, "version": document.version });
                }
                Some(message)
            }
            "textDocument/didClose" => {
                let document = self.0.get_mut(&key)?;
                document.windows.remove(window);
                if !document.windows.is_empty() {
                    return None;
                }
                self.0.remove(&key).map(|document| did_close(&document.uri))
            }
            _ => Some(message),
        }
    }

    /// `window` closed, or let go of the server: the `didClose` for each file no other window has open.
    pub(super) fn window_gone(&mut self, window: &str) -> Vec<Value> {
        let mut closed = Vec::new();
        self.0.retain(|_, document| {
            document.windows.remove(window);
            let open = !document.windows.is_empty();
            if !open {
                closed.push(did_close(&document.uri));
            }
            open
        });
        closed
    }

    /// How many windows have `uri` open.
    #[cfg(test)]
    pub(super) fn windows_on(&self, uri: &str) -> usize {
        self.0
            .get(&key(uri))
            .map_or(0, |document| document.windows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URI: &str = "file:///C:/p/a.ts";

    fn open(uri: &str, text: &str) -> Value {
        json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "typescript", "version": 1, "text": text } } })
    }

    fn change(uri: &str, version: i64, text: &str) -> Value {
        json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] } })
    }

    #[test]
    fn a_second_window_changes_the_file_the_server_already_has() {
        let mut documents = Documents::default();
        assert_eq!(
            documents.from_client("one", open(URI, "a")),
            Some(open(URI, "a"))
        );
        assert_eq!(
            documents.from_client("two", open(URI, "b")),
            Some(change(URI, 2, "b"))
        );
    }

    #[test]
    fn versions_rise_whichever_window_changes_the_file() {
        let mut documents = Documents::default();
        documents.from_client("one", open(URI, "a"));
        documents.from_client("two", open(URI, "a"));
        // Each window counts from its own open.
        assert_eq!(
            documents.from_client("one", change(URI, 2, "b")),
            Some(change(URI, 3, "b"))
        );
        assert_eq!(
            documents.from_client("two", change(URI, 2, "c")),
            Some(change(URI, 4, "c"))
        );
    }

    #[test]
    fn the_server_closes_a_file_with_its_last_window() {
        let mut documents = Documents::default();
        documents.from_client("one", open(URI, "a"));
        documents.from_client("two", open(URI, "a"));
        assert_eq!(
            documents.from_client("two", did_close(URI)),
            None,
            "the first window still has it"
        );
        assert_eq!(
            documents.from_client("one", did_close(URI)),
            Some(did_close(URI))
        );
        assert_eq!(
            documents.from_client("one", did_close(URI)),
            None,
            "it is closed already"
        );
        assert_eq!(
            documents.from_client("two", open(URI, "a")),
            Some(open(URI, "a")),
            "and opens anew"
        );
    }

    #[test]
    fn a_window_that_is_gone_closes_only_what_no_other_has() {
        let mut documents = Documents::default();
        let other = "file:///C:/p/b.ts";
        documents.from_client("one", open(URI, "a"));
        documents.from_client("two", open(URI, "a"));
        documents.from_client("two", open(other, "b"));
        assert_eq!(documents.window_gone("two"), vec![did_close(other)]);
        assert_eq!(documents.windows_on(URI), 1);
        assert_eq!(documents.window_gone("one"), vec![did_close(URI)]);
    }

    #[test]
    fn a_window_that_reconnected_counts_again_with_its_next_change() {
        let mut documents = Documents::default();
        documents.from_client("one", open(URI, "a"));
        documents.from_client("two", open(URI, "a"));
        documents.window_gone("two");
        documents.from_client("two-again", change(URI, 3, "b"));
        assert_eq!(documents.from_client("one", did_close(URI)), None);
    }

    #[test]
    fn two_spellings_of_a_drive_address_are_one_file() {
        let mut documents = Documents::default();
        documents.from_client("one", open(URI, "a"));
        let lower = "file:///c:/P/a.ts";
        assert_eq!(
            documents.from_client("two", open(lower, "b")),
            Some(change(URI, 2, "b"))
        );
        assert_eq!(documents.windows_on(lower), 2);
        // Elsewhere, case is part of a name.
        documents.from_client("one", open("file:///p/a.ts", "a"));
        assert_eq!(documents.windows_on("file:///p/A.ts"), 0);
    }

    #[test]
    fn only_document_messages_are_taken() {
        assert!(document_message(&open(URI, "a").to_string()).is_some());
        assert!(
            document_message(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#).is_none()
        );
        // A file that merely says the word is not one of them.
        assert!(document_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"x","params":{"t":"textDocument/did"}}"#
        )
        .is_none());
    }
}
