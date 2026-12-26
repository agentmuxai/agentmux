// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One `initialize` per server, however many panes and windows share it. A second one makes some servers
//! (typescript-language-server) publish no diagnostics from then on, so the server is sent the first and every
//! other is answered with the first one's answer. `initialized` reaches it once too.

use serde_json::Value;

/// Where one server's handshake stands. It lives with the server's process, so a new one starts over.
#[derive(Default)]
pub(super) struct Handshake {
    /// The id of the `initialize` the server was sent and has not answered with an error.
    asked: Option<Value>,
    /// The ids of those that came with another id while the server had not answered.
    waiting: Vec<Value>,
    /// The server's answer, once it gave one that is not an error.
    answer: Option<Value>,
    /// Whether the server was sent `initialized`.
    initialized: bool,
}

/// What to do with a message a client sends.
#[derive(Debug, PartialEq)]
pub(super) enum FromClient {
    /// Send it to the server.
    Forward,
    /// Don't send it: tell the clients this, as the server's answer.
    Answer(Value),
    /// Don't send it: it was already said, or is answered when the first one is.
    Drop,
}

fn with_id(answer: &Value, id: Value) -> Value {
    let mut answer = answer.clone();
    if let Some(object) = answer.as_object_mut() {
        object.insert("id".to_string(), id);
    }
    answer
}

impl Handshake {
    pub(super) fn from_client(&mut self, message: &Value) -> FromClient {
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                let Some(id) = message.get("id").cloned() else {
                    return FromClient::Forward;
                };
                if let Some(answer) = &self.answer {
                    return FromClient::Answer(with_id(answer, id));
                }
                match &self.asked {
                    Some(asked) => {
                        // One with the same id takes the server's own answer, which every client hears.
                        if *asked != id && !self.waiting.contains(&id) {
                            self.waiting.push(id);
                        }
                        FromClient::Drop
                    }
                    None => {
                        self.asked = Some(id);
                        FromClient::Forward
                    }
                }
            }
            Some("initialized") => {
                if std::mem::replace(&mut self.initialized, true) {
                    FromClient::Drop
                } else {
                    FromClient::Forward
                }
            }
            _ => FromClient::Forward,
        }
    }

    /// What the server said: the copies of its answer to `initialize` for the others that asked.
    pub(super) fn from_server(&mut self, message: &Value) -> Vec<Value> {
        let Some(asked) = &self.asked else {
            return Vec::new();
        };
        // A request of the server's own has a method, and may have the same id.
        if self.answer.is_some()
            || message.get("method").is_some()
            || message.get("id") != Some(asked)
        {
            return Vec::new();
        }
        let copies = self
            .waiting
            .drain(..)
            .map(|id| with_id(message, id))
            .collect();
        if message.get("error").is_some() {
            self.asked = None;
        } else {
            self.answer = Some(message.clone());
        }
        copies
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn initialize(id: u64) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": "initialize", "params": {} })
    }

    fn initialized() -> Value {
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })
    }

    fn answer(id: u64) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "capabilities": { "hoverProvider": true } } })
    }

    #[test]
    fn two_clients_of_one_server_make_one_initialize_and_the_second_gets_the_first_answer() {
        let mut handshake = Handshake::default();
        assert_eq!(handshake.from_client(&initialize(1)), FromClient::Forward);
        assert_eq!(
            handshake.from_server(&answer(1)),
            Vec::<Value>::new(),
            "the first client hears it as it is"
        );
        assert_eq!(handshake.from_client(&initialized()), FromClient::Forward);
        assert_eq!(
            handshake.from_client(&initialize(1)),
            FromClient::Answer(answer(1))
        );
        assert_eq!(
            handshake.from_client(&initialize(7)),
            FromClient::Answer(answer(7)),
            "under the id it asked with"
        );
        assert_eq!(handshake.from_client(&initialized()), FromClient::Drop);
    }

    #[test]
    fn one_that_asks_before_the_server_answered_gets_the_same_answer() {
        let mut handshake = Handshake::default();
        assert_eq!(handshake.from_client(&initialize(1)), FromClient::Forward);
        assert_eq!(
            handshake.from_client(&initialize(1)),
            FromClient::Drop,
            "it hears the answer under its own id"
        );
        assert_eq!(handshake.from_client(&initialize(2)), FromClient::Drop);
        let request =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "window/workDoneProgress/create" });
        assert!(
            handshake.from_server(&request).is_empty(),
            "the server's own request is not its answer"
        );
        assert_eq!(handshake.from_server(&answer(1)), vec![answer(2)]);
        assert!(handshake.from_server(&answer(1)).is_empty(), "said once");
    }

    #[test]
    fn an_error_is_passed_on_and_the_next_initialize_reaches_the_server() {
        let mut handshake = Handshake::default();
        handshake.from_client(&initialize(1));
        handshake.from_client(&initialize(2));
        let failed =
            json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32603, "message": "no" } });
        let copy =
            json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "no" } });
        assert_eq!(handshake.from_server(&failed), vec![copy]);
        assert_eq!(handshake.from_client(&initialize(3)), FromClient::Forward);
    }

    #[test]
    fn everything_else_is_forwarded() {
        let mut handshake = Handshake::default();
        let change = json!({ "jsonrpc": "2.0", "method": "textDocument/didChange", "params": {} });
        assert_eq!(handshake.from_client(&change), FromClient::Forward);
        assert!(
            handshake.from_server(&answer(1)).is_empty(),
            "nothing was asked"
        );
    }
}
