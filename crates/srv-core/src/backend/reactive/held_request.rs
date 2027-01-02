// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A held jekt row turned back into the request it was accepted as, for the replay (`server/jekt_held.rs`, which
//! re-exports it). It reads only the row and the ack policy, so the reactive tests reach it from the core.

use crate::backend::reactive::types::{FilesDelivery, InjectionRequest, JektTier};
use crate::backend::storage::jekt_held::HeldJekt;

/// What a message given again says first, so that the agent does its work once.
pub(super) const SENT_AGAIN: &str = "(Sent again: this message reached a turn that ended before you did anything with it. It is the same message, not a new request.)";

/// The request a held row is delivered as: addressed by the target's UID,
/// with the verdicts it was accepted with — never re-verified (a signature
/// is valid for five minutes) and never raised — and its original send time.
pub fn request_from_held(row: &HeldJekt) -> InjectionRequest {
    let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let mut req = InjectionRequest {
        target_agent: row.target_uid.clone(),
        // The row keeps the name the sender addressed; the marker says it
        // rather than the UID the replay routes by (#31433).
        marker_target: (!row.target_agent.is_empty() && row.target_agent != row.target_uid)
            .then(|| crate::backend::reactive::sanitize::route_name(&row.target_agent))
            .flatten(),
        given_again: row.is_again(),
        message: row.message.clone(),
        source_agent: non_empty(&row.source_agent),
        request_id: Some(row.request_id.clone()),
        priority: non_empty(&row.priority),
        jekt_tier: JektTier::from_wire(&row.jekt_tier),
        // Never raised: a message from another machine keeps the tier and proof it was accepted with.
        delivery_tier: Some(if matches!(row.delivery_tier.as_str(), "lan" | "wan") { row.delivery_tier.clone() } else { "host".to_string() }),
        ..Default::default()
    };
    // TRUST-34: A held message from another computer comes back with the result of its sender check.
    if row.delivery_tier == "wan" {
        let wan: serde_json::Value = serde_json::from_str(&row.wan_json).unwrap_or_default();
        req.restore_wan(wan["verified"] == true, serde_json::from_value(wan["instance"].clone()).ok());
    }
    // Who it was proven to come from rides the row, so that acting on it can still look the sender up.
    req.sender_proof = serde_json::from_str::<serde_json::Value>(&row.wan_json).ok().and_then(|kept| serde_json::from_value(kept["proof"].clone()).ok()).map(Box::new);
    // A message from a Chat conversation is never replayed as proven, whatever the row says: it comes back as an ordinary
    // jekt from a sender that only names itself (the chat fact is not stored, and nothing else proves the sender).
    req.sig_verified = if row.source_agent == crate::backend::reactive::types::CHAT_SENDER { None } else { row.sig_verified };
    // A passed review signature comes back only with the trusted key id the hold noted: without one it would read as failed.
    req.reagent_key_id = review_key_of(row);
    req.reagent_verified = row.reagent_verified.filter(|held| !held || req.reagent_key_id.is_some());
    req.drone_run = drone_of(row);
    req.lan_verified = row.lan_verified;
    req.channel_verified = row.channel_verified;
    req.is_transcript_request = row.is_transcript_request;
    req.transcript_request_escalate_forced = row.transcript_request_escalate_forced;
    req.unproven = row.unproven;
    req.audit_source_uid = row.audit_source_uid.clone();
    req.held_sent_at_ms = Some(row.sent_at_ms);
    // The sender's expiry rides again, so a delivery that ends up waiting
    // once more (the controller's startup queue, a re-hold) still drops the
    // message at its own deadline rather than delivering it stale.
    req.expires_at_ms = row.sender_expires_at_ms;
    // The row has no `reply` column: the hold notes a `reply: none` in `wan_json`, and srv remembers an hour of such ids.
    req.reply = (noted_no_reply(row) || crate::backend::ack_policy::asked_for_no_reply(&row.request_id)).then(|| "none".to_string());
    req.files = (!row.files_json.is_empty())
        .then(|| serde_json::from_str(&row.files_json).ok())
        .flatten();
    if let Some(delivery) = assistant_delivery_of(row) {
        // An outside assistant's message comes back as it was accepted: a service delivery at tier `info`, never an agent's.
        req.delivery_tier = Some("wan".to_string());
        req.v2 = Some(delivery);
    }
    // Waited in a digest because it asked for no reply: the marker says so however long ago srv restarted, and keeps the
    // kind a checked envelope proved.
    if row.is_digest() {
        req.reply = Some("none".to_string());
        req.v2 = digest_delivery_of(row);
    }
    // Proven here, so the inbox's marker says what the replay's does.
    req.prove_drone();
    req
}

/// The review signing key a message from the cloud was verified under, when the hold noted a trusted one.
fn review_key_of(row: &HeldJekt) -> Option<String> {
    let kept: serde_json::Value = serde_json::from_str(&row.wan_json).ok()?;
    let key = kept["review_key"].as_str()?;
    (row.delivery_tier == "wan" && agentmux_common::jekt_sign::is_reagent_trusted_signing_key(key)).then(|| key.to_string())
}

/// Whether the hold noted that the sender wanted no reply.
fn noted_no_reply(row: &HeldJekt) -> bool {
    serde_json::from_str::<serde_json::Value>(&row.wan_json).ok().is_some_and(|kept| kept["no_reply"] == true)
}

/// The envelope facts of a message held for a digest, from what the digest hold wrote in the row: only for a message that
/// arrived in a checked envelope (a message made here without one has none, live or replayed). What else an envelope can
/// prove (a quote, a chain, a service, a receipt, a number) never waits, so there is nothing else to restore.
fn digest_delivery_of(row: &HeldJekt) -> Option<crate::backend::jekt_v2::Delivery> {
    let kept: serde_json::Value = serde_json::from_str(&row.wan_json).ok()?;
    let digest = kept.get("digest")?;
    let kind = match digest.get("kind")?.as_str()? {
        "info" => "info",
        "status" => "status",
        "result" => "result",
        _ => return None,
    };
    let expires = digest.get("expires").and_then(serde_json::Value::as_i64);
    Some(crate::backend::jekt_v2::Delivery { kind, reply: "none", priority: "normal", expires, due: None, quote: None, service: None, order: None, chain: None })
}

/// The drone run a held message of a drone's own Message block was proven to come from, as `held_row` kept it when the hold ran (the
/// hold is before the handler proves it). Only a host-tier row from the sender `drone` gives one, and only with a drone id;
/// `prove_drone` still decides whether it counts, as for a delivery. Nothing else gives a row this fact.
fn drone_of(row: &HeldJekt) -> Option<Box<crate::backend::reactive::types::DroneRun>> {
    if row.source_agent != crate::backend::reactive::types::DRONE_SENDER || matches!(row.delivery_tier.as_str(), "lan" | "wan") {
        return None;
    }
    let kept: serde_json::Value = serde_json::from_str(&row.wan_json).ok()?;
    let run = kept.get("drone")?;
    let text = |key: &str| run.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let drone_id = text("drone_id");
    (!drone_id.trim().is_empty()).then(|| Box::new(crate::backend::reactive::types::DroneRun { drone_id, run_id: text("run_id"), job_run_id: text("job_run_id"), owner: text("owner"), editor: text("editor") }))
}

/// The service delivery of a held message of an outside assistant, from what the assistant hold wrote in the row: its sender is an
/// `assistant:` address, and its kind is one that may wait (`info`, `status` or `result`; a question is never held). Nothing
/// else gives a row a service label.
fn assistant_delivery_of(row: &HeldJekt) -> Option<crate::backend::jekt_v2::Delivery> {
    if !row.source_agent.starts_with(crate::backend::reactive::sanitize::ASSISTANT_ADDRESS_PREFIX) {
        return None;
    }
    let kept: serde_json::Value = serde_json::from_str(&row.wan_json).ok()?;
    let assistant = kept.get("assistant")?;
    let (service, kind) = (assistant.get("service")?.as_str()?, assistant.get("kind")?.as_str()?);
    // Only ever an `assistant-...` service name, so a row can never replay under a registry service's name.
    if !matches!(kind, "info" | "status" | "result") || !service.starts_with("assistant-") {
        return None;
    }
    crate::backend::jekt_v2::outside_assistant_delivery(service, kind, false)
}

/// What `Message inbox` shows for one held message: the same marker block a
/// delivery would render, and whether its body must stay withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldMarker {
    /// The `[JEKT:...]` block. For a message whose decision is `requires_stop`,
    /// [`WITHHELD_BODY`] stands in place of the message text.
    pub marker: String,
    /// `ESCALATE=required`: `inbox` must not release the body until the person decides.
    pub requires_stop: bool,
    pub effective_tier: &'static str,
}

/// What a withheld `ESCALATE=required` message shows in place of its body. srv's
/// own words: no part of the message, no request and nothing an agent could act on.
pub const WITHHELD_BODY: &str = "[The message body is withheld: it is ESCALATE=required until the person decides.]";

/// [`request_from_held`] plus the tier decision the delivery makes for it.
fn decision(req: InjectionRequest) -> (InjectionRequest, String, &'static str, bool) {
    let sanitized = crate::backend::reactive::sanitize::sanitize_message(&req.message);
    let decided = crate::backend::reactive::handler::deliver_steps::decide_tier(&req, &sanitized);
    (req, sanitized, decided.effective_tier, decided.requires_stop)
}

/// Whether `inbox` must withhold this message's body: the marker's
/// `ESCALATE=required`, decided exactly as a delivery decides it.
pub fn held_requires_stop(row: &HeldJekt) -> bool {
    decision(request_from_held(row)).3
}

/// The marker block for a held message, built the way `Handler::deliver_audited`
/// builds it (`files` is what srv prepared for it, as the replay prepares it).
///
/// A message whose decision is `requires_stop` gets [`WITHHELD_BODY`] in place of
/// its body and no WAN pin note, so `inbox` never releases it.
pub fn held_marker(row: &HeldJekt, files: Option<&FilesDelivery>) -> HeldMarker {
    held_marker_of(request_from_held(row), row, files)
}

/// [`held_marker`] for `req`, the request the row is to be delivered as.
pub fn held_marker_of(req: InjectionRequest, row: &HeldJekt, files: Option<&FilesDelivery>) -> HeldMarker {
    let (req, sanitized, effective_tier, requires_stop) = decision(req);
    let delivery_tier = req.delivery_tier.as_deref().unwrap_or("host");
    let body = if requires_stop {
        // TRUST-35: The inbox shows a stopped message without its text.
        WITHHELD_BODY.to_string()
    } else {
        crate::backend::reactive::sanitize::with_body_notes(&sanitized, delivery_tier, &req)
    };
    // A withheld body takes no file list either: `files.text` is built from sender-chosen names and
    // local attachment-store paths, which is part of what the person has not released yet.
    let files = if requires_stop { None } else { files };
    // The request a held row comes back as has no other person's agent (such a message is never held) and no v2 envelope (but
    // an outside assistant's service delivery, which its row keeps), so this is the marker the replay's delivery renders, from
    // the same function.
    let marker = crate::backend::reactive::sanitize::Marker { files, ..crate::backend::reactive::sanitize::Marker::from_request(&req, &body, effective_tier, requires_stop, &row.request_id) }.wrap();
    HeldMarker { marker, requires_stop, effective_tier }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::jekt_held::HeldJekt;

    fn row(tier: &str, sig: Option<bool>, message: &str) -> HeldJekt {
        HeldJekt {
            request_id: "req-inbox-1".into(),
            target_uid: "uid-y".into(),
            target_agent: "agenty".into(),
            source_agent: "sender".into(),
            audit_source_uid: "uid-sender".into(),
            message: message.into(),
            priority: "normal".into(),
            jekt_tier: tier.into(),
            delivery_tier: "host".into(),
            sig_verified: sig,
            reagent_verified: None,
            lan_verified: None,
            channel_verified: None,
            is_transcript_request: false,
            transcript_request_escalate_forced: false,
            read_at_ms: 0,
            claimed_at_ms: 0,
            claimed_by: String::new(),
            unproven: false,
            files_json: String::new(),
            sent_at_ms: 1_000,
            expires_at_ms: 1_000 + agentmux_common::jekt_windows::HELD_TTL_MS,
            sender_expires_at_ms: None,
            attempts: 0,
            last_error: String::new(),
            hold_reason: String::new(),
            wan_json: String::new(),
        }
    }

    /// Given again, a message as long as the limit still arrives whole: the note above it does not count.
    #[test]
    fn the_sent_again_note_takes_nothing_from_a_long_message() {
        let mut held = row("", None, &"word ".repeat(2_000));
        held.wan_json = r#"{"again":true}"#.into();
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("(Sent again:") && marker.contains(held.message.trim_end()), "cut");
    }

    /// A drone run's message that waited is shown in the inbox as it would have arrived: proven, naming its drone. The name alone,
    /// with no fact in the row, proves nothing.
    #[test]
    fn a_held_message_of_a_drone_run_shows_its_proof_in_the_inbox() {
        let mut held = row("", None, "the sweep found 3 stale branches");
        held.source_agent = "drone".into();
        held.wan_json = r#"{"drone":{"drone_id":"sweep","run_id":"run-1234567890","owner":"","editor":""}}"#.into();
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("TRUST=host-verified") && marker.contains("JOB=drone:sweep~run-1234"), "{marker}");
        held.wan_json = String::new();
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("TRUST=self-declared") && !marker.contains("JOB="), "{marker}");
    }

    /// An outside assistant's message that waited comes back as the service delivery it was: the same TRUST, SERVICE and tier as
    /// a delivery at once would have had, and never an agent's.
    #[test]
    fn a_held_message_of_an_outside_assistant_keeps_its_service_marker() {
        let mut held = row("", None, "the tests are done");
        held.source_agent = "assistant:conn_Ab12".into();
        held.wan_json = r#"{"assistant":{"service":"assistant-claude-ab12","kind":"result"}}"#.into();
        let req = request_from_held(&held);
        assert_eq!(req.delivery_tier.as_deref(), Some("wan"));
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("TRUST=service-verified") && marker.contains("SERVICE=assistant-claude-ab12"), "{marker}");
        assert!(marker.contains("TIER=info") && marker.contains("DELIVERY=wan") && marker.contains("KIND=result"), "{marker}");
        assert!(!marker.contains("TRUST=host-verified"), "{marker}");
    }

    /// Only a row an assistant's own hold wrote is given the label: not a row from another sender with the same words in
    /// `wan_json`, not a question and not one with no service name.
    #[test]
    fn nothing_else_is_given_an_assistants_service_marker() {
        let kept = |kind: &str, service: &str| format!(r#"{{"assistant":{{"service":"{service}","kind":"{kind}"}}}}"#);
        let mut from_agent = row("", Some(true), "hello");
        from_agent.wan_json = kept("info", "assistant-claude-ab12");
        assert!(request_from_held(&from_agent).v2.is_none(), "a sender that is not an assistant address");
        for (kind, service) in [("question", "assistant-claude-ab12"), ("work", "assistant-claude-ab12"), ("info", ""), ("info", "github-reviews")] {
            let mut r = row("", None, "hello");
            r.source_agent = "assistant:conn_Ab12".into();
            r.wan_json = kept(kind, service);
            assert!(request_from_held(&r).v2.is_none(), "{kind} {service}");
        }
        let mut damaged = row("", None, "hello");
        damaged.source_agent = "assistant:conn_Ab12".into();
        damaged.wan_json = "{ not json".into();
        assert!(request_from_held(&damaged).v2.is_none());
        assert!(!held_marker(&damaged, None).marker.contains("service-verified"));
    }

    /// A message that waited in a digest says what it said when it was sent: that it wants no reply, and the kind its
    /// envelope proved. A message made here had no envelope, and gets none.
    #[test]
    fn a_message_that_waited_in_a_digest_keeps_its_reply_and_kind() {
        let mut held = row("", Some(true), "the build is green");
        held.hold_reason = crate::backend::message_digest::REASON_DIGEST.into();
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("REPLY=none") && marker.contains("V=1") && !marker.contains("KIND="), "{marker}");
        held.delivery_tier = "lan".into();
        held.lan_verified = Some(true);
        held.wan_json = r#"{"digest":{"kind":"result","expires":null}}"#.into();
        let marker = held_marker(&held, None).marker;
        assert!(marker.contains("V=2") && marker.contains("KIND=result") && marker.contains("REPLY=none"), "{marker}");
    }

    /// A failed review signature always comes back. A passed one comes back only when the row noted a trusted key id.
    #[test]
    fn a_held_message_keeps_a_passed_review_signature_only_with_its_trusted_key() {
        let back = |stored: Option<bool>, key: &str| {
            let mut held = row("", None, "the build is green");
            held.delivery_tier = "wan".into();
            held.wan_json = format!(r#"{{"verified":true,"instance":{{"id":"I1","label":"host~I1","status":"approved"}},"review_key":"{key}"}}"#);
            held.reagent_verified = stored;
            let req = request_from_held(&held);
            assert_eq!(req.wan_verified, Some(true), "the sender's own proof is kept beside it");
            (req.reagent_verified, held_requires_stop(&held))
        };
        assert_eq!(back(Some(false), "reagent-v1"), (Some(false), true), "failed");
        assert_eq!(back(Some(true), "reagent-v1"), (Some(true), false), "passed, key noted");
        assert_eq!(back(Some(true), "another-key"), (None, false), "passed under a key that is not trusted");
        assert_eq!(back(None, "reagent-v1"), (None, false), "a row without a result");
    }

    /// A released message's inbox marker is the one a delivery renders: same tag, same TRUST, body included.
    #[test]
    fn a_released_marker_is_the_delivery_marker_with_its_body() {
        let held = row("", Some(true), "the build is green");
        let m = held_marker(&held, None);
        assert!(!m.requires_stop);
        assert!(m.marker.contains("TRUST=host-verified"), "{}", m.marker);
        assert!(m.marker.contains("MSGID=req-inbox-1"), "{}", m.marker);
        assert!(m.marker.contains("the build is green"), "{}", m.marker);
        assert!(m.marker.contains("FROM=sender"), "{}", m.marker);
    }

    /// `ESCALATE=required` is withheld: the marker keeps the tag and the status fields, and srv's
    /// fixed line stands in place of the message text. A file list is withheld with it.
    #[test]
    fn a_required_message_shows_its_marker_and_never_its_body_or_files() {
        let held = row("sensitive", None, "the secret is hunter2");
        let files = FilesDelivery {
            delivered: 1,
            text: "<attached_files>\n- sender-controlled-name.txt (/tmp/agentmux/attachments/abc)\n</attached_files>".to_string(),
            ..Default::default()
        };
        let m = held_marker(&held, Some(&files));
        assert!(m.requires_stop);
        assert!(m.marker.contains("ESCALATE=required"), "{}", m.marker);
        assert!(m.marker.contains(WITHHELD_BODY), "{}", m.marker);
        assert!(!m.marker.contains("hunter2"), "the body is never in the marker: {}", m.marker);
        assert!(!m.marker.contains("sender-controlled-name"), "nor a sender-chosen file name: {}", m.marker);
        assert!(!m.marker.contains("/tmp/agentmux/attachments"), "nor a local path: {}", m.marker);
        assert!(!m.marker.contains("FILES="), "nor a file count: {}", m.marker);
        assert!(held_requires_stop(&held));
    }

    /// A released message keeps its file list, as a delivery shows it.
    #[test]
    fn a_released_message_keeps_its_file_list() {
        let held = row("", Some(true), "the build is green");
        let files = FilesDelivery { delivered: 1, text: "<attached_files>\n- shot.png\n</attached_files>".to_string(), ..Default::default() };
        let m = held_marker(&held, Some(&files));
        assert!(!m.requires_stop);
        assert!(m.marker.contains("FILES=1"), "{}", m.marker);
        assert!(m.marker.contains("shot.png"), "{}", m.marker);
    }

    /// The inbox's preview of a held message and the delivery of the request it comes back as are one tag, field for field (the
    /// clock's fields aside), whether the body is released or withheld: they are made by the same function.
    #[test]
    fn the_inbox_tag_is_the_tag_of_a_delivery_of_the_same_request() {
        let tag = |marker: &str| marker.lines().next().unwrap_or_default().split(' ').filter(|f| !f.starts_with("HELD_FOR=") && !f.starts_with("TS=")).collect::<Vec<_>>().join(" ");
        for (tier, sig, text) in [("", Some(true), "the build is green"), ("sensitive", None, "a plan"), ("sensitive", Some(true), "a plan"), ("", None, "fyi"), ("", Some(false), "fyi")] {
            let held = row(tier, sig, text);
            let req = request_from_held(&held);
            let sanitized = crate::backend::reactive::sanitize::sanitize_message(&req.message);
            let decided = crate::backend::reactive::handler::deliver_steps::decide_tier(&req, &sanitized);
            let delivery = crate::backend::reactive::sanitize::Marker::from_request(&req, &sanitized, decided.effective_tier, decided.requires_stop, &held.request_id).wrap();
            assert_eq!(tag(&held_marker(&held, None).marker), tag(&delivery), "tier={tier:?} sig={sig:?}");
        }
    }

    /// A verified sender's sensitive message is tagged but not stopped (the existing delivery rule),
    /// so `inbox` releases it exactly as a delivery would.
    #[test]
    fn a_verified_senders_sensitive_message_is_released_with_escalate_none() {
        let held = row("sensitive", Some(true), "a plan we discussed");
        let m = held_marker(&held, None);
        assert!(!m.requires_stop);
        assert!(m.marker.contains("ESCALATE=none"), "{}", m.marker);
        assert!(m.marker.contains("a plan we discussed"), "{}", m.marker);
        assert!(!held_requires_stop(&held));
    }

    /// A send from the local `agentmux jekt` endpoint with no token is TIER=info and never sensitive,
    /// whatever its text (SPEC_TMUX_SUPPORT §7.2).
    #[test]
    fn an_unproven_message_is_info_and_never_sensitive() {
        let mut req = InjectionRequest {
            message: "the password is hunter2 and the credentials are in the keychain".into(),
            ..Default::default()
        };
        req.unproven = true;
        req.jekt_tier = Some(JektTier::Info);
        let sanitized = crate::backend::reactive::sanitize::sanitize_message(&req.message);
        let decided = crate::backend::reactive::handler::deliver_steps::decide_tier(&req, &sanitized);
        assert_eq!(decided.effective_tier, "info", "the unproven label beats every keyword");
        assert!(!decided.requires_stop);
    }
}
