// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The computer's side of pairing a browser for AgentMux Away: "Pair a browser" (the one-time code), the list of paired
//! browsers and Disconnect.
//!
//! AgentMux Cloud holds the pairings; this asks it with the person's own sign-in. Everything here is the person's gesture at
//! this computer: the commands are the window's alone (never an agent, MuxAPI or a remote request), and nothing is offered
//! while "Allow AgentMux Away" (`away:allow`) is off.
//!
//! A pairing counts as this computer's only when this computer's own "Pair a browser" made it: its pairing id is kept here
//! when the code is made, and only such a pairing is listed, ended from here or let in.

use super::*;
use serde::Deserialize;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// The setting: whether this computer pairs browsers for AgentMux Away. Off by default; only the person changes it.
pub(crate) use crate::backend::viewer::away::SETTING_ALLOW_AWAY;

const OFF: &str = "FORBIDDEN: AgentMux Away is off on this computer. Turn on \"Allow AgentMux Away\" first";
const PERSON_ONLY: &str = "only the person at this computer can pair a browser or disconnect one";

/// Whether this computer's person allowed AgentMux Away.
pub(crate) fn away_allowed(state: &AppState) -> bool {
    state
        .config_watcher
        .get_settings()
        .extra
        .get(SETTING_ALLOW_AWAY)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[derive(Deserialize)]
struct OfferAnswer {
    #[serde(rename = "pairingId")]
    pairing_id: String,
    code: String,
    #[serde(rename = "expiresAt")]
    expires_at: i64,
}

#[derive(Deserialize)]
struct RelayPairing {
    #[serde(rename = "pairingId")]
    pairing_id: String,
    #[serde(rename = "computerId")]
    computer_id: String,
    #[serde(rename = "createdMs")]
    created_ms: i64,
    #[serde(default)]
    revoked: bool,
}

#[derive(Deserialize)]
struct ListAnswer {
    pairings: Vec<RelayPairing>,
}

/// The pairings this computer's own offers made, newest first. Any other is left out.
fn own_pairings(listed: Vec<RelayPairing>, mine: &str, made_here: &dyn Fn(&str) -> bool) -> Vec<AwayPairingInfo> {
    let mut out: Vec<AwayPairingInfo> = listed
        .into_iter()
        .filter(|p| p.computer_id == mine && made_here(&p.pairing_id))
        .map(|p| AwayPairingInfo { pairing_id: p.pairing_id, created_ms: p.created_ms, revoked: p.revoked })
        .collect();
    out.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| a.pairing_id.cmp(&b.pairing_id)));
    out
}

fn computer_id() -> Result<String, String> {
    crate::backend::fleet_source::install_id().ok_or_else(|| "UNAVAILABLE: this computer has no identity yet".to_string())
}

async fn cloud(state: &AppState) -> Result<(String, String), String> {
    let scheduler = crate::broker::get_global().ok_or("UNAVAILABLE: AgentMux Cloud is not reachable from here")?;
    let token = crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler)
        .await
        .ok_or("UNAVAILABLE: sign in to AgentMux Cloud to use AgentMux Away")?;
    Ok((crate::muxbus::gateway::rest_base_url(), token))
}

async fn offer(state: &AppState) -> Result<AwayOfferResult, String> {
    if !away_allowed(state) {
        return Err(OFF.to_string());
    }
    let computer = computer_id()?;
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .post(format!("{base}/api/remote/pairings/offer"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .json(&serde_json::json!({ "computerId": computer }))
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer; no code was made".to_string())?;
    match res.status().as_u16() {
        200..=299 => {}
        403 => return Err("FORBIDDEN: this computer is not signed in to AgentMux Cloud as you, so it cannot pair a browser".to_string()),
        429 => return Err("UNAVAILABLE: too many codes just now. Wait a few minutes".to_string()),
        _ => return Err("UNAVAILABLE: AgentMux Cloud did not make a code".to_string()),
    }
    let made: OfferAnswer = res.json().await.map_err(|_| "UNAVAILABLE: AgentMux Cloud did not make a code".to_string())?;
    // Kept before the code is shown: a browser is admitted only on a pairing id this computer made.
    state.mstore.away_offer_insert(&made.pairing_id, agentmux_common::time::now_ms()).map_err(|e| format!("away.offer: {e}"))?;
    tracing::info!("away: the person made a pairing code");
    Ok(AwayOfferResult { code: made.code, expires_at: made.expires_at })
}

async fn pairings(state: &AppState) -> Result<AwayPairingsResult, String> {
    let computer = computer_id()?;
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .get(format!("{base}/api/remote/pairings"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer".to_string())?;
    if !res.status().is_success() {
        return Err("UNAVAILABLE: AgentMux Cloud did not give the list of paired browsers".to_string());
    }
    let listed: ListAnswer = res.json().await.map_err(|_| "UNAVAILABLE: AgentMux Cloud did not give the list of paired browsers".to_string())?;
    let store = state.mstore.clone();
    // A read that fails is "not made here": a pairing is never shown on a guess.
    let made_here = move |id: &str| store.away_offer_known(id).unwrap_or(false);
    Ok(AwayPairingsResult { pairings: own_pairings(listed.pairings, &computer, &made_here) })
}

async fn revoke(state: &AppState, pairing_id: &str) -> Result<(), String> {
    // Only a pairing this computer made is this computer's to end.
    if !made_here(state, pairing_id) {
        return Err("NOT_FOUND: that browser was not paired from this computer".to_string());
    }
    // First, and whatever the relay answers: the person asked for this browser to stop, so its live views end now.
    let ended = state.viewer.away_end(pairing_id);
    if ended > 0 {
        tracing::info!(ended, "away: the person disconnected a paired browser; its live views ended");
    }
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .post(format!("{base}/api/remote/pairings/revoke"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .json(&serde_json::json!({ "pairingId": pairing_id }))
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer; the browser is still paired".to_string())?;
    match res.status().as_u16() {
        200..=299 => {
            tracing::info!("away: the person disconnected a paired browser");
            Ok(())
        }
        404 => Err("NOT_FOUND: that browser is no longer paired".to_string()),
        _ => Err("UNAVAILABLE: AgentMux Cloud did not end the pairing; the browser is still paired".to_string()),
    }
}

/// A browser's request to watch `agent`: let in only with "Allow AgentMux Away" on and on a pairing this computer's own offer made.
/// (The relay checks the browser's grant before it passes the request on; this is the computer's own half.)
#[allow(dead_code)] // the relay's stream route calls this and `view_allowed`
pub(crate) fn open_view(state: &AppState, pairing_id: &str, agent: &str) -> Result<crate::backend::viewer::FeedLease, crate::backend::viewer::away::AwayRefused> {
    state.viewer.away_open_feed(away_allowed(state), made_here(state, pairing_id), pairing_id, agent)
}

/// Whether a view already open may send one more frame or heartbeat: asked every time, never remembered from the open.
#[allow(dead_code)]
pub(crate) fn view_allowed(state: &AppState, pairing_id: &str) -> bool {
    state.viewer.away_still_allowed(away_allowed(state), made_here(state, pairing_id), pairing_id)
}

/// A read that fails is "not made here": a browser is never let in on a guess.
fn made_here(state: &AppState, pairing_id: &str) -> bool {
    state.mstore.away_offer_known(pairing_id).unwrap_or(false)
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_AWAY_OFFER, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only(PERSON_ONLY)?;
            offer(&s).await
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_AWAY_PAIRINGS, move |_req: Option<NoArgsReq>, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only(PERSON_ONLY)?;
            pairings(&s).await
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_AWAY_REVOKE, move |cmd: CommandAwayRevokeData, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only(PERSON_ONLY)?;
            revoke(&s, cmd.pairing_id.trim()).await
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, computer: &str, created: i64, revoked: bool) -> RelayPairing {
        RelayPairing { pairing_id: id.to_string(), computer_id: computer.to_string(), created_ms: created, revoked }
    }

    #[test]
    fn only_this_computers_own_pairings_are_listed() {
        let listed = vec![
            p("mine1", "me", 10, false),
            p("other-computer", "you", 20, false),
            p("made-elsewhere-for-me", "me", 30, false),
            p("mine2", "me", 40, true),
        ];
        let made_here = |id: &str| id.starts_with("mine");
        let got = own_pairings(listed, "me", &made_here);
        assert_eq!(
            got,
            vec![
                AwayPairingInfo { pairing_id: "mine2".into(), created_ms: 40, revoked: true },
                AwayPairingInfo { pairing_id: "mine1".into(), created_ms: 10, revoked: false },
            ]
        );
    }

    #[test]
    fn nothing_is_listed_when_no_offer_was_made_here() {
        let listed = vec![p("a", "me", 1, false), p("b", "me", 2, false)];
        assert!(own_pairings(listed, "me", &|_| false).is_empty());
    }

    fn set_allowed(state: &AppState, on: bool) {
        state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "away:allow": on })).unwrap());
    }

    #[test]
    fn a_browser_is_let_in_only_with_the_setting_on_and_a_pairing_this_computer_made() {
        let state = crate::server::tests::test_state();
        let id = "p".repeat(32);
        // Not offered here, setting off.
        assert!(open_view(&state, &id, "agent").is_err());
        set_allowed(&state, true);
        // Setting on, but this computer's own offer never made it.
        assert_eq!(open_view(&state, &id, "agent").err(), Some(crate::backend::viewer::away::AwayRefused::NotMadeHere));
        assert!(!view_allowed(&state, &id));
        state.mstore.away_offer_insert(&id, 1).unwrap();
        let lease = open_view(&state, &id, "agent").unwrap();
        assert!(view_allowed(&state, &id));
        // Every frame asks again: the setting going off stops it even before the feed is cancelled.
        set_allowed(&state, false);
        assert!(!view_allowed(&state, &id));
        assert_eq!(open_view(&state, &id, "agent").err(), Some(crate::backend::viewer::away::AwayRefused::Off));
        drop(lease);
    }

    #[tokio::test]
    async fn disconnect_ends_the_live_views_even_when_the_relay_cannot_be_reached() {
        let state = crate::server::tests::test_state();
        let id = "q".repeat(32);
        set_allowed(&state, true);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        let lease = open_view(&state, &id, "agent").unwrap();
        // The test srv has no cloud sign-in, so the relay call fails: the views must already be over.
        assert!(revoke(&state, &id).await.is_err());
        assert!(lease.token.is_cancelled());
        assert!(!view_allowed(&state, &id), "and it stays out until srv restarts");
        assert!(open_view(&state, &id, "agent").is_err());
    }

    #[tokio::test]
    async fn disconnecting_a_pairing_made_elsewhere_ends_nothing() {
        let state = crate::server::tests::test_state();
        set_allowed(&state, true);
        let mine = "m".repeat(32);
        state.mstore.away_offer_insert(&mine, 1).unwrap();
        let lease = open_view(&state, &mine, "agent").unwrap();
        let other = "o".repeat(32);
        assert!(revoke(&state, &other).await.is_err());
        assert!(!lease.token.is_cancelled());
    }

    #[test]
    fn the_relay_answers_parse() {
        let o: OfferAnswer = serde_json::from_str(r#"{"pairingId":"ab","code":"ABCD-EFGH","expiresAt":5}"#).unwrap();
        assert_eq!((o.pairing_id.as_str(), o.code.as_str(), o.expires_at), ("ab", "ABCD-EFGH", 5));
        let l: ListAnswer = serde_json::from_str(r#"{"pairings":[{"pairingId":"ab","computerId":"c","createdMs":3,"revoked":true},{"pairingId":"cd","computerId":"c","createdMs":4}]}"#).unwrap();
        assert!(l.pairings[0].revoked && !l.pairings[1].revoked);
    }
}
