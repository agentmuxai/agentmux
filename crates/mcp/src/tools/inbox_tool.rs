// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message inbox` and `Message peek` — the tmux support spec §7.2: an agent's
//! waiting messages, each with the marker block a delivery would render. `inbox` reads the
//! unread messages and then acknowledges them (a second call) so they are marked read; if the
//! acknowledgement is lost the next `inbox` returns them again rather than losing one. `peek`
//! marks nothing. A message whose marker is `ESCALATE=required` comes back as its marker with
//! the body withheld and the status "waiting for the person": nothing here releases it (§7.5;
//! the card is P4b), and it is never acknowledged.

use super::*;

pub(super) async fn call(name: &str, _arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let peek = name == "MessagePeek";
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let base = local_url.trim_end_matches('/');
    let resp = client
        .post(format!("{base}/agentmux/reactive/inbox"))
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&serde_json::json!({ "peek": peek }))
        .timeout(crate::tool_helpers::INJECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("{}", crate::tool_helpers::inject_transport_error(&e)))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("inbox failed: HTTP {status} — {text}");
    }
    let result: Value = resp.json().await.map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;
    let messages = result.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
    let label = if peek { "Message peek" } else { "Message inbox" };
    if messages.is_empty() {
        return Ok(format!("{label}: the inbox is empty."));
    }
    let mut out = format!("{label}: {} waiting message(s).", messages.len());
    for message in &messages {
        out.push_str("\n\n");
        if let Some(marker) = message.get("marker").and_then(Value::as_str) {
            out.push_str(marker);
        }
        if message.get("status").and_then(Value::as_str) == Some("waiting for the person") {
            out.push_str("\nStatus: waiting for the person — the body is withheld until the person decides; nothing here releases it.");
        }
    }
    if !peek {
        // Mark after the answer is in hand: a lost acknowledgement leaves them unread, so the next
        // inbox returns them again rather than losing the message. A withheld one is never marked.
        let msgids: Vec<&str> = messages
            .iter()
            .filter(|message| message.get("status").and_then(Value::as_str) != Some("waiting for the person"))
            .filter_map(|message| message.get("msgid").and_then(Value::as_str))
            .collect();
        let marked = if msgids.is_empty() {
            true
        } else {
            match client
                .post(format!("{base}/agentmux/reactive/inbox/ack"))
                .header(AUTH_KEY_HEADER, auth_key)
                .json(&serde_json::json!({ "msgids": msgids }))
                .timeout(crate::tool_helpers::INJECT_TIMEOUT)
                .send()
                .await
            {
                Ok(answer) => answer.status().is_success(),
                Err(_) => false,
            }
        };
        if marked {
            out.push_str("\n\n(Read: these messages are marked read and will not be delivered again. Use action \"peek\" to look without marking.)");
        } else {
            out.push_str("\n\n(These could not be marked read; they will be returned again by the next inbox. Use action \"peek\" to look without marking.)");
        }
    }
    Ok(out)
}
