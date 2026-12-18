// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sending a message again (Jekt 2.1, section 4.2): a Jekt v2 message to a LAN peer is kept in the outbox
//! (`backend::jekt_outbox`) as it was sent, and this loop makes the next attempt when its delay has passed and no receipt has
//! settled it: the same id, the same words, a new `created` and `attempt`, and a new signature (`lan_v2::wrap_again`). A message
//! that ends with nothing learned is told to its sending agent once (`gave up`).
//!
//! One sender for a message: while a message is in the outbox the hold for a silent or down peer (`peer_hold`) leaves it alone.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::backend::jekt_outbox::{self, Row, Step};

/// How often the outbox is looked at, and how many entries one look takes up.
const EVERY: Duration = Duration::from_secs(5);
const PER_PASS: usize = 8;
/// A message whose peer is not on the LAN now is asked about again after this many seconds, and no attempt is counted.
const PEER_ABSENT_RETRY_SECS: i64 = 30;

/// Look at the outbox every few seconds. Installed after `AppState` exists.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            pass(&state).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Messages whose peer was not found, and the time to look for it again.
fn absent() -> std::sync::MutexGuard<'static, HashMap<String, i64>> {
    static MAP: std::sync::LazyLock<Mutex<HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);
    MAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// One look: what is due is sent again, ended, or looked at again later.
pub(crate) async fn pass(state: &AppState) {
    let now = now_unix_secs();
    let rows = tokio::task::spawn_blocking(move || jekt_outbox::due(now, PER_PASS)).await.unwrap_or_default();
    for row in rows {
        settle(state, &row, now).await;
    }
}

async fn settle(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    match jekt_outbox::step(msg, now) {
        Step::Send if absent().get(msg).is_some_and(|until| *until > now) => {}
        Step::Send => send_again(state, row, now).await,
        Step::Wait | Step::Done => jekt_outbox::changed(msg, now),
        Step::End(how) => {
            tracing::info!(msg, how, "a Jekt v2 message ended with no receipt that settled it");
            crate::backend::jekt_receipts::tell_ended(&crate::backend::reactive::get_global_handler(), msg, how);
            jekt_outbox::ended(msg, now);
            absent().remove(msg);
        }
    }
}

/// The next attempt of `row`, to the peer that has its agent now. Nothing is counted when the peer is not found.
async fn send_again(state: &AppState, row: &Row, now: i64) {
    let msg = row.state.msg.as_str();
    let Ok(req) = serde_json::from_str::<InjectionRequest>(&row.request) else {
        tracing::warn!(msg, "an outbox row could not be read; it is ended");
        jekt_outbox::ended(msg, now);
        return;
    };
    let Some((url, auth_key)) = state.lan_discovery.find_agent_all(&req.target_agent, &state.http_client).await.into_iter().next() else {
        absent().insert(msg.to_string(), now + PEER_ABSENT_RETRY_SECS);
        return;
    };
    absent().remove(msg);
    let Some(again) = lan_v2::wrap_again(state, row, req.clone()) else {
        tracing::warn!(msg, "a message in the outbox can no longer be put in an envelope; it is ended");
        jekt_outbox::ended(msg, now);
        return;
    };
    let signed = lan_v2::sign_and_log(&state.mstore, &row.caller_uid, again, &url);
    let peer = ForwardPeer {
        url: &url,
        auth_key: &auth_key,
        kind: "lan-peer",
        channel: None,
        trust: EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified },
    };
    let outcome = forward_inject_to_peer(state, &req, &signed, peer).await;
    match &outcome {
        ForwardOutcome::Stale | ForwardOutcome::NoAnswer => state.lan_discovery.evict_agent(&req.target_agent),
        _ => {}
    }
    tracing::info!(msg, attempt = row.state.attempts + 1, answered = matches!(outcome, ForwardOutcome::Delivered(_)), "a message in the outbox was sent again");
    jekt_outbox::changed(msg, now_unix_secs());
}
