// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Chat: list the conversations this agent is a member of, read one, post to it, react, mark it read and see who is in it
//! (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.2). srv holds the conversations and decides what an agent may do;
//! this only carries the call, as the agent its token names. `Message` with action `send` to `chat:<conversation>` is the
//! same call as `post` ([`send_to_chat`]).

use super::*;

const ACTIONS: &[&str] = &["list", "read", "post", "react", "mark_read", "members"];

/// What a `Message send` to this prefix means.
const TARGET_PREFIX: &str = "chat:";

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Chat" => {
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Chat: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            run(action, body_of(&self_id()?, arguments), cx).await
        }
        _ => Err(not_in_family()),
    }
}

/// Whether a `Message send` names a conversation (`to: "chat:<id>"`) rather than an agent.
pub(super) fn is_chat_target(arguments: &Value) -> bool {
    arguments.get("to").and_then(Value::as_str).is_some_and(|to| to.trim().starts_with(TARGET_PREFIX))
}

/// `Message send` to `chat:<conversation>`: the same call as `Chat post`, with the message as its text. It goes through the
/// same checks in srv, as the agent the token names, and is never anything else (not a jekt to an agent called `chat:...`).
pub(super) async fn send_to_chat(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let to = arguments.get("to").and_then(Value::as_str).map(str::trim).unwrap_or("");
    let conversation = to.strip_prefix(TARGET_PREFIX).map(str::trim).filter(|c| !c.is_empty()).ok_or_else(|| anyhow::anyhow!("Message: chat: needs a conversation id (chat:<id>, from Chat list)"))?;
    let message = arguments.get("message").and_then(Value::as_str).filter(|m| !m.trim().is_empty()).ok_or_else(|| anyhow::anyhow!("missing required parameter: message"))?;
    let args = json!({ "conversation": conversation, "body": message });
    run("post", body_of(&self_id()?, &args), cx).await
}

fn self_id() -> Result<String> {
    std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))
}

async fn run(action: &str, body: Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let url = format!("{}/api/v1/chat/{action}", cx.local_url.trim_end_matches('/'));
    let reply = crate::srv_http::srv_post_json(cx.client, &url, cx.auth_key, &body, &format!("Chat {action}")).await?;
    Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
}

/// What srv is sent: the caller, and the arguments the actions take. Nothing here names an author: srv takes it from the token.
fn body_of(self_id: &str, arguments: &Value) -> Value {
    let mut body = json!({ "agent_id": self_id });
    for key in ["conversation", "body", "reply_to", "client_id", "mentions", "message_id", "emoji", "on", "up_to", "before", "after", "limit"] {
        if let Some(v) = arguments.get(key).filter(|v| !v.is_null()) {
            body[key] = v.clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::CHAT_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn the_caller_is_the_agent_and_only_the_known_arguments_go_to_srv() {
        let args = json!({ "action": "post", "conversation": "c1", "body": "hi", "mentions": ["person:local"], "agent_id": "someone-else", "author": "person:local", "via": "chat", "extra": 1 });
        let body = body_of("loap", &args);
        assert_eq!(body["agent_id"], "loap", "an argument can't name another caller");
        assert_eq!((body["conversation"].as_str(), body["body"].as_str()), (Some("c1"), Some("hi")));
        for key in ["author", "via", "extra", "action"] {
            assert!(body.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_send_to_a_chat_target_is_recognised_and_an_agent_name_is_not() {
        assert!(is_chat_target(&json!({ "to": "chat:01HX", "message": "hi" })));
        assert!(is_chat_target(&json!({ "to": " chat:01HX" })));
        for to in ["agenty", "chat", "Chat:01HX", "xchat:1", ""] {
            assert!(!is_chat_target(&json!({ "to": to })), "{to}");
        }
        assert!(!is_chat_target(&json!({ "message": "hi" })));
    }

    fn cx_parts() -> (reqwest::Client, LoopRegistry, std::sync::atomic::AtomicU64) {
        (reqwest::Client::new(), LoopRegistry::default(), std::sync::atomic::AtomicU64::new(0))
    }

    #[tokio::test]
    async fn an_unknown_action_is_refused_before_anything_is_sent() {
        let (client, loops, counter) = cx_parts();
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Chat", &json!({ "action": "invite" }), &cx).await.unwrap_err().to_string();
        assert!(e.starts_with("Chat: unknown action"), "{e}");
    }

    #[tokio::test]
    async fn a_send_to_a_chat_target_without_a_conversation_or_text_is_refused_before_anything_is_sent() {
        let (client, loops, counter) = cx_parts();
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = send_to_chat(&json!({ "to": "chat:", "message": "hi" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("needs a conversation id"), "{e}");
        let e = send_to_chat(&json!({ "to": "chat:c1", "message": "  " }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("missing required parameter: message"), "{e}");
    }
}
