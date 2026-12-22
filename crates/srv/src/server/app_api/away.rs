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
use crate::backend::viewer::away::{AwayRefused, AwayView};
use crate::backend::viewer::away_check::{check_code, same_code};
use crate::backend::viewer::away_grant::{pinned_grant_keys, verify_grant, AwayGrant, GrantExpect, GrantRefused};
use crate::backend::viewer::away_proof::thumbprints_match;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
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
    /// The browser's device key thumbprint, as the cloud reports it. Not trusted: the person's comparison of the check code is what
    /// says whether it is the browser's.
    #[serde(default)]
    jkt: Option<String>,
}

#[derive(Deserialize)]
struct ListAnswer {
    pairings: Vec<RelayPairing>,
}

/// The pairings this computer's own offers made, newest first. Any other is left out.
/// What the cloud reports is shown as it is: one the person disconnected here that the cloud has not taken yet stays listed, with
/// its Disconnect, so it can be sent again.
/// `code_of` works out the check code for a pairing id and the browser key the cloud reports; `confirmed` says whether the person has
/// confirmed the pairing here.
fn own_pairings(
    listed: Vec<RelayPairing>,
    mine: &str,
    made_here: &dyn Fn(&str) -> bool,
    code_of: &dyn Fn(&str, &str) -> Option<String>,
    confirmed: &dyn Fn(&str) -> bool,
) -> Vec<AwayPairingInfo> {
    let mut out: Vec<AwayPairingInfo> = listed
        .into_iter()
        .filter(|p| p.computer_id == mine && made_here(&p.pairing_id))
        .map(|p| {
            let check_code = p.jkt.as_deref().and_then(|jkt| code_of(&p.pairing_id, jkt));
            let confirmed = confirmed(&p.pairing_id);
            AwayPairingInfo { pairing_id: p.pairing_id, created_ms: p.created_ms, revoked: p.revoked, check_code, confirmed }
        })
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
    // The computer's own Away key goes with the offer: the browser that claims it holds this key for the pairing, and checks every
    // challenge this computer sends against it.
    let key = super::away_session::computer_key().ok_or("UNAVAILABLE: this computer has no identity yet")?;
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .post(format!("{base}/api/remote/pairings/offer"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .json(&serde_json::json!({ "computerId": computer, "computerKey": URL_SAFE_NO_PAD.encode(key.public()) }))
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

/// The account's pairings as the cloud lists them.
async fn fetch_pairings(state: &AppState) -> Result<Vec<RelayPairing>, String> {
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
    Ok(listed.pairings)
}

async fn pairings(state: &AppState) -> Result<AwayPairingsResult, String> {
    let computer = computer_id()?;
    let listed = fetch_pairings(state).await?;
    let store = state.mstore.clone();
    let key = super::away_session::computer_key();
    // A read that fails is "not made here": a pairing is never shown on a guess.
    let made_here = |id: &str| store.away_offer_known(id).unwrap_or(false);
    let code_of = |pairing: &str, jkt: &str| key.as_ref().map(|k| check_code(pairing, k.public(), jkt));
    let confirmed = |id: &str| store.away_confirmed_jkt(id).ok().flatten().is_some();
    Ok(AwayPairingsResult { pairings: own_pairings(listed, &computer, &made_here, &code_of, &confirmed) })
}

/// The person compared the check codes and says they match. `typed` is the code the panel showed; it is worked out again from what
/// the cloud reports now (the key the browser holds is the one the code names), so a key that changed since is refused.
async fn confirm(state: &AppState, pairing_id: &str, typed: &str) -> Result<(), String> {
    let computer = computer_id()?;
    if !state.mstore.away_offer_live(pairing_id).unwrap_or(false) {
        return Err("NOT_FOUND: that browser was not paired from this computer, or was disconnected".to_string());
    }
    let key = super::away_session::computer_key().ok_or("UNAVAILABLE: this computer has no identity yet")?;
    let listed = fetch_pairings(state).await?;
    let pairing = listed
        .into_iter()
        .find(|p| p.pairing_id == pairing_id && p.computer_id == computer && !p.revoked)
        .ok_or("NOT_FOUND: AgentMux Cloud has no such paired browser")?;
    let jkt = pairing.jkt.ok_or("UNAVAILABLE: AgentMux Cloud has no key for that browser yet")?;
    if !same_code(typed, &check_code(pairing_id, key.public(), &jkt)) {
        return Err("FORBIDDEN: that is not the check code for this browser now; look at the code again".to_string());
    }
    match state.mstore.away_confirm(pairing_id, &jkt, agentmux_common::time::now_ms()) {
        Ok(true) => {
            tracing::info!("away: the person confirmed a paired browser's check code");
            Ok(())
        }
        Ok(false) => Err("FORBIDDEN: that pairing is already confirmed for another browser key".to_string()),
        Err(e) => {
            tracing::warn!(error = %e, "away: could not record a confirmation");
            Err("UNAVAILABLE: this computer could not record the confirmation; try again".to_string())
        }
    }
}

async fn revoke(state: &AppState, pairing_id: &str) -> Result<(), String> {
    // Only a pairing this computer made is this computer's to end. One already disconnected here may be sent again: the cloud
    // may not have taken it.
    if !state.mstore.away_offer_known(pairing_id).unwrap_or(false) {
        return Err("NOT_FOUND: that browser was not paired from this computer".to_string());
    }
    // First, and whatever the relay answers: the person asked for this browser to stop. It is marked ended in the store (so it is
    // never let in again, restart or not), then its live views end now.
    let marked = state.mstore.away_offer_end(pairing_id, agentmux_common::time::now_ms());
    let ended = state.viewer.away_end(pairing_id);
    if ended > 0 {
        tracing::info!(ended, "away: the person disconnected a paired browser; its live views ended");
    }
    if let Err(e) = marked {
        tracing::warn!(error = %e, "away: could not record a disconnect");
        return Err("UNAVAILABLE: this computer could not record the disconnect; its views were ended, try again".to_string());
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

/// Why a grant renewal was refused. For this computer's log, never for the browser.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ViewRefused {
    Grant(GrantRefused),
    Gate(AwayRefused),
}

/// Whether this pairing is one this computer's own offer made and the person has not disconnected. A read that fails is "no": a
/// browser is never let in on a guess.
pub(crate) fn live(state: &AppState, pairing_id: &str) -> bool {
    state.mstore.away_offer_live(pairing_id).unwrap_or(false)
}

/// Whether the person confirmed this pairing (compared the check codes) for this browser key. A read that fails is "no".
pub(crate) fn confirmed_for(state: &AppState, pairing_id: &str, jkt: &str) -> bool {
    state.mstore.away_confirmed_jkt(pairing_id).ok().flatten().is_some_and(|stored| thumbprints_match(&stored, jkt))
}

/// The account this computer is signed in to AgentMux Cloud as, and its own install id: what a grant is held against.
pub(crate) fn who_i_am(state: &AppState) -> (String, String) {
    let sub = state.id_store.muxbus_load().ok().flatten().map(|c| c.user_sub).unwrap_or_default();
    (sub, computer_id().unwrap_or_default())
}

/// Check the grant a browser's request carries, against this computer and the grant keys pinned in this build.
pub(crate) fn verified(who: &(String, String), token: &str, keys: &[[u8; 65]], now_ms: i64) -> Result<AwayGrant, GrantRefused> {
    verify_grant(token, &GrantExpect { key_points: keys, account_sub: &who.0, computer_id: &who.1, now_ms })
}

/// Let a browser with a verified grant watch `agent`: only with "Allow AgentMux Away" on (read first) and a pairing this computer's
/// own offer made and the person has not disconnected.
pub(crate) fn admit(state: &AppState, grant: &AwayGrant, agent: &str) -> Result<AwayView, AwayRefused> {
    let allowed = away_allowed(state);
    // Live, and confirmed by the person for this browser's key: a grant bound to any other key is not let in, whoever signed it.
    let open = live(state, grant.pairing_id()) && confirmed_for(state, grant.pairing_id(), grant.jkt());
    state.viewer.away_open_feed(allowed, open, grant, agent, agentmux_common::time::now_ms())
}

/// A fresh grant keeps an open view going past its old grant's expiry. With the setting off the view ends.
pub(crate) fn renew(state: &AppState, view: &AwayView, grant_token: &str, keys: &[[u8; 65]], who: &(String, String)) -> Result<(), ViewRefused> {
    if !away_allowed(state) {
        view.token().cancel();
        return Err(ViewRefused::Gate(AwayRefused::Off));
    }
    let now = agentmux_common::time::now_ms();
    let grant = verified(who, grant_token, keys, now).map_err(ViewRefused::Grant)?;
    state.viewer.away_renew(true, live(state, view.pairing_id()), view, &grant, now).map_err(ViewRefused::Gate)
}

/// Whether an open view may send one more frame or heartbeat: asked every time, never remembered from the open. When it may not,
/// the view is ended.
pub(crate) fn view_allowed(state: &AppState, view: &AwayView) -> bool {
    state.viewer.away_still_allowed(away_allowed(state), live(state, view.pairing_id()), view, agentmux_common::time::now_ms())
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
    engine.register_typed(COMMAND_AWAY_CONFIRM, move |cmd: CommandAwayConfirmData, ctx| {
        let s = s.clone();
        async move {
            ctx.operator_only(PERSON_ONLY)?;
            confirm(&s, cmd.pairing_id.trim(), &cmd.code).await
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
    use crate::backend::viewer::ViewerService;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    fn p(id: &str, computer: &str, created: i64, revoked: bool) -> RelayPairing {
        RelayPairing { pairing_id: id.to_string(), computer_id: computer.to_string(), created_ms: created, revoked, jkt: None }
    }

    #[test]
    fn only_this_computers_own_pairings_are_listed_as_the_cloud_reports_them() {
        let listed = vec![
            p("mine1", "me", 10, false),
            p("other-computer", "you", 20, false),
            p("made-elsewhere-for-me", "me", 30, false),
            p("mine2", "me", 40, true),
            // Disconnected here, not yet taken by the cloud: still listed as active, so its Disconnect can be tried again.
            p("mine3", "me", 50, false),
        ];
        let made_here = |id: &str| id.starts_with("mine");
        let got = own_pairings(listed, "me", &made_here, &|_, _| None, &|_| false);
        let info = |id: &str, created_ms: i64, revoked: bool| AwayPairingInfo { pairing_id: id.into(), created_ms, revoked, check_code: None, confirmed: false };
        assert_eq!(got, vec![info("mine3", 50, false), info("mine2", 40, true), info("mine1", 10, false)]);
    }

    #[test]
    fn a_pairing_shows_the_check_code_for_the_key_the_cloud_reports_and_whether_it_was_confirmed() {
        let mut with_key = p("mine1", "me", 10, false);
        with_key.jkt = Some("browser-key".into());
        let without_key = p("mine2", "me", 5, false);
        let code_of = |pairing: &str, jkt: &str| Some(format!("{pairing}/{jkt}"));
        let got = own_pairings(vec![with_key, without_key], "me", &|_| true, &code_of, &|id| id == "mine1");
        assert_eq!(got[0].check_code.as_deref(), Some("mine1/browser-key"));
        assert!(got[0].confirmed);
        assert_eq!((got[1].check_code.clone(), got[1].confirmed), (None, false), "no key from the cloud, no code to compare");
    }

    #[test]
    fn nothing_is_listed_when_no_offer_was_made_here() {
        let listed = vec![p("a", "me", 1, false), p("b", "me", 2, false)];
        assert!(own_pairings(listed, "me", &|_| false, &|_, _| None, &|_| false).is_empty());
    }

    const SUB: &str = "account-sub-1";
    const COMPUTER: &str = "install-1";

    fn who() -> (String, String) {
        (SUB.to_string(), COMPUTER.to_string())
    }

    /// A signing key standing in for the cloud's grant key.
    struct Cloud(EcdsaKeyPair);

    impl Cloud {
        fn new() -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap())
        }

        fn point(&self) -> [u8; 65] {
            self.0.public_key().as_ref().try_into().unwrap()
        }

        /// A grant for `pairing`, good for two minutes from now.
        fn grant(&self, pairing: &str, sub: &str, jti: &str) -> String {
            let iat = agentmux_common::time::now_ms() / 1000;
            let claims = serde_json::json!({
                "aud": "agentmux-remote", "sub": sub, "computerId": COMPUTER, "pairingId": pairing,
                "jti": jti, "cnf": { "jkt": "thumb" }, "iat": iat, "exp": iat + 120,
            });
            let input = format!("{}.{}", URL_SAFE_NO_PAD.encode(br#"{"alg":"ES256","typ":"JWT"}"#), URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap()));
            let sig = self.0.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
            format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
        }
    }

    /// A request as the session makes it: the setting, the grant checked, then the gate.
    fn open_view_as(state: &AppState, token: &str, keys: &[[u8; 65]], who: &(String, String), agent: &str) -> Result<AwayView, ViewRefused> {
        if !away_allowed(state) {
            return Err(ViewRefused::Gate(AwayRefused::Off));
        }
        let grant = verified(who, token, keys, agentmux_common::time::now_ms()).map_err(ViewRefused::Grant)?;
        admit(state, &grant, agent).map_err(ViewRefused::Gate)
    }

    fn renew_view_as(state: &AppState, view: &AwayView, token: &str, keys: &[[u8; 65]], who: &(String, String)) -> Result<(), ViewRefused> {
        renew(state, view, token, keys, who)
    }

    fn set_allowed(state: &AppState, on: bool) {
        state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "away:allow": on })).unwrap());
    }

    fn jti(n: u32) -> String {
        format!("grant-id-number-{n:08}")
    }

    /// A pairing this computer's own offer made, which the person has confirmed for the browser key the test grants carry.
    fn made_and_confirmed(state: &AppState, id: &str) {
        state.mstore.away_offer_insert(id, 1).unwrap();
        assert!(state.mstore.away_confirm(id, "thumb", 2).unwrap());
    }

    #[tokio::test]
    async fn a_browser_is_let_in_only_with_the_setting_on_a_grant_this_computer_verified_and_a_live_pairing() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "p".repeat(32);
        let at = |n: u32, state: &AppState| open_view_as(state, &cloud.grant(&id, SUB, &jti(n)), &[cloud.point()], &who(), "agent");
        // Setting off: refused before the grant is read.
        assert_eq!(at(1, &state).err(), Some(ViewRefused::Gate(AwayRefused::Off)));
        set_allowed(&state, true);
        // Setting on, but this computer's own offer never made the pairing.
        assert_eq!(at(2, &state).err(), Some(ViewRefused::Gate(AwayRefused::NotLive)));
        state.mstore.away_offer_insert(&id, 1).unwrap();
        // A grant signed by another key, for another account, or a token that is no grant.
        let other = Cloud::new();
        assert_eq!(open_view_as(&state, &other.grant(&id, SUB, &jti(3)), &[cloud.point()], &who(), "agent").err(), Some(ViewRefused::Grant(GrantRefused::Signature)));
        assert_eq!(open_view_as(&state, &cloud.grant(&id, "someone-else", &jti(4)), &[cloud.point()], &who(), "agent").err(), Some(ViewRefused::Grant(GrantRefused::Account)));
        assert_eq!(open_view_as(&state, "not-a-grant", &[cloud.point()], &who(), "agent").err(), Some(ViewRefused::Grant(GrantRefused::Format)));
        // A computer with no sign-in refuses everything.
        assert_eq!(
            open_view_as(&state, &cloud.grant(&id, SUB, &jti(5)), &[cloud.point()], &(String::new(), COMPUTER.to_string()), "agent").err(),
            Some(ViewRefused::Grant(GrantRefused::NoIdentity))
        );
        // A live pairing the person has not confirmed lets nobody in; nor does one confirmed for another browser key.
        assert_eq!(at(7, &state).err(), Some(ViewRefused::Gate(AwayRefused::NotLive)));
        let elsewhere = "e".repeat(32);
        state.mstore.away_offer_insert(&elsewhere, 1).unwrap();
        assert!(state.mstore.away_confirm(&elsewhere, "another-thumb", 2).unwrap());
        assert_eq!(
            open_view_as(&state, &cloud.grant(&elsewhere, SUB, &jti(8)), &[cloud.point()], &who(), "agent").err(),
            Some(ViewRefused::Gate(AwayRefused::NotLive))
        );
        assert!(state.mstore.away_confirm(&id, "thumb", 2).unwrap());
        let view = at(6, &state).unwrap();
        assert!(view_allowed(&state, &view));
    }

    #[tokio::test]
    async fn with_no_grant_key_pinned_for_the_cloud_in_use_nothing_is_let_in() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "k".repeat(32);
        set_allowed(&state, true);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        // Tests talk to the production cloud, which has no key pinned: a well-formed grant from any key gets nowhere.
        assert_eq!(open_view_as(&state, &cloud.grant(&id, SUB, &jti(1)), &pinned_grant_keys(), &who(), "agent").err(), Some(ViewRefused::Grant(GrantRefused::NoKey)));
    }

    #[tokio::test]
    async fn every_frame_asks_the_setting_and_the_store_again() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "f".repeat(32);
        set_allowed(&state, true);
        made_and_confirmed(&state, &id);
        let view = open_view_as(&state, &cloud.grant(&id, SUB, &jti(1)), &[cloud.point()], &who(), "agent").unwrap();
        assert!(view_allowed(&state, &view));
        set_allowed(&state, false);
        assert!(!view_allowed(&state, &view));
        assert!(view.token().is_cancelled());

        set_allowed(&state, true);
        let view = open_view_as(&state, &cloud.grant(&id, SUB, &jti(2)), &[cloud.point()], &who(), "agent").unwrap();
        state.mstore.away_offer_end(&id, 5).unwrap();
        assert!(!view_allowed(&state, &view), "disconnected in the store");
        assert!(view.token().is_cancelled());
    }

    #[tokio::test]
    async fn a_renewal_needs_a_verified_fresh_grant_and_the_setting() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "r".repeat(32);
        set_allowed(&state, true);
        made_and_confirmed(&state, &id);
        let view = open_view_as(&state, &cloud.grant(&id, SUB, &jti(1)), &[cloud.point()], &who(), "agent").unwrap();
        assert!(renew_view_as(&state, &view, &cloud.grant(&id, SUB, &jti(2)), &[cloud.point()], &who()).is_ok());
        assert_eq!(
            renew_view_as(&state, &view, &cloud.grant(&id, "someone-else", &jti(3)), &[cloud.point()], &who()).err(),
            Some(ViewRefused::Grant(GrantRefused::Account))
        );
        set_allowed(&state, false);
        assert_eq!(renew_view_as(&state, &view, &cloud.grant(&id, SUB, &jti(4)), &[cloud.point()], &who()).err(), Some(ViewRefused::Gate(AwayRefused::Off)));
        assert!(view.token().is_cancelled(), "no renewal while the setting is off ends the view");
    }

    #[tokio::test]
    async fn disconnect_ends_the_live_views_and_keeps_the_pairing_out_across_a_restart_even_when_the_cloud_is_unreachable() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "q".repeat(32);
        set_allowed(&state, true);
        made_and_confirmed(&state, &id);
        let view = open_view_as(&state, &cloud.grant(&id, SUB, &jti(1)), &[cloud.point()], &who(), "agent").unwrap();
        // The test srv has no cloud sign-in, so the relay call fails: the views must already be over, and the store must say so.
        assert!(revoke(&state, &id).await.is_err());
        assert!(view.token().is_cancelled());
        assert!(state.mstore.away_offer_ended(&id).unwrap());
        // A restart: a new viewer service on the same store. The pairing is refused with a fresh, valid grant.
        let restarted = AppState { viewer: ViewerService::new(None, &state.broker), ..state.clone() };
        assert_eq!(
            open_view_as(&restarted, &cloud.grant(&id, SUB, &jti(2)), &[cloud.point()], &who(), "agent").err(),
            Some(ViewRefused::Gate(AwayRefused::NotLive))
        );
    }

    #[tokio::test]
    async fn a_disconnect_the_cloud_did_not_take_can_be_sent_again() {
        let state = crate::server::tests::test_state();
        let id = "t".repeat(32);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        let first = revoke(&state, &id).await.unwrap_err();
        let again = revoke(&state, &id).await.unwrap_err();
        // Both reach the cloud step (which fails here for want of a sign-in); the second is not "not found".
        assert!(!first.starts_with("NOT_FOUND") && !again.starts_with("NOT_FOUND"), "{first} / {again}");
    }

    #[tokio::test]
    async fn disconnecting_a_pairing_made_elsewhere_ends_nothing_and_marks_nothing() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        set_allowed(&state, true);
        let mine = "m".repeat(32);
        made_and_confirmed(&state, &mine);
        let view = open_view_as(&state, &cloud.grant(&mine, SUB, &jti(1)), &[cloud.point()], &who(), "agent").unwrap();
        let other = "o".repeat(32);
        assert!(revoke(&state, &other).await.unwrap_err().starts_with("NOT_FOUND"));
        assert!(!view.token().is_cancelled());
        assert!(!state.mstore.away_offer_ended(&other).unwrap());
    }

    #[test]
    fn the_relay_answers_parse() {
        let o: OfferAnswer = serde_json::from_str(r#"{"pairingId":"ab","code":"ABCD-EFGH","expiresAt":5}"#).unwrap();
        assert_eq!((o.pairing_id.as_str(), o.code.as_str(), o.expires_at), ("ab", "ABCD-EFGH", 5));
        let l: ListAnswer = serde_json::from_str(r#"{"pairings":[{"pairingId":"ab","computerId":"c","createdMs":3,"revoked":true,"jkt":"k"},{"pairingId":"cd","computerId":"c","createdMs":4}]}"#).unwrap();
        assert!(l.pairings[0].revoked && !l.pairings[1].revoked);
        assert_eq!((l.pairings[0].jkt.as_deref(), l.pairings[1].jkt.as_deref()), (Some("k"), None));
    }
}
