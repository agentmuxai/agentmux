// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Opening a Jekt v2 envelope that came in a message's text (`backend::jekt_v2`).

use super::{now_unix_secs, InjectionRequest, LAN_SIG_MAX_AGE_SECS};

/// A message whose text is a Jekt v2 receipt is taken here: checked against what this machine sent, kept, and never delivered.
/// `Err` carries the answer for the sender when it was one (whether or not it counted).
pub(super) fn take_receipt(req: &InjectionRequest) -> Result<(), serde_json::Value> {
    use crate::backend::jekt_receipts::{self, Proof, Taken};
    use crate::backend::reactive::types::LanOrigin;
    if !req.message.starts_with(jekt_receipts::PREFIX) {
        return Ok(());
    }
    let install = match &req.lan_origin {
        LanOrigin::Install(id) => Some(id.as_str()),
        _ => None,
    };
    let key = install
        .filter(|_| req.delivery_tier.as_deref() == Some("lan") && req.lan_verified == Some(true))
        .and_then(|id| crate::backend::storage::wan_identity::global()?.lan_pairing_get(id).ok().flatten())
        .and_then(|pairing| agentmux_common::jekt_sign::decode_public_key_b64(&pairing.public_key));
    let proof = Proof { agent: req.source_agent.as_deref().unwrap_or(""), install, key };
    match jekt_receipts::take(&req.message, &proof) {
        Taken::Kept(kept) => {
            tracing::info!(source = ?req.source_agent, state = ?kept.state, "a receipt for a message sent from here");
            if let Some(msg) = jekt_receipts::msg_of(&req.message) {
                jekt_receipts::tell_sender(&crate::backend::reactive::get_global_handler(), &msg, &kept);
            }
        }
        Taken::Dropped(why) => tracing::debug!(source = ?req.source_agent, why, "a receipt was dropped"),
        Taken::NotAReceipt => return Ok(()),
    }
    Err(serde_json::json!({
        "success": true,
        "receipt": true,
        "request_id": req.request_id.clone().unwrap_or_default(),
        "timestamp": agentmux_common::time::now_ms_u64(),
    }))
}

/// The person and instance key of the paired install a verified LAN message came from: what ties its instance to a person.
fn paired_instance(req: &InjectionRequest) -> Option<(String, [u8; 32])> {
    use crate::backend::reactive::types::LanOrigin;
    let LanOrigin::Install(id) = &req.lan_origin else { return None };
    if req.delivery_tier.as_deref() != Some("lan") || req.lan_verified != Some(true) {
        return None;
    }
    let pairing = crate::backend::storage::wan_identity::global()?.lan_pairing_get(id).ok().flatten()?;
    Some((pairing.person_id, agentmux_common::jekt_sign::decode_public_key_b64(&pairing.public_key)?))
}

/// A message whose text is a Jekt v2 envelope (`backend::jekt_v2`): checked against the key the LAN signature was proved with,
/// then replaced by the envelope's words, with what the envelope's signature proves kept on the request for the marker. A
/// message with no key to check against is unwrapped to its words and stays version 1. One that fails a check is refused.
pub(super) fn open_envelope(req: &mut InjectionRequest) -> Result<(), serde_json::Value> {
    use crate::backend::jekt_v2::{self, Expect, Inbound, QuoteTie};
    if !req.message.starts_with(jekt_v2::PREFIX) {
        return Ok(());
    }
    let key = req.lan_signer_key.take().filter(|_| req.delivery_tier.as_deref() == Some("lan") && req.lan_verified == Some(true));
    let msgid = req.request_id.clone().unwrap_or_default();
    let source = req.source_agent.clone().unwrap_or_default();
    // A quote is checked against the key of the paired install the message came from, and only for the person that pairing is with.
    let paired = paired_instance(req);
    let quote_tie = paired.as_ref().map(|(person, key)| QuoteTie { key: *key, person: Some(person.as_str()) });
    let seal_secret = jekt_v2::install_seal_secret();
    let expect = Expect { msgid: &msgid, source: &source, target: &req.target_agent, key: key.as_deref(), now: now_unix_secs(), window_secs: LAN_SIG_MAX_AGE_SECS, quote_tie, seal_secret: seal_secret.as_ref() };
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
