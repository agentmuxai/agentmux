// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Opening a Jekt v2 envelope that came in a message's text (`backend::jekt_v2`).

use super::{now_unix_secs, InjectionRequest, LAN_SIG_MAX_AGE_SECS};

/// A message whose text is a Jekt v2 envelope (`backend::jekt_v2`): checked against the key the LAN signature was proved with,
/// then replaced by the envelope's words, with what the envelope's signature proves kept on the request for the marker. A
/// message with no key to check against is unwrapped to its words and stays version 1. One that fails a check is refused.
pub(super) fn open_envelope(req: &mut InjectionRequest) -> Result<(), serde_json::Value> {
    use crate::backend::jekt_v2::{self, Expect, Inbound};
    if !req.message.starts_with(jekt_v2::PREFIX) {
        return Ok(());
    }
    let key = req.lan_signer_key.take().filter(|_| req.delivery_tier.as_deref() == Some("lan") && req.lan_verified == Some(true));
    let msgid = req.request_id.clone().unwrap_or_default();
    let source = req.source_agent.clone().unwrap_or_default();
    let expect = Expect { msgid: &msgid, source: &source, target: &req.target_agent, key: key.as_deref(), now: now_unix_secs(), window_secs: LAN_SIG_MAX_AGE_SECS };
    match jekt_v2::open(&req.message, &expect) {
        Inbound::Plain => Ok(()),
        Inbound::Unsigned(text) => {
            req.message = text;
            Ok(())
        }
        Inbound::V2 { text, delivery } => {
            req.message = text;
            req.priority = Some(delivery.priority.to_string());
            if delivery.reply == "none" {
                req.reply = Some("none".to_string());
            }
            req.v2 = Some(delivery);
            Ok(())
        }
        Inbound::Refused(why) => {
            tracing::warn!(target = %req.target_agent, source = %source, code = why.code(), "Jekt v2 message refused");
            Err(serde_json::json!({
                "success": false,
                "refused": true,
                "refused_reason": format!("jekt_v2_{}", why.code()),
                "request_id": msgid,
                "error": format!("refused: the message is a Jekt v2 envelope that did not check out ({})", why.code()),
                "timestamp": agentmux_common::time::now_ms_u64(),
            }))
        }
    }
}
