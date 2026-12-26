// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Opening a Jekt v2 envelope that came in a message's text (`backend::jekt_v2`).

use super::{now_unix_secs, InjectionRequest, LAN_SIG_MAX_AGE_SECS};
use crate::backend::storage::wan_identity::pairings::Relation;

/// Whether `req` is a receipt this machine made, on its way to the sender of the message it answers: srv sends it with its own key and
/// no agent's token (`jekt_receipt_out`, `jekt_receipts::Owed::transmit`), as a message of the agent the message was for. It is not one
/// to take: it is not for this machine, but for the peer, which checks it there.
pub(super) fn made_here(auth_via: crate::server::ReactiveAuthVia, caller_uid: &str, req: &InjectionRequest) -> bool {
    auth_via == crate::server::ReactiveAuthVia::FullAuthKey
        && caller_uid.is_empty()
        && req.forward_hops == 0
        && req.delivery_tier.as_deref() == Some("host")
        && matches!(req.lan_origin, crate::backend::reactive::types::LanOrigin::NoEnvelope)
}

/// A message whose text is a Jekt v2 receipt is taken here: checked against what this machine sent, kept, and never delivered.
/// `Err` carries the answer for the sender when it was one (whether or not it counted). A receipt this machine made itself
/// ([`made_here`]) goes on to its peer instead (`made_here` is for the caller to decide: not when the sender it is for is an agent
/// of this machine, whose name the peer's sender shares: that one is this machine's own, taken here and never put in a pane).
pub(super) fn take_receipt(req: &InjectionRequest, made_here: bool) -> Result<(), serde_json::Value> {
    use crate::backend::jekt_receipts::{self, Proof, Taken};
    use crate::backend::reactive::types::LanOrigin;
    if made_here || !req.message.starts_with(jekt_receipts::PREFIX) {
        return Ok(());
    }
    let install = match &req.lan_origin {
        LanOrigin::Install(id) => Some(id.as_str()),
        _ => None,
    };
    let key = receipt_key(req, |id| {
        let pairing = crate::backend::storage::wan_identity::global()?.lan_pairing_get(id).ok().flatten()?;
        agentmux_common::jekt_sign::decode_public_key_b64(&pairing.public_key)
    });
    let proof = Proof { agent: req.source_agent.as_deref().unwrap_or(""), install, key };
    match jekt_receipts::take(&req.message, &proof) {
        Taken::Kept(kept) => {
            tracing::info!(source = ?req.source_agent, state = ?kept.state, "a receipt for a message sent from here");
            if let Some(msg) = jekt_receipts::msg_of(&req.message) {
                jekt_receipts::tell_sender(&crate::backend::reactive::get_global_handler(), &msg, &kept);
            }
        }
        // seen, not debug: a sender whose receipts never settle anything must show why
        Taken::Dropped(why) => tracing::info!(source = ?req.source_agent, why, tier = ?req.delivery_tier, origin = origin_kind(&req.lan_origin), lan_verified = ?req.lan_verified, "a receipt was dropped"),
        Taken::NotAReceipt => return Ok(()),
    }
    Err(serde_json::json!({
        "success": true,
        "receipt": true,
        "request_id": req.request_id.clone().unwrap_or_default(),
        "timestamp": agentmux_common::time::now_ms_u64(),
    }))
}

/// The public key a receipt is checked against: the key of the install the transport proved the request came from (its envelope held),
/// from the pairing stored for it (`pairing_key`) or, for an install the account lists, the key its envelope came with
/// ([`account_instance`]). A receipt is made by the peer's srv with its install key and no agent's token, so it carries no agent
/// signature and its `lan_verified` is never `Some(true)`: the install the envelope proves is what ties it to a key. A signature that
/// was sent and failed still rules it out.
fn receipt_key(req: &InjectionRequest, pairing_key: impl FnOnce(&str) -> Option<[u8; 32]>) -> Option<[u8; 32]> {
    use crate::backend::reactive::types::LanOrigin;
    let LanOrigin::Install(id) = &req.lan_origin else { return None };
    if req.delivery_tier.as_deref() != Some("lan") || req.lan_verified == Some(false) {
        return None;
    }
    pairing_key(id).or_else(|| account_instance(req, id).map(|(_, key, _)| key))
}

/// What the transport proved of where a request came from, in a word, for a log line.
fn origin_kind(origin: &crate::backend::reactive::types::LanOrigin) -> &'static str {
    use crate::backend::reactive::types::LanOrigin;
    match origin {
        LanOrigin::Install(_) => "install",
        LanOrigin::NoEnvelope => "no envelope",
        _ => "other",
    }
}

/// The person id a quote must name for a pairing: none for one of the person's own machines, and the person the pairing is
/// with for another person's.
///
/// Another of my own machines is the same person whatever id it signs: each machine keeps the person id it was given, and two
/// machines paired as "my own" adopt the smaller of their two, so a machine's id can change after it paired with another
/// (niche adopted a smaller id, and stockroom's record of niche still held the older one). A quote that named the id this
/// machine stored then arrived `unattested` although the machine that typed it is one of mine. The instance key is still
/// checked.
fn quote_person<'a>(relation: Relation, stored_person: &'a str) -> Option<&'a str> {
    match relation {
        Relation::Own => None,
        Relation::Other => Some(stored_person),
    }
}

/// The person, instance key and relation of the paired install a verified LAN message came from: what ties its instance to a
/// person.
fn paired_instance(req: &InjectionRequest) -> Option<(String, [u8; 32], Relation)> {
    use crate::backend::reactive::types::LanOrigin;
    let LanOrigin::Install(id) = &req.lan_origin else { return None };
    if req.delivery_tier.as_deref() != Some("lan") || req.lan_verified != Some(true) {
        return None;
    }
    let stored = crate::backend::storage::wan_identity::global().and_then(|w| w.lan_pairing_get(id).ok().flatten());
    if let Some(pairing) = stored {
        return Some((pairing.person_id, agentmux_common::jekt_sign::decode_public_key_b64(&pairing.public_key)?, pairing.relation));
    }
    account_instance(req, id)
}

/// An install the signed-in account lists live and whose envelope held is one of my own machines though no pairing is stored for it: its
/// key is the one that envelope came with (the gate sets it only for such an install, and only when it is the install's own key), and
/// it names no person, as for a pairing as my own.
fn account_instance(req: &InjectionRequest, id: &str) -> Option<(String, [u8; 32], Relation)> {
    let key = **req.lan_account_key.as_ref()?;
    (agentmux_common::jekt_sign::wan_instance_id(&key) == id).then(|| (String::new(), key, Relation::Own))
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
    // A quote is checked against the key of the paired install the message came from, and for another person's machine only for
    // the person that pairing is with (for one of my own machines, whatever id it signs: `quote_person`).
    let paired = paired_instance(req);
    let quote_tie = paired.as_ref().map(|(person, key, relation)| QuoteTie { key: *key, person: quote_person(*relation, person.as_str()) });
    let seal_secret = jekt_v2::install_seal_secret();
    let expect = Expect { msgid: &msgid, source: &source, target: &req.target_agent, key: key.as_deref(), now: now_unix_secs(), window_secs: LAN_SIG_MAX_AGE_SECS, quote_tie, seal_secret: seal_secret.as_ref() };
    match jekt_v2::open(&req.message, &expect) {
        Inbound::Plain => Ok(()),
        Inbound::Unsigned(text) => {
            keep_as_arrived(req, text);
            Ok(())
        }
        Inbound::V2 { text, delivery } => {
            keep_as_arrived(req, text);
            req.priority = Some(delivery.priority.to_string());
            if delivery.reply == "none" {
                req.reply = Some("none".to_string());
            }
            // A deadline its sender asked for holds here as the relay's does: a message held for later is dropped, not delivered after it.
            if let Some(at) = req.arrived_as.as_deref().and_then(jekt_v2::asked_deadline).map(|secs| secs.saturating_mul(1000)) {
                req.expires_at_ms = Some(req.expires_at_ms.map_or(at, |sent| sent.min(at)));
            }
            req.v2 = Some(delivery);
            super::lan_v2_copy::answer_copy(req) // a copy of a message already taken is answered, not delivered again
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

/// The envelope gives way to its words, and is kept for a hop on to another AgentMux (`as_it_can_be_checked`).
fn keep_as_arrived(req: &mut InjectionRequest, words: String) {
    req.arrived_as = Some(std::mem::replace(&mut req.message, words).into_boxed_str());
}

/// `req` as another AgentMux on this computer can check it for itself. Its LAN signature was made over the envelope it arrived as,
/// so that is what goes on, not the words it was opened into, which would fail the signature. A sealed body is sealed to this
/// install, so no other could open it: its words go on with no LAN signature, unproven rather than failing one. One that
/// did not check out here does not go on at all (`false`).
pub(super) fn as_it_can_be_checked(req: &mut InjectionRequest) -> bool {
    let Some(envelope) = req.arrived_as.take() else { return true };
    if req.delivery_tier.as_deref() != Some("lan") {
        return true;
    }
    if crate::backend::jekt_v2::is_sealed(&envelope) {
        if req.lan_verified == Some(false) {
            return false;
        }
        req.lan_sig = None;
        req.lan_sig_v2 = None;
    } else {
        req.message = envelope.into();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_install_the_account_lists_is_one_of_mine_by_the_key_its_envelope_came_with_and_by_no_other() {
        let key = [7u8; 32];
        let id = agentmux_common::jekt_sign::wan_instance_id(&key);
        let mut req = InjectionRequest::default();
        assert!(account_instance(&req, &id).is_none(), "the gate gave no key: nothing ties the install to a person");
        req.lan_account_key = Some(Box::new(key));
        assert_eq!(account_instance(&req, &id), Some((String::new(), key, Relation::Own)));
        assert!(account_instance(&req, "some-other-install").is_none(), "a key is the install's only when its id is the install's");
    }

    #[test]
    fn a_receipt_is_checked_against_the_key_of_the_install_its_envelope_proves_with_no_agent_signature_needed() {
        use crate::backend::reactive::types::LanOrigin;
        let lan = |origin: LanOrigin, verified: Option<bool>| InjectionRequest {
            delivery_tier: Some("lan".into()),
            lan_origin: origin,
            lan_verified: verified,
            ..Default::default()
        };
        let paired = |_: &str| Some([5u8; 32]);
        let none = |_: &str| None;
        assert_eq!(receipt_key(&lan(LanOrigin::Install("i".into()), None), paired), Some([5u8; 32]), "a srv-made receipt has no agent signature");
        assert_eq!(receipt_key(&lan(LanOrigin::Install("i".into()), Some(true)), paired), Some([5u8; 32]));
        assert_eq!(receipt_key(&lan(LanOrigin::Install("i".into()), Some(false)), paired), None, "a signature that failed rules it out");
        assert_eq!(receipt_key(&lan(LanOrigin::NoEnvelope, None), paired), None, "no install proven");
        let host = InjectionRequest { delivery_tier: Some("host".into()), lan_origin: LanOrigin::Install("i".into()), ..Default::default() };
        assert_eq!(receipt_key(&host, paired), None, "not a LAN request");
        let mut listed = lan(LanOrigin::Install(agentmux_common::jekt_sign::wan_instance_id(&[7u8; 32])), None);
        assert_eq!(receipt_key(&listed, none), None, "no pairing and no key from the account");
        listed.lan_account_key = Some(Box::new([7u8; 32]));
        assert_eq!(receipt_key(&listed, none), Some([7u8; 32]), "an install the account lists, by the key its envelope came with");
    }

    #[test]
    fn a_quote_from_one_of_my_own_machines_names_no_person_and_another_persons_must() {
        // The stored id is whatever the peer claimed at pairing; the quote carries the id its machine has now.
        assert_eq!(quote_person(Relation::Own, "loc:old-id"), None);
        assert_eq!(quote_person(Relation::Other, "loc:their-id"), Some("loc:their-id"));
    }
}
