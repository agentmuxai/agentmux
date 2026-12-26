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
use crate::backend::storage::away_offers::Reveal;
use crate::backend::storage::store::Store;
use crate::backend::viewer::away_check::{check_code, commit, same_code};
use crate::backend::viewer::away_computer::ComputerKey;
use crate::backend::viewer::away_grant::{verify_grant, AwayGrant, GrantExpect, GrantRefused};
use crate::backend::viewer::away_proof::{new_nonce, thumbprints_match, NONCE_LEN};
use crate::muxbus::away_install;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Deserialize;
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the nonce of an offer nobody claimed is kept: a good while after its code expired.
const COMMIT_KEEP_MS: i64 = 15 * 60 * 1000;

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
    /// The browser's own fresh nonce for this pairing (base64url, 32 bytes), sent after it held this computer's commitment.
    #[serde(rename = "browserNonce", default)]
    browser_nonce: Option<String>,
    /// This computer's key and nonce are already with the cloud for this pairing.
    #[serde(default)]
    revealed: bool,
    /// The key and nonce the cloud holds as this computer's (base64url), once revealed: whoever wrote them, not necessarily this computer.
    #[serde(rename = "computerKey", default)]
    computer_key: Option<String>,
    #[serde(rename = "computerNonce", default)]
    computer_nonce: Option<String>,
    /// The cloud already knows this computer's person confirmed the browser. Never read as a confirmation: this computer's own
    /// record is what lets a browser in.
    #[serde(rename = "confirmed", default)]
    cloud_knows_confirmed: bool,
}

#[derive(Deserialize)]
struct ListAnswer {
    pairings: Vec<RelayPairing>,
}

/// The pairings this computer's own offers made, newest first. Any other is left out.
/// What the cloud reports is shown as it is: one the person disconnected here that the cloud has not taken yet stays listed, with
/// its Disconnect, so it can be sent again.
/// `code_of` works out the check code for a pairing as the cloud reports it; `confirmed` says whether the person has confirmed the
/// pairing here; `stuck` says whether no code can ever come for it.
fn own_pairings(
    listed: Vec<RelayPairing>,
    mine: &str,
    made_here: &dyn Fn(&str) -> bool,
    code_of: &dyn Fn(&RelayPairing) -> Option<String>,
    confirmed: &dyn Fn(&str) -> bool,
    stuck: &dyn Fn(&RelayPairing) -> bool,
) -> Vec<AwayPairingInfo> {
    let mut out: Vec<AwayPairingInfo> = listed
        .into_iter()
        .filter(|p| p.computer_id == mine && made_here(&p.pairing_id))
        .map(|p| {
            let check_code = code_of(&p);
            let confirmed = confirmed(&p.pairing_id);
            let pair_again = !confirmed && !p.revoked && stuck(&p);
            AwayPairingInfo {
                pairing_id: p.pairing_id,
                created_ms: p.created_ms,
                revoked: p.revoked,
                check_code,
                confirmed,
                ended_here: false,
                stopped_device: None,
                pair_again,
                stopped_for_safety: false,
            }
        })
        .collect();
    newest_first(&mut out);
    out
}

fn newest_first(rows: &mut [AwayPairingInfo]) {
    rows.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| a.pairing_id.cmp(&b.pairing_id)));
}

/// The rows with this computer's own stopped pairings that the cloud left out (`stopped`: the id, and when its offer was made), so each
/// stays listed until the person dismisses it.
fn with_stopped(mut rows: Vec<AwayPairingInfo>, stopped: Vec<(String, i64)>) -> Vec<AwayPairingInfo> {
    for (pairing_id, created_ms) in stopped {
        if rows.iter().any(|r| r.pairing_id == pairing_id) {
            continue;
        }
        rows.push(AwayPairingInfo {
            pairing_id,
            created_ms,
            revoked: true,
            check_code: None,
            confirmed: false,
            ended_here: false,
            stopped_device: None,
            pair_again: false,
            stopped_for_safety: true,
        });
    }
    newest_first(&mut rows);
    rows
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

/// A browser nonce as the cloud reports it: base64url of exactly `NONCE_LEN` bytes.
fn browser_nonce_bytes(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok().filter(|b| b.len() == NONCE_LEN)
}

/// A browser key thumbprint as the cloud reports it: RFC 7638's 43 base64url characters.
fn is_thumbprint(text: &str) -> bool {
    text.len() == 43 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The nonce this computer may show the cloud for this pairing now, if any. Only for a pairing this computer's own live offer made, once
/// the cloud reports a browser key and a nonce of the right form, and only for the first pair it reports: after that pair, nothing is
/// shown for another, whatever the cloud then says (a party that has seen the nonce could otherwise choose a second pair after it).
fn nonce_to_show(store: &Store, mine: &str, p: &RelayPairing, now_ms: i64) -> Option<Vec<u8>> {
    if p.computer_id != mine || p.revoked {
        return None;
    }
    let (jkt, nonce) = (p.jkt.as_deref()?, p.browser_nonce.as_deref()?);
    if !is_thumbprint(jkt) || browser_nonce_bytes(nonce).is_none() {
        return None;
    }
    match store.away_reveal(&p.pairing_id, jkt, nonce, now_ms) {
        Ok(Reveal::Shown(n)) => Some(n),
        Ok(Reveal::Refused) => {
            tracing::warn!("away: the cloud reports another browser key or nonce for a pairing this computer already showed its key to; nothing more is shown for it");
            None
        }
        Ok(Reveal::NoOffer) | Err(_) => None,
    }
}

/// The check code for a pairing, worked out only from what this computer showed and what the cloud still reports: the browser key and
/// nonce it showed its own to, and only once the cloud lists this computer's own key and nonce: until then the browser has nothing to
/// make its code from, and the panel goes on reading. A cloud that reports another pair now gets no code, so nothing can be confirmed.
fn code_for(store: &Store, key: &ComputerKey, p: &RelayPairing) -> Option<String> {
    let (jkt, nonce) = (p.jkt.as_deref()?, p.browser_nonce.as_deref()?);
    let (shown_jkt, shown_nonce) = store.away_revealed_to(&p.pairing_id).ok().flatten()?;
    if shown_jkt != jkt || shown_nonce != nonce {
        return None;
    }
    let mine = store.away_commit_nonce(&p.pairing_id).ok().flatten()?;
    if revealed_state(p, key.public(), &mine) != Revealed::Ours {
        return None;
    }
    Some(check_code(&p.pairing_id, key.public(), &mine, jkt, &browser_nonce_bytes(nonce)?))
}

/// Whether no check code can ever come for an unconfirmed pairing, so that only a new one will do.
fn cannot_go_on(store: &Store, p: &RelayPairing, now_ms: i64) -> bool {
    match store.away_commit_nonce(&p.pairing_id) {
        // No nonce is kept for it: an earlier version began it, or its code's time passed before a browser took part.
        Ok(None) => return true,
        Ok(Some(_)) => {}
        Err(_) => return false,
    }
    let reported = (p.jkt.as_deref(), p.browser_nonce.as_deref());
    // This computer's nonce was shown to one browser key and nonce, and the cloud now reports others: the browser started again.
    if let Ok(Some((jkt, nonce))) = store.away_revealed_to(&p.pairing_id) {
        return reported != (Some(jkt.as_str()), Some(nonce.as_str()));
    }
    match reported {
        // A browser took the code and never sent its key, and the time in which it would still try has passed.
        (None, None) => now_ms.saturating_sub(p.created_ms) > COMMIT_KEEP_MS,
        (Some(jkt), Some(nonce)) => !is_thumbprint(jkt) || browser_nonce_bytes(nonce).is_none(),
        // A browser sends both together: one without the other is from an earlier version.
        _ => true,
    }
}

async fn offer(state: &AppState) -> Result<AwayOfferResult, String> {
    if !away_allowed(state) {
        return Err(OFF.to_string());
    }
    let computer = computer_id()?;
    // The offer carries a commitment to this computer's own Away key and a fresh nonce, not the key: the browser holds the commitment
    // before it sends anything of its own, and this computer shows its key and nonce only after it has seen the browser's.
    let key = super::away_session::computer_key().ok_or("UNAVAILABLE: this computer has no identity yet")?;
    let nonce = new_nonce().ok_or("UNAVAILABLE: this computer could not make a random value")?;
    let committed = URL_SAFE_NO_PAD.encode(commit(key.public(), &nonce));
    let res = signed_post(state, away_install::OFFER_PATH, &[&computer, &committed], &serde_json::json!({ "computerId": computer, "computerCommit": committed }))
        .await
        .map_err(|e| format!("{}; no code was made", e.into_message()))?;
    match res.status().as_u16() {
        200..=299 => {}
        // This computer's own signature was not taken.
        401 => return Err("UNAVAILABLE: AgentMux Cloud could not verify this computer; update AgentMux and try again".to_string()),
        403 => return Err("FORBIDDEN: this computer is not signed in to AgentMux Cloud as you, so it cannot pair a browser".to_string()),
        429 => return Err("UNAVAILABLE: too many codes just now. Wait a few minutes".to_string()),
        _ => return Err("UNAVAILABLE: AgentMux Cloud did not make a code".to_string()),
    }
    let made: OfferAnswer = res.json().await.map_err(|_| "UNAVAILABLE: AgentMux Cloud did not make a code".to_string())?;
    // Kept before the code is shown: a browser is admitted only on a pairing id this computer made.
    let now = agentmux_common::time::now_ms();
    // It also ends every earlier pairing the person has not confirmed: only the newest can be compared and confirmed.
    let started = state.mstore.away_offer_start(&made.pairing_id, &nonce, now).map_err(|e| format!("away.offer: {e}"))?;
    let Some(earlier) = started else {
        tracing::warn!("away: AgentMux Cloud answered an offer with a pairing id already used here; it is refused");
        return Err("UNAVAILABLE: AgentMux Cloud did not make a new code; try again".to_string());
    };
    tell_ended(state, earlier);
    // The nonces of codes nobody claimed in time go.
    let _ = state.mstore.away_commit_sweep(now - COMMIT_KEEP_MS);
    tracing::info!("away: the person made a pairing code");
    Ok(AwayOfferResult { code: made.code, expires_at: made.expires_at })
}

/// Tells the cloud of the pairings a new offer ended, those it still lists as paired. They are ended here already, so nothing waits
/// for it; one it does not take stays listed as not yet disconnected, with its Disconnect.
fn tell_ended(state: &AppState, ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let (mine, listed) = match (computer_id(), fetch_pairings(&state).await) {
            (Ok(mine), Ok(listed)) => (mine, listed),
            (Err(e), _) | (_, Err(e)) => return tracing::warn!("away: the pairings ended by a newer one were not sent on: {e}"),
        };
        for id in still_paired(&listed, &mine, ids) {
            if let Some(why) = not_taken(&send_revoke(&state, &id).await) {
                tracing::warn!("away: a pairing ended by a newer one was not ended at AgentMux Cloud: {why}");
            }
        }
    });
}

/// Those of `ids` that the cloud lists as this computer's and not ended.
fn still_paired(listed: &[RelayPairing], mine: &str, ids: Vec<String>) -> Vec<String> {
    ids.into_iter().filter(|id| listed.iter().any(|p| p.pairing_id == *id && p.computer_id == mine && !p.revoked)).collect()
}

/// Why the cloud did not end a pairing, from its answer; `None` when it did, or no longer has it.
fn not_taken(answer: &Result<u16, String>) -> Option<String> {
    match answer {
        Ok(200..=299 | 404) => None,
        Ok(status) => Some(format!("it answered {status}")),
        Err(e) => Some(e.clone()),
    }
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

/// What only this computer knows of a listed pairing: that it was disconnected here and the cloud has not taken that, or that the
/// person stopped its viewing.
fn mark_local(state: &AppState, p: &mut AwayPairingInfo) {
    p.ended_here = !p.revoked && state.mstore.away_offer_ended(&p.pairing_id).unwrap_or(false);
    p.stopped_for_safety = state.mstore.away_stopped(&p.pairing_id).unwrap_or(false);
    // Ended already: there is nothing more to say about finishing it.
    p.pair_again &= !p.ended_here && !p.stopped_for_safety;
    let device = format!("{}{}", crate::backend::viewer::away::AWAY_DEVICE_PREFIX, p.pairing_id);
    p.stopped_device = state.viewer.viewing_stopped(&device).then_some(device);
}

/// The paired browsers. Read with the setting off too, so they can still be disconnected; nothing is shown to a browser then.
async fn pairings(state: &AppState) -> Result<AwayPairingsResult, String> {
    let allowed = away_allowed(state);
    // Off and never used: the cloud is not asked.
    if !allowed && !state.mstore.away_offer_any().unwrap_or(true) {
        return Ok(AwayPairingsResult { pairings: Vec::new(), list_error: None });
    }
    let read = read_pairings(state, allowed).await;
    // Asked after the read, which can stop one.
    let stopped = state.mstore.away_stopped_list().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "away: could not read which pairings were stopped for safety");
        Vec::new()
    });
    let (own, list_error) = match read {
        Ok(own) => (own, None),
        Err(e) if stopped.is_empty() => return Err(e),
        // The list can't be read: the stopped ones are this computer's own to say.
        Err(e) => (Vec::new(), Some(e)),
    };
    let mut pairings = with_stopped(own, stopped);
    pairings.iter_mut().for_each(|p| mark_local(state, p));
    Ok(AwayPairingsResult { pairings, list_error })
}

/// This computer's own pairings as the cloud lists them, after showing its key to the browsers that sent theirs.
async fn read_pairings(state: &AppState, allowed: bool) -> Result<Vec<AwayPairingInfo>, String> {
    let computer = computer_id()?;
    let mut listed = fetch_pairings(state).await?;
    let store = state.mstore.clone();
    let key = super::away_session::computer_key();
    if let Some(key) = key.as_ref().filter(|_| allowed) {
        show_to_browsers(state, &computer, key, &mut listed).await;
    }
    if allowed {
        tell_confirmed(state, &computer, &listed).await;
    }
    // A read that fails is "not made here": a pairing is never shown on a guess.
    let made_here = |id: &str| store.away_offer_known(id).unwrap_or(false);
    let code_of = |p: &RelayPairing| key.as_ref().and_then(|k| code_for(&store, k, p));
    let confirmed = |id: &str| store.away_confirmed_jkt(id).ok().flatten().is_some();
    let now = agentmux_common::time::now_ms();
    let stuck = |p: &RelayPairing| cannot_go_on(&store, p, now);
    Ok(own_pairings(listed, &computer, &made_here, &code_of, &confirmed, &stuck))
}

/// Whether the cloud's answer to a reveal says another write got there first (a 409: its values for the pairing are not this computer's).
fn reveal_was_overtaken(status: u16) -> bool {
    status == 409
}

/// Whether the computer id this module names is the install id the signature is made as.
fn same_install(computer: &str, signer: &str) -> Result<(), String> {
    if computer == signer {
        Ok(())
    } else {
        Err("UNAVAILABLE: this computer's identity is not the one it signs with; restart AgentMux and try again".to_string())
    }
}

/// One POST to AgentMux Cloud that only this computer may make: the account's sign-in and this install's own signature over the request
/// (`away_install`), so another install of the same account cannot make it. The body is sent as it is signed.
async fn signed_post(state: &AppState, path: &str, fields: &[&str], body: &serde_json::Value) -> Result<reqwest::Response, PostError> {
    // The sign-in is read where every other Away call reads it (the account's store); the install's identity is its own.
    let (base, bearer) = cloud(state).await.map_err(PostError::NoSignIn)?;
    let (instance_id, seed) = crate::muxbus::github_broker::install_identity(&state.mstore)
        .map_err(|_| PostError::Failed("UNAVAILABLE: this computer has no identity to sign with yet".to_string()))?;
    // The id this computer names (in offers, and in the lists it reads) must be the install that signs. A difference is found here,
    // before anything is sent, and says what to do.
    same_install(&computer_id().map_err(PostError::Failed)?, &instance_id).map_err(PostError::Failed)?;
    let ts = agentmux_common::time::now_ms().to_string();
    let signed = away_install::headers(&instance_id, &seed, "POST", path, &ts, fields).ok_or_else(|| PostError::Failed("UNAVAILABLE: this request could not be signed".to_string()))?;
    let bytes = serde_json::to_vec(body).map_err(|_| PostError::Failed("UNAVAILABLE: this request could not be made".to_string()))?;
    let mut request = state
        .http_client
        .post(format!("{base}{path}"))
        .bearer_auth(&bearer)
        .timeout(HTTP_TIMEOUT)
        .header("Content-Type", "application/json")
        .body(bytes);
    for (name, value) in signed {
        request = request.header(name, value);
    }
    request.send().await.map_err(|_| PostError::Failed("UNAVAILABLE: AgentMux Cloud did not answer".to_string()))
}

/// Why a signed post did not go: there is no sign-in (so nothing more can be sent now), or something else, which is tried again.
#[derive(Debug, PartialEq)]
enum PostError {
    NoSignIn(String),
    Failed(String),
}

impl PostError {
    fn into_message(self) -> String {
        match self {
            PostError::NoSignIn(m) | PostError::Failed(m) => m,
        }
    }
}

/// What the cloud's list says of this computer's reveal for a pairing, against the key and nonce this computer showed.
#[derive(Debug, PartialEq)]
enum Revealed {
    /// Nothing yet: this computer shows its own.
    NotYet,
    /// The cloud holds exactly what this computer showed.
    Ours,
    /// The cloud holds other values (or none it can name) as this computer's: something else wrote them first.
    Foreign,
}

fn revealed_state(p: &RelayPairing, key: &[u8], nonce: &[u8]) -> Revealed {
    if !p.revealed {
        return Revealed::NotYet;
    }
    let ours = p.computer_key.as_deref() == Some(URL_SAFE_NO_PAD.encode(key).as_str())
        && p.computer_nonce.as_deref() == Some(URL_SAFE_NO_PAD.encode(nonce).as_str());
    if ours {
        Revealed::Ours
    } else {
        Revealed::Foreign
    }
}

/// Whether another key turned up for a pairing, against what is kept here of it: the cloud holds another key or nonce as this
/// computer's than the ones kept here, or reports another browser key than the one this computer showed its own to.
fn another_key(store: &Store, key: &ComputerKey, p: &RelayPairing) -> bool {
    let kept = store.away_commit_nonce(&p.pairing_id).ok().flatten();
    if kept.is_some_and(|nonce| revealed_state(p, key.public(), &nonce) == Revealed::Foreign) {
        return true;
    }
    let shown_to = store.away_revealed_to(&p.pairing_id).ok().flatten();
    shown_to.is_some_and(|(jkt, _)| p.jkt.as_deref().is_some_and(|now| now != jkt))
}

/// Shows this computer's key and nonce to the cloud, for the browsers that sent theirs (once each, see `nonce_to_show`). A failure is
/// tried again at the next read: the same pair gets the same answer. One the cloud takes is marked in `listed`, so its check code is
/// in this same read.
async fn show_to_browsers(state: &AppState, mine: &str, key: &ComputerKey, listed: &mut [RelayPairing]) {
    for p in listed {
        // Another key turned up: the pairing is ended, whatever else the cloud says of it.
        if p.computer_id == mine && another_key(&state.mstore, key, p) {
            let _ = end_pairing(state, &p.pairing_id, Ended::OtherKey).await;
            continue;
        }
        let Some(nonce) = nonce_to_show(&state.mstore, mine, p, agentmux_common::time::now_ms()) else { continue };
        if revealed_state(p, key.public(), &nonce) == Revealed::Ours {
            continue;
        }
        let (shown_key, shown_nonce) = (URL_SAFE_NO_PAD.encode(key.public()), URL_SAFE_NO_PAD.encode(&nonce));
        let sent = signed_post(
            state,
            away_install::REVEAL_PATH,
            &[&p.pairing_id, &shown_key, &shown_nonce],
            &serde_json::json!({ "pairingId": p.pairing_id, "computerKey": shown_key, "nonce": shown_nonce }),
        )
        .await;
        match sent {
            // Taken: the list in hand says so too, so this read shows the check code.
            Ok(r) if r.status().is_success() => {
                (p.revealed, p.computer_key, p.computer_nonce) = (true, Some(shown_key), Some(shown_nonce));
            }
            // The cloud already holds other values for this pairing than the ones this computer showed: something else wrote them
            // first. Treated as a possible interception: the offer is ended.
            Ok(r) if reveal_was_overtaken(r.status().as_u16()) => {
                let _ = end_pairing(state, &p.pairing_id, Ended::OtherKey).await;
            }
            // No sign-in: nothing more can be shown for any pairing now.
            Err(PostError::NoSignIn(_)) => return,
            _ => tracing::warn!("away: AgentMux Cloud did not take this computer's key for a paired browser; it is tried again"),
        }
    }
}

/// The browser key to tell the cloud about, when this computer's person confirmed it and the cloud does not know yet: only a live
/// pairing of this computer's, and only the very key this computer's own record names.
fn confirmation_to_send(store: &Store, mine: &str, p: &RelayPairing) -> Option<String> {
    if p.computer_id != mine || p.revoked || p.cloud_knows_confirmed || store.away_offer_ended(&p.pairing_id).unwrap_or(true) {
        return None;
    }
    let confirmed = store.away_confirmed_jkt(&p.pairing_id).ok().flatten()?;
    (p.jkt.as_deref() == Some(confirmed.as_str())).then_some(confirmed)
}

/// Tells the cloud which browsers the person confirmed, so their pages can say so. A failure is sent again at the next read of the
/// list.
async fn tell_confirmed(state: &AppState, mine: &str, listed: &[RelayPairing]) {
    for p in listed {
        let Some(jkt) = confirmation_to_send(&state.mstore, mine, p) else { continue };
        let body = serde_json::json!({ "pairingId": p.pairing_id, "jkt": jkt });
        match signed_post(state, away_install::CONFIRM_PATH, &[&p.pairing_id, &jkt], &body).await {
            Err(PostError::NoSignIn(_)) => return,
            Ok(r) if r.status().is_success() => {}
            _ => tracing::debug!("away: AgentMux Cloud did not take a confirmation; it is sent again at the next read"),
        }
    }
}

/// The person compared the check codes and says they match. `typed` is the code the panel showed; it is worked out again from what
/// the cloud reports now (the key the browser holds is the one the code names), so a key that changed since is refused.
async fn confirm(state: &AppState, pairing_id: &str, typed: &str) -> Result<(), String> {
    if !away_allowed(state) {
        return Err(OFF.to_string());
    }
    let computer = computer_id()?;
    if !state.mstore.away_offer_live(pairing_id).unwrap_or(false) {
        return Err("NOT_FOUND: that browser was not paired from this computer, or was disconnected".to_string());
    }
    let key = super::away_session::computer_key().ok_or("UNAVAILABLE: this computer has no identity yet")?;
    let listed = fetch_pairings(state).await?;
    confirm_listed(state, &key, &computer, listed, pairing_id, typed).await
}

/// `confirm`, against the pairings as the cloud lists them.
async fn confirm_listed(state: &AppState, key: &ComputerKey, mine: &str, listed: Vec<RelayPairing>, pairing_id: &str, typed: &str) -> Result<(), String> {
    let pairing = listed
        .into_iter()
        .find(|p| p.pairing_id == pairing_id && p.computer_id == mine && !p.revoked)
        .ok_or("NOT_FOUND: AgentMux Cloud has no such paired browser")?;
    if another_key(&state.mstore, key, &pairing) {
        let _ = end_pairing(state, pairing_id, Ended::OtherKey).await;
        return Err("FORBIDDEN: another key turned up for that browser, so its pairing was stopped for safety; pair again".to_string());
    }
    let jkt = pairing.jkt.clone().ok_or("UNAVAILABLE: AgentMux Cloud has no key for that browser yet")?;
    // No code at all is not a match: the cloud reports a pair this computer did not show its key to.
    let Some(code) = code_for(&state.mstore, key, &pairing) else {
        return Err("FORBIDDEN: there is no check code for this browser now; look at the panel again".to_string());
    };
    if !same_code(typed, &code) {
        return Err("FORBIDDEN: that is not the check code for this browser now; look at the code again".to_string());
    }
    match state.mstore.away_confirm(pairing_id, &jkt, agentmux_common::time::now_ms()) {
        Ok(true) => {
            // Done with: the nonce is not kept past the confirmation.
            let _ = state.mstore.away_commit_drop(pairing_id);
            tracing::info!("away: the person confirmed a paired browser's check code");
            Ok(())
        }
        Ok(false) if !state.mstore.away_offer_live(pairing_id).unwrap_or(false) => {
            Err("NOT_FOUND: that pairing was ended; compare the code of the newest one".to_string())
        }
        Ok(false) => Err("FORBIDDEN: that pairing is already confirmed for another browser key".to_string()),
        Err(e) => {
            tracing::warn!(error = %e, "away: could not record a confirmation");
            Err("UNAVAILABLE: this computer could not record the confirmation; try again".to_string())
        }
    }
}

/// Why a pairing is ended from this computer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ended {
    Disconnected,
    /// The person dismissed a row that said it was stopped for safety.
    Dismissed,
    /// The person compared the check codes and they did not match.
    NoMatch,
    /// Another key turned up for this pairing (see `another_key`).
    OtherKey,
}

impl Ended {
    /// What the window says the person pressed.
    fn pressed(mismatch: bool, dismiss: bool) -> Self {
        match (mismatch, dismiss) {
            (true, _) => Ended::NoMatch,
            (false, true) => Ended::Dismissed,
            (false, false) => Ended::Disconnected,
        }
    }
}

async fn end_pairing(state: &AppState, pairing_id: &str, why: Ended) -> Result<(), String> {
    // Only a pairing this computer made is this computer's to end. One already disconnected here may be sent again: the cloud
    // may not have taken it.
    if !state.mstore.away_offer_known(pairing_id).unwrap_or(false) {
        return Err("NOT_FOUND: that browser was not paired from this computer".to_string());
    }
    // First, and whatever the relay answers: the person asked for this browser to stop. It is marked ended in the store (so it is
    // never let in again, restart or not), then its live views end now.
    let marked = state.mstore.away_offer_end(pairing_id, agentmux_common::time::now_ms());
    // Whatever this was, this offer's nonce is not kept, and it is not used again: a new pairing is a new offer with a new nonce.
    let _ = state.mstore.away_commit_drop(pairing_id);
    if why == Ended::OtherKey {
        if let Err(e) = state.mstore.away_stopped_put(pairing_id, agentmux_common::time::now_ms()) {
            tracing::warn!(error = %e, "away: could not record why a pairing was ended");
        }
    }
    match why {
        Ended::NoMatch => tracing::warn!("away: the person says the check codes of a paired browser do not match: a possible interception; the pairing is ended"),
        Ended::OtherKey => tracing::warn!("away: another key turned up for a pairing than the ones this computer showed and saw: a possible interception; the pairing is ended"),
        Ended::Disconnected | Ended::Dismissed => {}
    }
    let ended = state.viewer.away_end(pairing_id);
    if ended > 0 {
        tracing::info!(ended, "away: the person disconnected a paired browser; its live views ended");
    }
    if let Err(e) = marked {
        tracing::warn!(error = %e, "away: could not record a disconnect");
        return Err("UNAVAILABLE: this computer could not record the disconnect; its views were ended, try again".to_string());
    }
    // Dismiss is pressed on a row that says why it was stopped: it is cleared here first, whatever the cloud says. A Disconnect does
    // not clear it: one stopped since its row was drawn is listed again, saying so.
    let dismissed = why == Ended::Dismissed;
    if dismissed {
        state.mstore.away_stopped_clear(pairing_id).map_err(|e| {
            tracing::warn!(error = %e, "away: could not clear a dismissed pairing");
            "UNAVAILABLE: this computer could not clear that browser from the list; try again".to_string()
        })?;
    }
    ended_answer(dismissed, send_revoke(state, pairing_id).await)
}

/// Asks the cloud to end a pairing. Answers its HTTP status.
async fn send_revoke(state: &AppState, pairing_id: &str) -> Result<u16, String> {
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
    Ok(res.status().as_u16())
}

/// What the cloud's answer to ending a pairing (its HTTP status, or why there is none) comes to. A dismissed one is done with here
/// whatever it is; if the cloud still lists it, its row says that it is not confirmed.
fn ended_answer(dismissed: bool, answer: Result<u16, String>) -> Result<(), String> {
    match answer {
        Ok(200..=299) => {
            tracing::info!("away: the person disconnected a paired browser");
            Ok(())
        }
        _ if dismissed => {
            tracing::info!("away: the person dismissed a stopped pairing; AgentMux Cloud did not confirm that it ended");
            Ok(())
        }
        Ok(404) => Err("NOT_FOUND: that browser is no longer paired".to_string()),
        Ok(_) => Err("UNAVAILABLE: AgentMux Cloud did not end the pairing; the browser is still paired".to_string()),
        Err(e) => Err(e),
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
    let is_live = live(state, grant.pairing_id());
    // Live, and confirmed by the person for this browser's key: a grant bound to any other key is not let in, whoever signed it.
    let confirmed = confirmed_for(state, grant.pairing_id(), grant.jkt());
    // Said apart from a pairing that is not live, so the person is told to compare the codes: only with the setting on, and before the grant
    // is spent, so the same grant works once they have.
    if allowed && is_live && !confirmed {
        tracing::info!("away: a browser with a valid grant was refused: the person has not confirmed its check code");
        return Err(AwayRefused::Unconfirmed);
    }
    state.viewer.away_open_feed(allowed, is_live && confirmed, grant, agent, agentmux_common::time::now_ms())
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
            let why = Ended::pressed(cmd.mismatch.unwrap_or(false), cmd.dismiss.unwrap_or(false));
            end_pairing(&s, cmd.pairing_id.trim(), why).await
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::viewer::away_grant::pinned_grant_keys;
    use crate::backend::viewer::ViewerService;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    fn p(id: &str, computer: &str, created: i64, revoked: bool) -> RelayPairing {
        RelayPairing { pairing_id: id.to_string(), computer_id: computer.to_string(), created_ms: created, revoked, jkt: None, browser_nonce: None, revealed: false, computer_key: None, computer_nonce: None, cloud_knows_confirmed: false }
    }

    async fn revoke(state: &AppState, pairing_id: &str, mismatch: bool) -> Result<(), String> {
        end_pairing(state, pairing_id, Ended::pressed(mismatch, false)).await
    }

    async fn dismiss(state: &AppState, pairing_id: &str) -> Result<(), String> {
        end_pairing(state, pairing_id, Ended::pressed(false, true)).await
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
        let got = own_pairings(listed, "me", &made_here, &|_| None, &|_| false, &|_| false);
        let info = |id: &str, created_ms: i64, revoked: bool| AwayPairingInfo {
            pairing_id: id.into(),
            created_ms,
            revoked,
            check_code: None,
            confirmed: false,
            ended_here: false,
            stopped_device: None,
            pair_again: false,
            stopped_for_safety: false,
        };
        assert_eq!(got, vec![info("mine3", 50, false), info("mine2", 40, true), info("mine1", 10, false)]);
    }

    #[test]
    fn a_pairing_shows_the_check_code_for_the_key_the_cloud_reports_and_whether_it_was_confirmed() {
        let mut with_key = p("mine1", "me", 10, false);
        with_key.jkt = Some("browser-key".into());
        let without_key = p("mine2", "me", 5, false);
        let code_of = |p: &RelayPairing| p.jkt.as_deref().map(|jkt| format!("{}/{jkt}", p.pairing_id));
        let got = own_pairings(vec![with_key, without_key], "me", &|_| true, &code_of, &|id| id == "mine1", &|_| true);
        assert_eq!(got[0].check_code.as_deref(), Some("mine1/browser-key"));
        assert!(got[0].confirmed);
        assert_eq!((got[1].check_code.clone(), got[1].confirmed), (None, false), "no key from the cloud, no code to compare");
        assert!(!got[0].pair_again && got[1].pair_again, "a confirmed pairing has nothing left to finish");
    }

    #[test]
    fn nothing_is_listed_when_no_offer_was_made_here() {
        let listed = vec![p("a", "me", 1, false), p("b", "me", 2, false)];
        assert!(own_pairings(listed, "me", &|_| false, &|_| None, &|_| false, &|_| false).is_empty());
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
        // A live pairing the person has not confirmed lets nobody in, and says so apart from one that is not live; nor does one
        // confirmed for another browser key.
        assert_eq!(at(7, &state).err(), Some(ViewRefused::Gate(AwayRefused::Unconfirmed)));
        let elsewhere = "e".repeat(32);
        state.mstore.away_offer_insert(&elsewhere, 1).unwrap();
        assert!(state.mstore.away_confirm(&elsewhere, "another-thumb", 2).unwrap());
        assert_eq!(
            open_view_as(&state, &cloud.grant(&elsewhere, SUB, &jti(8)), &[cloud.point()], &who(), "agent").err(),
            Some(ViewRefused::Gate(AwayRefused::Unconfirmed))
        );
        assert!(state.mstore.away_confirm(&id, "thumb", 2).unwrap());
        // The grant refused as unconfirmed above (7) was not spent: it opens the view now that the person has confirmed.
        let view = at(7, &state).unwrap();
        assert!(view_allowed(&state, &view));
    }

    #[tokio::test]
    async fn with_no_grant_key_pinned_for_the_cloud_in_use_nothing_is_let_in() {
        let state = crate::server::tests::test_state();
        let cloud = Cloud::new();
        let id = "k".repeat(32);
        set_allowed(&state, true);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        // Nothing is pinned yet in this build: a well-formed grant from any key still gets nowhere.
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
        assert!(revoke(&state, &id, false).await.is_err());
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
    async fn a_disconnect_deletes_the_offers_nonce_whether_or_not_it_was_a_mismatch() {
        let state = crate::server::tests::test_state();
        for (n, mismatch) in [false, true].into_iter().enumerate() {
            let id = format!("{n}").repeat(32);
            made_here(&state.mstore, &id);
            assert!(state.mstore.away_commit_nonce(&id).unwrap().is_some());
            // The cloud step fails here for want of a sign-in; the nonce is already gone, and a disconnected offer shows nothing.
            let _ = revoke(&state, &id, mismatch).await;
            assert_eq!(state.mstore.away_commit_nonce(&id).unwrap(), None);
            assert!(state.mstore.away_offer_ended(&id).unwrap());
        }
    }

    #[tokio::test]
    async fn a_disconnect_the_cloud_did_not_take_can_be_sent_again() {
        let state = crate::server::tests::test_state();
        let id = "t".repeat(32);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        let first = revoke(&state, &id, false).await.unwrap_err();
        let again = revoke(&state, &id, false).await.unwrap_err();
        // Both reach the cloud step (which fails here for want of a sign-in); the second is not "not found".
        assert!(!first.starts_with("NOT_FOUND") && !again.starts_with("NOT_FOUND"), "{first} / {again}");
    }

    #[tokio::test]
    async fn a_listed_pairing_says_what_only_this_computer_knows_of_it() {
        let state = crate::server::tests::test_state();
        let id = "u".repeat(32);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        let mut listed = own_pairings(vec![p(&id, "me", 1, false)], "me", &|_| true, &|_| None, &|_| false, &|_| false);
        mark_local(&state, &mut listed[0]);
        assert!(!listed[0].ended_here && listed[0].stopped_device.is_none());

        let device = format!("{}{id}", crate::backend::viewer::away::AWAY_DEVICE_PREFIX);
        state.viewer.stop_viewing(&device);
        mark_local(&state, &mut listed[0]);
        assert_eq!(listed[0].stopped_device.as_deref(), Some(device.as_str()));

        // The cloud step fails for want of a sign-in, so it still lists the pairing: it is marked as ended here, not as revoked.
        assert!(revoke(&state, &id, false).await.is_err());
        mark_local(&state, &mut listed[0]);
        assert!(listed[0].ended_here && !listed[0].revoked);
    }

    #[tokio::test]
    async fn with_the_setting_off_and_no_offer_ever_made_the_list_is_empty_without_asking_the_cloud() {
        let state = crate::server::tests::test_state();
        // The test srv has no cloud sign-in, so asking the cloud would fail.
        assert!(pairings(&state).await.unwrap().pairings.is_empty());
        state.mstore.away_offer_insert(&"v".repeat(32), 1).unwrap();
        assert!(pairings(&state).await.is_err());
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
        assert!(revoke(&state, &other, false).await.unwrap_err().starts_with("NOT_FOUND"));
        assert!(!view.token().is_cancelled());
        assert!(!state.mstore.away_offer_ended(&other).unwrap());
    }

    #[test]
    fn a_new_offer_tells_the_cloud_only_of_the_earlier_ones_it_still_lists_as_paired() {
        let ids = ["paired", "revoked", "elsewhere", "never-claimed"].map(String::from).to_vec();
        let listed = [p("paired", "me", 1, false), p("revoked", "me", 2, true), p("elsewhere", "you", 3, false), p("newest", "me", 4, false)];
        assert_eq!(still_paired(&listed, "me", ids.clone()), vec!["paired".to_string()]);
        assert!(still_paired(&[], "me", ids).is_empty());
    }

    #[test]
    fn an_answer_that_is_no_success_is_not_taken_for_one() {
        for ended in [200, 204, 404] {
            assert_eq!(not_taken(&Ok(ended)), None, "{ended}");
        }
        for status in [401, 403, 429, 500, 503] {
            assert!(not_taken(&Ok(status)).is_some_and(|why| why.contains(&status.to_string())), "{status}");
        }
        assert_eq!(not_taken(&Err("UNAVAILABLE: no answer".to_string())).as_deref(), Some("UNAVAILABLE: no answer"));
    }

    #[test]
    fn only_a_conflict_answer_to_the_reveal_ends_the_offer() {
        assert!(reveal_was_overtaken(409));
        for status in [200, 404, 429, 500, 503] {
            assert!(!reveal_was_overtaken(status), "{status} is a try again, not an interception");
        }
    }

    #[test]
    fn only_a_missing_sign_in_stops_the_reveals() {
        // The reveal loop stops on this kind, and tries again on any other: what the message says does not decide it.
        assert!(matches!(PostError::NoSignIn("anything".to_string()), PostError::NoSignIn(_)));
        assert!(!matches!(PostError::Failed("UNAVAILABLE: sign in to AgentMux Cloud".to_string()), PostError::NoSignIn(_)));
        assert_eq!(PostError::Failed("x".to_string()).into_message(), "x");
    }

    #[test]
    fn the_computer_it_names_must_be_the_install_that_signs() {
        let id = "a".repeat(26);
        assert!(same_install(&id, &id).is_ok());
        let other = "b".repeat(26);
        assert!(same_install(&id, &other).unwrap_err().starts_with("UNAVAILABLE"));
        assert!(same_install(&id, "").is_err());
    }

    #[test]
    fn a_reveal_that_is_not_this_computers_is_told_apart_from_its_own() {
        let (key, nonce) = ([4u8; 65], new_nonce().unwrap());
        let mut pairing = p("x", "me", 5, false);
        assert_eq!(revealed_state(&pairing, &key, &nonce), Revealed::NotYet);
        // The cloud says revealed and holds exactly what was shown: ours, nothing to do.
        pairing.revealed = true;
        pairing.computer_key = Some(URL_SAFE_NO_PAD.encode(key));
        pairing.computer_nonce = Some(URL_SAFE_NO_PAD.encode(nonce));
        assert_eq!(revealed_state(&pairing, &key, &nonce), Revealed::Ours);
        // Another nonce, another key, or revealed with nothing the cloud can name: something else wrote it first.
        let mut other_nonce = pairing.computer_nonce.clone();
        other_nonce = other_nonce.map(|n| URL_SAFE_NO_PAD.encode(&URL_SAFE_NO_PAD.decode(n).unwrap().iter().map(|b| b ^ 1).collect::<Vec<u8>>()));
        assert_eq!(revealed_state(&RelayPairing { computer_nonce: other_nonce, ..clone_of(&pairing) }, &key, &nonce), Revealed::Foreign);
        assert_eq!(revealed_state(&RelayPairing { computer_key: Some(URL_SAFE_NO_PAD.encode([5u8; 65])), ..clone_of(&pairing) }, &key, &nonce), Revealed::Foreign);
        assert_eq!(revealed_state(&RelayPairing { computer_key: None, computer_nonce: None, ..clone_of(&pairing) }, &key, &nonce), Revealed::Foreign);
    }

    fn clone_of(p: &RelayPairing) -> RelayPairing {
        RelayPairing {
            pairing_id: p.pairing_id.clone(),
            computer_id: p.computer_id.clone(),
            created_ms: p.created_ms,
            revoked: p.revoked,
            jkt: p.jkt.clone(),
            browser_nonce: p.browser_nonce.clone(),
            revealed: p.revealed,
            computer_key: p.computer_key.clone(),
            computer_nonce: p.computer_nonce.clone(),
            cloud_knows_confirmed: p.cloud_knows_confirmed,
        }
    }

    fn listed(id: &str, jkt: &str, nonce: &str) -> RelayPairing {
        RelayPairing { jkt: Some(jkt.to_string()).filter(|j| !j.is_empty()), browser_nonce: Some(nonce.to_string()).filter(|n| !n.is_empty()), ..p(id, "me", 5, false) }
    }

    /// The listing as the cloud gives it once it holds this computer's key and nonce.
    fn holding(mut p: RelayPairing, key: &[u8], nonce: &[u8]) -> RelayPairing {
        p.revealed = true;
        p.computer_key = Some(URL_SAFE_NO_PAD.encode(key));
        p.computer_nonce = Some(URL_SAFE_NO_PAD.encode(nonce));
        p
    }

    fn made_here(store: &Store, id: &str) {
        store.away_offer_insert(id, 1).unwrap();
        store.away_commit_put(id, &new_nonce().unwrap(), 1).unwrap();
    }

    #[test]
    fn this_computer_shows_its_nonce_only_after_the_browser_sent_its_own_and_only_to_the_first_pair() {
        let store = Store::open_in_memory().unwrap();
        let id = "a".repeat(32);
        made_here(&store, &id);
        let (jkt, nonce) = ("t".repeat(43), URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        // A missing value and one of the wrong size are made here, not written out.
        let (none, short) = (String::new(), URL_SAFE_NO_PAD.encode(&new_nonce().unwrap()[..5]));
        // Nothing, a key alone, a nonce alone, a nonce of the wrong size or a key of the wrong form: nothing is shown.
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &none, &none), 2), None);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &jkt, &none), 2), None);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &none, &nonce), 2), None);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &jkt, &short), 2), None);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, "not-a-thumbprint", &nonce), 2), None);
        // The pair the browser sent: shown, and a retry of the same pair gets the same.
        let shown = nonce_to_show(&store, "me", &listed(&id, &jkt, &nonce), 3).unwrap();
        assert_eq!(shown.len(), NONCE_LEN);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &jkt, &nonce), 4), Some(shown));
        // Another pair, whichever part differs: never, once the first was shown.
        let other_nonce = URL_SAFE_NO_PAD.encode(new_nonce().unwrap());
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &jkt, &other_nonce), 5), None);
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &"u".repeat(43), &nonce), 5), None);
    }

    #[test]
    fn nothing_is_shown_for_a_pairing_of_another_computer_or_a_disconnected_one() {
        let store = Store::open_in_memory().unwrap();
        let id = "b".repeat(32);
        made_here(&store, &id);
        let (jkt, nonce) = ("t".repeat(43), URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        let mut other_computer = listed(&id, &jkt, &nonce);
        other_computer.computer_id = "you".into();
        assert_eq!(nonce_to_show(&store, "me", &other_computer, 2), None);
        let mut revoked = listed(&id, &jkt, &nonce);
        revoked.revoked = true;
        assert_eq!(nonce_to_show(&store, "me", &revoked, 2), None);
        // Not an offer made here at all.
        assert_eq!(nonce_to_show(&store, "me", &listed(&"c".repeat(32), &jkt, &nonce), 2), None);
        // Disconnected on this computer after the browser sent its pair: nothing is shown.
        store.away_offer_end(&id, 3).unwrap();
        assert_eq!(nonce_to_show(&store, "me", &listed(&id, &jkt, &nonce), 4), None);
    }

    #[test]
    fn the_code_is_worked_out_only_for_the_pair_this_computer_showed_its_nonce_to() {
        let store = Store::open_in_memory().unwrap();
        let key = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        let id = "d".repeat(32);
        made_here(&store, &id);
        let (jkt, nonce) = ("t".repeat(43), URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        let pairing = listed(&id, &jkt, &nonce);
        assert_eq!(code_for(&store, &key, &pairing), None, "nothing is shown yet, so no code");
        let shown = nonce_to_show(&store, "me", &pairing, 2).unwrap();
        let expected = check_code(&id, key.public(), &shown, &jkt, &URL_SAFE_NO_PAD.decode(&nonce).unwrap());
        // Recorded here, but the send did not arrive: the cloud lists nothing of this computer's, so there is no code to confirm yet.
        assert_eq!(code_for(&store, &key, &pairing), None);
        let held = |p: RelayPairing| holding(p, key.public(), &shown);
        assert_eq!(code_for(&store, &key, &held(listed(&id, &jkt, &nonce))).as_deref(), Some(expected.as_str()));
        // Another key held as this computer's: no code.
        let other = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        assert_eq!(code_for(&store, &key, &holding(listed(&id, &jkt, &nonce), other.public(), &shown)), None);
        // The cloud now reports another browser key or nonce: no code, so nothing can be confirmed for it.
        let changed = URL_SAFE_NO_PAD.encode(new_nonce().unwrap());
        assert_eq!(code_for(&store, &key, &held(listed(&id, &jkt, &changed))), None);
        assert_eq!(code_for(&store, &key, &held(listed(&id, &"u".repeat(43), &nonce))), None);
        // The nonce is deleted at confirmation or disconnect: no code after.
        store.away_commit_drop(&id).unwrap();
        assert_eq!(code_for(&store, &key, &held(listed(&id, &jkt, &nonce))), None);
    }

    #[test]
    fn a_pairing_that_can_never_get_a_code_is_told_apart_from_one_still_waiting() {
        let store = Store::open_in_memory().unwrap();
        let id = "g".repeat(32);
        let (jkt, nonce) = ("t".repeat(43), URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        let none = String::new();
        // No nonce is kept for it (an earlier version began it).
        store.away_offer_insert(&id, 1).unwrap();
        assert!(cannot_go_on(&store, &listed(&id, &jkt, &nonce), 10));
        made_here(&store, &id);
        // Waiting: the browser may still send its key, until the time for that has passed.
        assert!(!cannot_go_on(&store, &listed(&id, &none, &none), 10));
        assert!(cannot_go_on(&store, &listed(&id, &none, &none), 6 + COMMIT_KEEP_MS));
        assert!(!cannot_go_on(&store, &listed(&id, &jkt, &nonce), 6 + COMMIT_KEEP_MS), "what it sent is here, however long ago");
        // One of the two alone (an earlier version), or a value of the wrong form.
        assert!(cannot_go_on(&store, &listed(&id, &jkt, &none), 10));
        assert!(cannot_go_on(&store, &listed(&id, "not-a-thumbprint", &nonce), 10));
        // Shown to one pair; the cloud then reports another, or none.
        assert!(nonce_to_show(&store, "me", &listed(&id, &jkt, &nonce), 11).is_some());
        assert!(!cannot_go_on(&store, &listed(&id, &jkt, &nonce), 12));
        assert!(cannot_go_on(&store, &listed(&id, &"u".repeat(43), &nonce), 12));
        assert!(cannot_go_on(&store, &listed(&id, &none, &none), 12));
    }

    #[tokio::test]
    async fn another_key_held_as_this_computers_ends_the_pairing_and_says_why() {
        let state = crate::server::tests::test_state();
        let key = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        // Another computer's key and a nonce, as the cloud might hold them in this one's place.
        let other = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        let theirs = new_nonce().unwrap();
        // Also for a pairing the cloud already calls revoked.
        for (id, revoked) in [("i".repeat(32), false), ("j".repeat(32), true)] {
            made_here(&state.mstore, &id);
            let mut answer = [holding(listed(&id, &"t".repeat(43), &URL_SAFE_NO_PAD.encode(new_nonce().unwrap())), other.public(), &theirs)];
            answer[0].revoked = revoked;
            show_to_browsers(&state, "me", &key, &mut answer).await;
            assert!(!state.mstore.away_offer_live(&id).unwrap());
            let mut rows = own_pairings(answer.into(), "me", &|_| true, &|_| None, &|_| false, &|_| true);
            mark_local(&state, &mut rows[0]);
            assert!(rows[0].stopped_for_safety && !rows[0].pair_again);
            // Dismissed: it goes here, although the cloud does not take it (no sign-in here), and stays ended.
            assert_eq!(dismiss(&state, &id).await, Ok(()));
            assert!(!state.mstore.away_stopped(&id).unwrap());
            assert!(!state.mstore.away_offer_live(&id).unwrap());
        }
    }

    /// An offer made here whose browser sent its key and which this computer showed its own to, as the cloud lists it, and its code.
    fn offered_and_shown(state: &AppState, key: &ComputerKey, id: &str, jkt: &str, now: i64) -> (RelayPairing, String) {
        assert!(state.mstore.away_offer_start(id, &new_nonce().unwrap(), now).unwrap().is_some());
        let sent = listed(id, jkt, &URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        let shown = nonce_to_show(&state.mstore, "me", &sent, now).unwrap();
        let row = holding(sent, key.public(), &shown);
        let code = code_for(&state.mstore, key, &row).unwrap();
        (row, code)
    }

    #[tokio::test]
    async fn only_the_newest_offer_can_be_confirmed_whatever_the_cloud_lists() {
        let state = crate::server::tests::test_state();
        let key = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        let (earlier, newest) = ("1".repeat(32), "2".repeat(32));
        let (row_a, code_a) = offered_and_shown(&state, &key, &earlier, &"a".repeat(43), 10);
        let (row_b, code_b) = offered_and_shown(&state, &key, &newest, &"b".repeat(43), 20);
        let both = || vec![clone_of(&row_a), clone_of(&row_b)];
        // The cloud lists only the earlier one, or both: the earlier one is refused, with its own code too.
        assert!(confirm_listed(&state, &key, "me", vec![clone_of(&row_a)], &earlier, &code_a).await.is_err());
        assert!(confirm_listed(&state, &key, "me", both(), &earlier, &code_a).await.is_err());
        assert_eq!(state.mstore.away_confirmed_jkt(&earlier).unwrap(), None);
        // No row shows a code for it, so there is nothing to press.
        let rows = own_pairings(both(), "me", &|_| true, &|p| code_for(&state.mstore, &key, p), &|_| false, &|_| false);
        let with_code: Vec<&str> = rows.iter().filter(|r| r.check_code.is_some()).map(|r| r.pairing_id.as_str()).collect();
        assert_eq!(with_code, vec![newest.as_str()]);
        assert_eq!(confirm_listed(&state, &key, "me", both(), &newest, &code_b).await, Ok(()));
        assert_eq!(state.mstore.away_confirmed_jkt(&newest).unwrap(), Some("b".repeat(43)));
    }

    #[tokio::test]
    async fn a_pairing_stopped_for_safety_is_listed_until_dismissed_also_when_the_cloud_leaves_it_out() {
        let state = crate::server::tests::test_state();
        let id = "3".repeat(32);
        state.mstore.away_offer_insert(&id, 5).unwrap();
        state.mstore.away_offer_end(&id, 6).unwrap();
        state.mstore.away_stopped_put(&id, 6).unwrap();
        let other = own_pairings(vec![p("newer", "me", 9, false)], "me", &|_| true, &|_| None, &|_| true, &|_| false);
        let mut rows = with_stopped(other, state.mstore.away_stopped_list().unwrap());
        rows.iter_mut().for_each(|p| mark_local(&state, p));
        assert_eq!(rows.iter().map(|r| r.pairing_id.as_str()).collect::<Vec<_>>(), vec!["newer", id.as_str()]);
        assert!(rows[1].stopped_for_safety && rows[1].revoked && !rows[1].ended_here && !rows[1].pair_again);
        // Listed by the cloud as well: once.
        let own = own_pairings(vec![p(&id, "me", 5, false)], "me", &|_| true, &|_| None, &|_| false, &|_| false);
        assert_eq!(with_stopped(own, state.mstore.away_stopped_list().unwrap()).len(), 1);
        state.mstore.away_stopped_clear(&id).unwrap();
        assert!(with_stopped(Vec::new(), state.mstore.away_stopped_list().unwrap()).is_empty());
    }

    #[tokio::test]
    async fn another_browser_key_after_this_computer_showed_its_own_stops_the_pairing_for_safety() {
        let state = crate::server::tests::test_state();
        let key = ComputerKey::from_seed(&new_nonce().unwrap()).unwrap();
        // Seen at a read of the list, and at a confirmation.
        for (id, at_confirm) in [("4".repeat(32), false), ("5".repeat(32), true)] {
            let (row, code) = offered_and_shown(&state, &key, &id, &"t".repeat(43), 10);
            let mut changed = clone_of(&row);
            changed.jkt = Some("u".repeat(43));
            if at_confirm {
                assert!(confirm_listed(&state, &key, "me", vec![changed], &id, &code).await.is_err());
            } else {
                show_to_browsers(&state, "me", &key, &mut [changed]).await;
            }
            assert!(state.mstore.away_stopped(&id).unwrap(), "at_confirm: {at_confirm}");
            assert!(!state.mstore.away_offer_live(&id).unwrap());
            assert_eq!(state.mstore.away_confirmed_jkt(&id).unwrap(), None);
        }
        // The same key with another nonce is not another key: that pairing can't finish, and nothing more is said of it.
        let id = "6".repeat(32);
        let (row, _) = offered_and_shown(&state, &key, &id, &"t".repeat(43), 10);
        let mut again = clone_of(&row);
        again.browser_nonce = Some(URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        assert!(cannot_go_on(&state.mstore, &again, 11));
        show_to_browsers(&state, "me", &key, &mut [again]).await;
        assert!(!state.mstore.away_stopped(&id).unwrap());
    }

    #[tokio::test]
    async fn nothing_is_confirmed_while_away_is_off() {
        let state = crate::server::tests::test_state();
        let id = "7".repeat(32);
        state.mstore.away_offer_insert(&id, 1).unwrap();
        assert_eq!(confirm(&state, &id, "0000").await, Err(OFF.to_string()));
        set_allowed(&state, true);
        assert_ne!(confirm(&state, &id, "0000").await, Err(OFF.to_string()));
    }

    #[tokio::test]
    async fn a_stopped_pairing_is_listed_with_the_error_when_the_list_cannot_be_read_and_goes_once_dismissed() {
        // The test srv has no cloud sign-in, so its list can never be read and no Disconnect is taken.
        let state = crate::server::tests::test_state();
        let (id, other) = ("8".repeat(32), "9".repeat(32));
        state.mstore.away_offer_insert(&other, 4).unwrap();
        state.mstore.away_offer_insert(&id, 5).unwrap();
        state.mstore.away_offer_end(&id, 6).unwrap();
        state.mstore.away_stopped_put(&id, 6).unwrap();
        for on in [true, false] {
            set_allowed(&state, on);
            let got = pairings(&state).await.unwrap();
            assert_eq!(got.pairings.iter().map(|r| r.pairing_id.as_str()).collect::<Vec<_>>(), vec![id.as_str()]);
            assert!(got.pairings[0].stopped_for_safety && got.pairings[0].revoked);
            assert!(got.list_error.is_some());
        }
        assert_eq!(dismiss(&state, &id).await, Ok(()));
        assert!(!state.mstore.away_stopped(&id).unwrap());
        assert!(state.mstore.away_offer_ended(&id).unwrap());
        // Nothing stopped is left: the error alone.
        assert!(pairings(&state).await.is_err());
        // A pairing that was not stopped still says that its Disconnect was not taken.
        assert!(revoke(&state, &other, false).await.is_err());
    }

    #[tokio::test]
    async fn only_a_dismiss_takes_a_stopped_pairing_off_the_list() {
        let state = crate::server::tests::test_state();
        let id = "0".repeat(32);
        state.mstore.away_offer_insert(&id, 5).unwrap();
        state.mstore.away_offer_end(&id, 6).unwrap();
        state.mstore.away_stopped_put(&id, 6).unwrap();
        // Disconnect or "It doesn't match", pressed on a row that did not say so yet: it is still listed, saying so.
        for mismatch in [false, true] {
            let _ = revoke(&state, &id, mismatch).await;
            assert!(state.mstore.away_stopped(&id).unwrap(), "mismatch: {mismatch}");
            assert!(pairings(&state).await.unwrap().pairings[0].stopped_for_safety);
        }
        assert_eq!(dismiss(&state, &id).await, Ok(()));
        assert!(!state.mstore.away_stopped(&id).unwrap());
        // Pressed twice: the second has nothing more to say.
        assert_eq!(dismiss(&state, &id).await, Ok(()));
    }

    #[test]
    fn dismissing_a_stopped_pairing_clears_it_when_the_cloud_no_longer_knows_the_browser() {
        let no_answer = || Err("UNAVAILABLE: AgentMux Cloud did not answer".to_string());
        // Dismissed: whatever the cloud says, there is nothing more to tell the person.
        for answer in [Ok(200), Ok(404), Ok(503), no_answer()] {
            assert_eq!(ended_answer(true, answer), Ok(()));
        }
        // An ordinary Disconnect says what happened.
        assert_eq!(ended_answer(false, Ok(204)), Ok(()));
        assert!(ended_answer(false, Ok(404)).unwrap_err().starts_with("NOT_FOUND"));
        assert!(ended_answer(false, Ok(503)).unwrap_err().starts_with("UNAVAILABLE"));
        assert_eq!(ended_answer(false, no_answer()).unwrap_err(), no_answer().unwrap_err());
    }

    #[test]
    fn the_cloud_is_told_of_a_confirmation_only_for_the_confirmed_key_of_a_live_pairing_of_this_computer() {
        let store = Store::open_in_memory().unwrap();
        let id = "e".repeat(32);
        made_here(&store, &id);
        let (jkt, nonce) = ("t".repeat(43), URL_SAFE_NO_PAD.encode(new_nonce().unwrap()));
        let pairing = listed(&id, &jkt, &nonce);
        assert_eq!(confirmation_to_send(&store, "me", &pairing), None, "not confirmed here");
        assert!(store.away_confirm(&id, &jkt, 2).unwrap());
        assert_eq!(confirmation_to_send(&store, "me", &pairing), Some(jkt.clone()));
        let mut knows = clone_of(&pairing);
        knows.cloud_knows_confirmed = true;
        assert_eq!(confirmation_to_send(&store, "me", &knows), None);
        assert_eq!(confirmation_to_send(&store, "me", &listed(&id, &"u".repeat(43), &nonce)), None, "another key");
        assert_eq!(confirmation_to_send(&store, "you", &pairing), None, "another computer's");
        let mut revoked = clone_of(&pairing);
        revoked.revoked = true;
        assert_eq!(confirmation_to_send(&store, "me", &revoked), None);
        store.away_offer_end(&id, 3).unwrap();
        assert_eq!(confirmation_to_send(&store, "me", &pairing), None, "disconnected here");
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
