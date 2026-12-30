// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The stream-json frames that carry a CLI-native message, read as typed values.
//! The shapes are the pinned CLI's (`providers/claude.rs` `pinned_version`);
//! `tests` holds frames captured from it.

use serde_json::Value;

/// A message from another session, as the receiving CLI reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerFrame {
    /// The frame's uuid; the `command_uuid` of the lifecycle lines about it.
    pub uuid: String,
    /// The CLI's id for the message; the sender's tool result carries the same one.
    pub msg_id: String,
    /// The pid the CLI verified for the sender's connection.
    pub pid: Option<u32>,
    pub proc_start: Option<String>,
    /// What the sender called itself. A claim.
    pub claimed_name: Option<String>,
    pub from_mode: Option<String>,
    pub body: String,
}

/// A `user` frame the CLI replays under `--replay-user-messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replay {
    Peer(PeerFrame),
    /// Any other replayed user turn: the echo of one srv wrote, or a frame of the CLI's own.
    Other { uuid: Option<String> },
}

/// `Some` for a replayed user frame, `None` for any other frame.
pub fn replay(v: &Value) -> Option<Replay> {
    if v.get("type")?.as_str()? != "user" || v.get("isReplay")?.as_bool()? != true {
        return None;
    }
    let origin = v.get("origin").filter(|o| o.get("kind").and_then(Value::as_str) == Some("peer"));
    let other = || Some(Replay::Other { uuid: v.get("uuid").and_then(Value::as_str).map(str::to_string) });
    let (Some(origin), Some(uuid)) = (origin, v.get("uuid").and_then(Value::as_str)) else { return other() };
    let text = |k: &str| origin.get(k).and_then(Value::as_str).map(str::to_string);
    let Some(msg_id) = text("msg_id") else { return other() };
    Some(Replay::Peer(PeerFrame {
        uuid: uuid.to_string(),
        msg_id,
        pid: origin.get("verifiedPeerPid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()),
        proc_start: origin.get("verifiedPeerProcStart").map(|p| p.as_str().map(str::to_string).unwrap_or_else(|| p.to_string())),
        claimed_name: text("name"),
        from_mode: text("fromMode"),
        body: text("body").unwrap_or_default(),
    }))
}

/// The receiving CLI kept a message from reaching its model, as in a different
/// permission mode from the sender's. It says nothing of who sent it but a name the
/// sender gave, and nothing of what it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerHold {
    /// The held message's uuid (not the sender's `msg_id`).
    pub message_uuid: String,
    pub from_name: Option<String>,
    pub cause: String,
}

/// `system/peer_message_hold` frame.
pub fn peer_hold(v: &Value) -> Option<PeerHold> {
    if v.get("type")?.as_str()? != "system" || v.get("subtype")?.as_str()? != "peer_message_hold" || v.get("state")?.as_str()? != "held" {
        return None;
    }
    Some(PeerHold {
        message_uuid: v.get("message_uuid")?.as_str()?.to_string(),
        from_name: v.get("from_name").and_then(Value::as_str).map(str::to_string),
        cause: v.get("cause").and_then(Value::as_str).unwrap_or("unknown").to_string(),
    })
}

/// What the CLI says about a user turn it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    /// It is in the conversation.
    Started,
    Completed,
    /// Its turn was stopped, or it was thrown away before it began.
    Cancelled,
    /// Read, and in no conversation yet: "queued", or a state this build doesn't know.
    Read,
}

/// `command_lifecycle` frame: (command uuid, state).
pub fn lifecycle(v: &Value) -> Option<(&str, Lifecycle)> {
    if v.get("type")?.as_str()? != "command_lifecycle" {
        return None;
    }
    let state = match v.get("state")?.as_str()? {
        "started" => Lifecycle::Started,
        "completed" => Lifecycle::Completed,
        "cancelled" => Lifecycle::Cancelled,
        _ => Lifecycle::Read,
    };
    Some((v.get("command_uuid")?.as_str()?, state))
}

/// Set to `1`, the CLI says when it begins to work and when it is idle ([`session_state`]).
pub const SAYS_ITS_STATE: &str = "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS";

/// `system/session_state_changed` frame: whether the CLI is idle. It says so once nothing it was given waits any more, also after
/// a turn that was stopped (measured with 2.1.354).
pub fn session_state(v: &Value) -> Option<bool> {
    let is = |key: &str, what: &str| v.get(key).and_then(Value::as_str) == Some(what);
    (is("type", "system") && is("subtype", "session_state_changed")).then(|| is("state", "idle"))
}

/// The CLI's own `SendMessage` tool called by this agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendCall {
    pub tool_use_id: String,
    pub to: String,
    pub text: String,
}

/// Whether this is an assistant frame of the conversation itself, not a subagent's, that calls a tool.
pub fn calls_a_tool(v: &Value) -> bool {
    let is = |v: &Value, what: &str| v.get("type").and_then(Value::as_str) == Some(what);
    let blocks = v.pointer("/message/content").and_then(Value::as_array);
    is(v, "assistant") && v.get("parent_tool_use_id").is_none_or(Value::is_null) && blocks.is_some_and(|b| b.iter().any(|b| is(b, "tool_use")))
}

/// `Some(true)`: the CLI says it has begun compacting its context; `Some(false)`: that it has finished, or does
/// something else now.
pub fn compaction(v: &Value) -> Option<bool> {
    if v.get("type").and_then(Value::as_str) != Some("system") {
        return None;
    }
    match v.get("subtype").and_then(Value::as_str) {
        Some("status") => Some(v.get("status").and_then(Value::as_str) == Some("compacting")),
        Some("compact_boundary") => Some(false),
        _ => None,
    }
}

/// Whether this is something the model said or did in the conversation itself: a block it begins to stream, or one it has
/// finished. Not a subagent's, and not the frame the CLI makes up for a failure.
pub fn model_output(v: &Value) -> bool {
    if v.get("parent_tool_use_id").is_some_and(|parent| !parent.is_null()) {
        return false;
    }
    let kind = v.get("type").and_then(Value::as_str);
    // A long thought is one block, finished only when the model is done with it.
    if kind == Some("stream_event") {
        return v.pointer("/event/type").and_then(Value::as_str) == Some("content_block_start");
    }
    kind == Some("assistant")
        && v.get("error").is_none_or(Value::is_null)
        && v.get("isApiErrorMessage").and_then(Value::as_bool) != Some(true)
        && v.pointer("/message/model").and_then(Value::as_str) != Some("<synthetic>")
}

/// The `SendMessage` calls in an assistant frame. Only the CLI's own tool, by its
/// bare name: `mcp__<server>__SendMessage` tools are other tools.
pub fn send_calls(v: &Value) -> Vec<SendCall> {
    if v.get("type").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let blocks = v.pointer("/message/content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use") && b.get("name").and_then(Value::as_str) == Some("SendMessage"))
        .filter_map(|b| {
            let input = b.get("input")?;
            Some(SendCall {
                tool_use_id: b.get("id")?.as_str()?.to_string(),
                to: input.get("to")?.as_str()?.to_string(),
                text: input.get("message").and_then(Value::as_str).unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// What the CLI answered a `SendMessage` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendResult {
    pub tool_use_id: String,
    /// The CLI accepted it into the other session's inbox.
    pub accepted: bool,
    pub msg_id: Option<String>,
}

/// The tool results in a non-replayed user frame, read as `SendMessage` results.
/// A result that is not the tool's JSON answer reads as not accepted.
pub fn send_results(v: &Value) -> Vec<SendResult> {
    if v.get("type").and_then(Value::as_str) != Some("user") {
        return Vec::new();
    }
    let blocks = v.pointer("/message/content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
        .filter_map(|b| {
            let id = b.get("tool_use_id")?.as_str()?.to_string();
            let content = b.get("content")?;
            let text = match content {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(""),
                _ => String::new(),
            };
            let answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            Some(SendResult {
                tool_use_id: id,
                accepted: answer.get("success").and_then(Value::as_bool) == Some(true),
                msg_id: answer.get("msg_id").and_then(Value::as_str).map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Captured from claude 2.1.288 with --replay-user-messages (the receiver, mid-turn).
    fn peer_frame() -> Value {
        json!({"type":"user","message":{"role":"user","content":"<cross-session-message from=\"uds:/tmp/cc-socks/4120954.sock\" from-name=\"send-36\" from-mode=\"bypass\">\nXS-TEST2 mid-turn hello.\n</cross-session-message>"},
            "session_id":"s","parent_tool_use_id":null,"uuid":"df2a326a-967c-49d0-87cc-f80823165a7f","isReplay":true,"isSynthetic":true,
            "origin":{"kind":"peer","from":"uds:/tmp/cc-socks/4120954.sock","verifiedPeerPid":4120954,"verifiedPeerProcStart":"215691469",
                "msg_id":"58220516-3da1-4679-8d7c-5040d05f1cfe","name":"send-36","fromMode":"bypass","body":"XS-TEST2 mid-turn hello."}})
    }

    #[test]
    fn a_peer_frame_is_read_from_its_typed_origin() {
        let Some(Replay::Peer(p)) = replay(&peer_frame()) else { panic!("not a peer frame") };
        assert_eq!(p.msg_id, "58220516-3da1-4679-8d7c-5040d05f1cfe");
        assert_eq!(p.uuid, "df2a326a-967c-49d0-87cc-f80823165a7f");
        assert_eq!((p.pid, p.proc_start.as_deref()), (Some(4120954), Some("215691469")));
        assert_eq!((p.claimed_name.as_deref(), p.from_mode.as_deref()), (Some("send-36"), Some("bypass")));
        assert_eq!(p.body, "XS-TEST2 mid-turn hello.");
    }

    #[test]
    fn compacting_is_from_the_status_frame_to_the_boundary() {
        let system = |subtype: &str, status: Value| json!({"type": "system", "subtype": subtype, "status": status});
        assert_eq!(compaction(&system("status", json!("compacting"))), Some(true));
        assert_eq!(compaction(&system("status", Value::Null)), Some(false));
        assert_eq!(compaction(&system("compact_boundary", Value::Null)), Some(false));
        assert_eq!(compaction(&system("init", Value::Null)), None);
    }

    #[test]
    fn a_block_the_model_begins_to_stream_is_output_before_it_is_finished() {
        let streamed = |event: &str, parent: Value| json!({"type": "stream_event", "parent_tool_use_id": parent,
            "event": {"type": event, "index": 0}});
        assert!(model_output(&streamed("content_block_start", Value::Null)));
        assert!(!model_output(&streamed("message_start", Value::Null)), "the request is accepted, nothing is said yet");
        assert!(!model_output(&streamed("content_block_start", json!("toolu_1"))), "a subagent's");
    }

    #[test]
    fn the_text_of_the_message_never_makes_a_peer_frame() {
        // The wrapper text in a replayed frame with no typed origin is not a peer message.
        let mut f = peer_frame();
        f.as_object_mut().unwrap().remove("origin");
        assert_eq!(replay(&f), Some(Replay::Other { uuid: Some("df2a326a-967c-49d0-87cc-f80823165a7f".into()) }));
        let mut f = peer_frame();
        f["origin"]["kind"] = json!("task-notification");
        assert!(matches!(replay(&f), Some(Replay::Other { .. })));
    }

    #[test]
    fn the_humans_replayed_prompt_and_ordinary_frames() {
        let typed = json!({"type":"user","message":{"role":"user","content":"hello"},"uuid":"u","isReplay":true});
        assert_eq!(replay(&typed), Some(Replay::Other { uuid: Some("u".into()) }));
        let tool_result = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x"}]},"uuid":"u"});
        assert_eq!(replay(&tool_result), None);
        assert_eq!(replay(&json!({"type":"assistant","isReplay":true})), None);
    }

    #[test]
    fn a_held_message_is_read_from_the_clis_hold_line() {
        // Captured from claude 2.1.288: a bypass-mode session messaged a default-mode one.
        let held = json!({"type":"system","subtype":"peer_message_hold","state":"held","message_uuid":"25198c47","lane":"socket",
            "from":"uds:/tmp/cc-socks/54771.sock","from_name":"send-02","cause":"mode-mismatch"});
        assert_eq!(peer_hold(&held), Some(PeerHold { message_uuid: "25198c47".into(), from_name: Some("send-02".into()), cause: "mode-mismatch".into() }));
        assert_eq!(peer_hold(&json!({"type":"system","subtype":"init"})), None);
    }

    #[test]
    fn lifecycle_lines_carry_the_message_uuid() {
        let started = json!({"type":"command_lifecycle","command_uuid":"df2a","state":"started","uuid":"x","session_id":"s"});
        assert_eq!(lifecycle(&started), Some(("df2a", Lifecycle::Started)));
        let done = json!({"type":"command_lifecycle","command_uuid":"df2a","state":"completed"});
        assert_eq!(lifecycle(&done), Some(("df2a", Lifecycle::Completed)));
        for (state, is) in [("queued", Lifecycle::Read), ("cancelled", Lifecycle::Cancelled), ("a state to come", Lifecycle::Read)] {
            assert_eq!(lifecycle(&json!({"type":"command_lifecycle","command_uuid":"d","state":state})), Some(("d", is)));
        }
    }

    #[test]
    fn the_cli_says_when_it_is_idle() {
        let state = |state: &str| json!({"type":"system","subtype":"session_state_changed","state":state,"session_id":"s"});
        assert_eq!([session_state(&state("idle")), session_state(&state("running"))], [Some(true), Some(false)]);
        assert_eq!(session_state(&json!({"type":"system","subtype":"status","state":"idle"})), None);
    }

    #[test]
    fn the_senders_call_and_the_clis_answer() {
        let call = json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"sending"},
            {"type":"tool_use","id":"toolu_1","name":"SendMessage","input":{"to":"recv-82","message":"XS-TEST2 hello","type":"message"}},
            {"type":"tool_use","id":"toolu_2","name":"mcp__agentmux__SendMessage","input":{"to":"x","message":"not the CLI's tool"}}]}});
        assert_eq!(send_calls(&call), vec![SendCall { tool_use_id: "toolu_1".into(), to: "recv-82".into(), text: "XS-TEST2 hello".into() }]);

        let answer = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1",
            "content":[{"type":"text","text":"{\"success\":true,\"message\":\"sent\",\"msg_id\":\"58220516-3da1-4679-8d7c-5040d05f1cfe\"}"}]}]}});
        assert_eq!(
            send_results(&answer),
            vec![SendResult { tool_use_id: "toolu_1".into(), accepted: true, msg_id: Some("58220516-3da1-4679-8d7c-5040d05f1cfe".into()) }]
        );
        let refused = json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"Error: no such session","is_error":true}]}});
        assert_eq!(send_results(&refused), vec![SendResult { tool_use_id: "toolu_1".into(), accepted: false, msg_id: None }]);
    }
}
