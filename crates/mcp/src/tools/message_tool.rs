// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Message: one tool for messages to one agent or many and for each
//! repository's coordination channel, with an `action`
//! (docs/specs/SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15.md §4.2, slice S4). It
//! replaces SendMessage, FleetBroadcast, PostToChannel and ReadChannel; their
//! handlers (fleet.rs, overlap.rs) run each action unchanged, so a message is
//! signed and delivered exactly as before.

use super::family::{pick, relabeled, Act};
use super::*;

pub(super) const ACTS: &[Act] = &[
    Act { action: "send", tool: "SendMessage", rename: &[] },
    Act { action: "inbox", tool: "MessageInbox", rename: &[] },
    Act { action: "peek", tool: "MessagePeek", rename: &[] },
    Act { action: "broadcast", tool: "FleetBroadcast", rename: &[] },
    Act { action: "post", tool: "PostToChannel", rename: &[] },
    Act { action: "read", tool: "ReadChannel", rename: &[] },
    Act { action: "bulletin", tool: "PostBulletin", rename: &[] },
    Act { action: "read_bulletin", tool: "ReadBulletin", rename: &[] },
    Act { action: "quota_mode", tool: "QuotaMode", rename: &[] },
    Act { action: "receipt", tool: "MessageReceipt", rename: &[] },
    Act { action: "cancel", tool: "MessageCancel", rename: &[] },
    Act { action: "verify", tool: "MessageVerify", rename: &[] },
    Act { action: "confirm", tool: "MessageConfirm", rename: &[] },
    Act { action: "dismiss", tool: "MessageDismiss", rename: &[] },
    Act { action: "raise", tool: "MessageRaise", rename: &[] },
];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Message" => {
            let (act, args) = pick("Message", ACTS, arguments)?;
            let result = match act.tool {
                // A send to `chat:<conversation>` is a post to that conversation, by the same checks as `Chat post`.
                "SendMessage" if super::chat_tool::is_chat_target(&args) => super::chat_tool::send_to_chat(&args, cx).await,
                "SendMessage" | "FleetBroadcast" => fleet::call(act.tool, &args, cx).await,
                "MessageReceipt" => receipt(cx, &args).await,
                "MessageCancel" => cancel(cx, &args).await,
                "MessageInbox" | "MessagePeek" => inbox_tool::call(act.tool, &args, cx).await,
                "MessageVerify" | "MessageConfirm" | "MessageDismiss" | "MessageRaise" => waiting(act.tool, cx, &args).await,
                _ => overlap::call(act.tool, &args, cx).await,
            };
            relabeled("Message", ACTS, result)
        }
        _ => Err(not_in_family()),
    }
}

/// `receipt`: where a Jekt v2 message this agent sent stands (`/api/v1/agent/message-receipt`): `sent`, `resending`, `accepted`, `delivered`,
/// `delivered (probably)`, `refused` with its reason, `expired`, `gave up`, or `unknown` when this machine did not send that id from this agent as a v2 message.
async fn receipt(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    let Some(msgid) = args.get("msgid").and_then(Value::as_str).filter(|m| !m.trim().is_empty()) else {
        anyhow::bail!("Message receipt needs msgid: the id Message send answered with");
    };
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let url = format!("{}/api/v1/agent/message-receipt", local_url.trim_end_matches('/'));
    let resp = client.get(&url).query(&[("msgid", msgid.trim())]).header(AUTH_KEY_HEADER, auth_key).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Message receipt: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `cancel`: stop sending a Jekt v2 message this agent sent that is kept for resending (`/api/v1/agent/message-cancel`). It answers `cancelled`, or
/// where the message stands when there was nothing to cancel. A copy already on its way may still be delivered.
async fn cancel(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    let Some(msgid) = args.get("msgid").and_then(Value::as_str).filter(|m| !m.trim().is_empty()) else {
        anyhow::bail!("Message cancel needs msgid: the id Message send answered with");
    };
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let url = format!("{}/api/v1/agent/message-cancel", local_url.trim_end_matches('/'));
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&serde_json::json!({ "msgid": msgid.trim() })).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Message cancel: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `verify`, `confirm`, `dismiss`, `raise`: the lead of an agent a message waits on (`TIER=sensitive`, `ESCALATE=required`, the sender not
/// proven) reads srv's own record of it and answers it. srv checks the caller is that agent's lead by its seat data.
async fn waiting(tool: &str, cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    let verb = tool.trim_start_matches("Message").to_lowercase();
    let msgid = args.get("msgid").and_then(Value::as_str).map(str::trim).unwrap_or("");
    // `verify` without one lists what holds a mark; the others answer one message.
    if msgid.is_empty() && verb != "verify" {
        anyhow::bail!("Message {verb} needs msgid: the id the waiting message's marker showed (the note that told you of it names it)");
    }
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let url = format!("{}/agentmux/reactive/waiting/{verb}", local_url.trim_end_matches('/'));
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&serde_json::json!({ "msgid": msgid })).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Message {verb}: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(body["text"].as_str().unwrap_or("done").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::MESSAGE_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let mut want = super::super::family::action_names(ACTS);
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }
}
