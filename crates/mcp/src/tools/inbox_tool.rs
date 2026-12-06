// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message inbox` and `Message peek` — SPEC_TMUX_SUPPORT_2026_12_05.md §7.2: an agent's
//! waiting messages, each with the marker block a delivery would render. `inbox` marks what
//! it returns read (the message leaves the inbox); `peek` does not. A message whose marker is
//! `ESCALATE=required` comes back as its marker with the body withheld and the status
//! "waiting for the person": nothing here releases it (§7.5; the card is P4b).

use super::*;

pub(super) async fn call(name: &str, _arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let peek = name == "MessagePeek";
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let url = format!("{}/agentmux/reactive/inbox", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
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
        out.push_str("\n\n(Read: these messages are marked read and will not be delivered again. Use action \"peek\" to look without marking.)");
    }
    Ok(out)
}
