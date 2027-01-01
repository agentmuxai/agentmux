// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who sets each field of a request: its sender, or only this srv. A field only this srv sets is never read from a request, so
//! no sender can write the result of its own check.
//!
//! The list names every field of `InjectionRequest` and has no `..`: a new field does not compile here until it is put on one
//! side. That is why this is a test over the whole struct and not a proof: the rule is about how the struct is read, and a
//! field nobody thought of is the case that matters.

use super::types::InjectionRequest;
use serde_json::json;

/// Reads a request in which the sender wrote every field of `srv`, and checks that each is still what an empty request has.
macro_rules! only_srv_sets {
    (sender: $($theirs:ident),+; srv: $($ours:ident = $written:expr),+ $(,)?) => {{
        let mut body = json!({ "target_agent": "agent1", "message": "hello" });
        $(body[stringify!($ours)] = json!($written);)+
        let read: InjectionRequest = serde_json::from_value(body).expect("what a sender may not set is ignored, not refused");
        let InjectionRequest { $($theirs: _,)+ $($ours,)+ } = read;
        let empty = InjectionRequest::default();
        $(assert_eq!(format!("{:?}", $ours), format!("{:?}", empty.$ours), "a sender set `{}`", stringify!($ours));)+
    }};
}

#[test]
fn a_sender_sets_no_field_that_only_this_srv_sets() {
    only_srv_sets!(
        sender: target_agent, message, source_agent, request_id, priority, reply, in_reply_to, terms, jekt_tier, delivery_tier,
            forward_hops, ts_secs, jekt_sig, reagent_sig, reagent_key_id, reagent_msg_id, reagent_ts_secs, lan_sig, source_channel,
            channel_sig, source_uid, channel_sig_v2, lan_sig_v2, wan_sig, wan_source_host, files, expires_at_ms;
        srv:
            // What each check came to, and what it was made with.
            sig_verified = true,
            reagent_verified = true,
            reagent_expired = true,
            lan_verified = true,
            channel_verified = true,
            wan_verified = true,
            wan_instance = json!({ "id": "i", "label": "l", "status": "approved" }),
            wan_reason = "r",
            wan_detail = "d",
            lan_signer_key = json!([1, 2, 3]),
            lan_account_key = vec![7; 32],
            // Who it came from, as this srv found out.
            chat = json!({ "conversation": "c" }),
            scheduler_fire = json!({ "job_id": "j", "job": "j", "proof_uid": "u", "runs_for": "a" }),
            drone_run = json!({ "drone_id": "d", "run_id": "r", "job_run_id": "", "owner": "", "editor": "" }),
            unproven = true,
            audit_source_uid = "u",
            lan_claimed_uid = "u",
            lan_person = json!({ "id": "acct:1", "name": "n", "handle": "h", "relation": "own", "paired": true }),
            lan_origin = json!({ "Install": "i" }),
            sender_proof = json!({ "Here": { "uid": "u" } }),
            // What the message is, and how it is carried here.
            is_transcript_request = true,
            transcript_request_escalate_forced = true,
            v2 = json!({ "kind": "work", "reply": "none", "priority": "urgent" }),
            arrived_as = "x",
            marker_target = "someone-else",
            given_again = true,
            resent = true,
            held_sent_at_ms = 1,
            route_install = "i",
            files_delivery = json!({ "delivered": 1, "text": "t" }),
            cloud_files = json!([]),
    );
}
