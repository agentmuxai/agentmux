// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pairing with another machine on the LAN (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` section 4) and the records it makes.
//!
//! - [`peer`] is what the other machine calls: the hello, its answer, the nonce, the answers of the two people and the sealing
//!   records, the notice that ends a pairing, and the list of agents shared. Every message is signed with the sender's install key and names
//!   the session and the receiver, so none depends on the LAN key or can be replayed to another machine.
//! - [`person`] is what the person does, in the app: ask, accept, type the code, answer, cancel, unpair, name, share. Only the person: the
//!   host's own token on the desktop, the confirmed browser session of a Headless instance. An agent that holds the instance key is refused,
//!   and MuxAPI has no action for any of it.
//! - [`ops`] makes and ends the records: the pairing, the person in People, the notice, the agents shared, and the event.
//!
//! The session state machine and its limits are `backend::lan::pairing::session`; this module carries the messages and keeps what they make.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::backend::lan::discovery::{peer_base_url, LanInstance};
use crate::backend::lan::pairing::event::LanPairingEvent;
use crate::backend::lan::pairing::session::{Phase, Refusal, Registry, Role, UNREACHED};
use crate::backend::lan::pairing::wire::{self, Head, NoticeData, Signed};
use crate::backend::mps_events::LanPairing;
use crate::backend::storage::error::StoreError;
use crate::backend::storage::muxbus::{MuxBusCredentials, KEYRING_BUSY};
use crate::backend::storage::muxbus_lock::is_busy as is_keyring_busy;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_retry::{reach_of_error, reach_of_status, to_computer, Reach};
use crate::server::AppState;

pub(crate) use crate::backend::lan::pairing::record::{clean, peer_of};

pub(crate) mod legacy;
pub(crate) mod lists;
pub(crate) mod ops;
pub(crate) mod peer;
pub(crate) mod person;
pub(crate) mod presence;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod legacy_tests;
#[cfg(test)]
mod restart_tests;

/// The route the other machines post to; one segment per message.
pub(crate) const PEER_ROUTE: &str = "/agentmux/lan/pair";

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

/// The sessions of this machine. Held only for the short, synchronous steps of the state machine, never across an await.
pub(crate) fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.get_or_init(|| Mutex::new(Registry::new())).lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn now() -> i64 {
    agentmux_common::time::now_secs()
}

pub(crate) fn wan(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

/// This install, as it speaks in a pairing.
#[derive(Clone)]
pub(crate) struct Me {
    pub id: String,
    pub seed: [u8; 32],
    pub key: [u8; 32],
    pub host: String,
    pub person_id: String,
    pub name: String,
    /// The signed-in account's id: the secret behind `person_id`, used only to prove a same-account claim (never sent, never shown).
    pub account: Option<String>,
}

impl Me {
    /// The proof that goes in a hello or accept to `to` (empty when this machine is not signed in).
    pub(crate) fn account_proof(&self, sid: &str, to: &str) -> String {
        self.account.as_deref().map(|a| crate::backend::lan::pairing::person::account_proof(a, sid, &self.id, to)).unwrap_or_default()
    }

    /// Whether the machine `from`, which announced `person_id`, proved in `sid` that it holds this machine's account: the same person id and the
    /// proof (the person id alone is public and proves nothing).
    pub(crate) fn same_account_as(&self, person_id: &str, sid: &str, from: &str, claimed: &str) -> bool {
        person_id == self.person_id && self.account.as_deref().is_some_and(|a| crate::backend::lan::pairing::person::account_proof_holds(a, sid, from, &self.id, claimed))
    }

    pub(crate) fn head(&self, sid: &str, to: &str) -> Head {
        Head { sid: sid.to_string(), from: self.id.clone(), to: to.to_string(), ts: now() }
    }
}

/// The name the operating system gives the person at this machine.
fn os_user() -> String {
    ["USERNAME", "USER"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())).unwrap_or_else(|| "someone".to_string())
}

/// This machine's person (section 3.1): the signed-in account's, else the one made the first time it paired.
/// A credential store that could not answer is an error, not "signed out": minting a local person then
/// would make this machine identify an already-signed-in person differently until the store clears.
async fn local_person(state: &AppState, wan: &WanIdentityStore) -> Result<(String, String, Option<String>), String> {
    let stored = wan.lan_person_get().ok().flatten();
    let name = stored.as_ref().map(|s| s.1.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(os_user);
    // The route tests sign this machine in to an account without a keychain.
    #[cfg(test)]
    if let Some(sub) = tests::TEST_ACCOUNT.lock().unwrap().clone() {
        return Ok((crate::backend::lan::pairing::person::account_person_id(&sub), name, Some(sub)));
    }
    let store = state.mstore.clone();
    let load = tokio::task::spawn_blocking(move || store.muxbus_load_waiting(std::time::Duration::from_secs(20)))
        .await
        .map_err(|e| format!("the MuxBus sign-in store could not be read: {e}"))?;
    let sub = person_sub_from_load(load)?;
    if let Some(sub) = sub {
        let id = crate::backend::lan::pairing::person::account_person_id(&sub);
        let _ = wan.lan_person_own_id(&id);
        return Ok((id, name, Some(sub)));
    }
    if let Some((id, _)) = stored {
        return Ok((id, name, None));
    }
    let id = crate::backend::lan::pairing::person::new_local_person_id();
    let _ = wan.lan_person_own_id(&id);
    let _ = wan.lan_person_set(&id, &name);
    Ok((id, name, None))
}

/// What the credential read means for this machine's person: an account's subject, signed out, or the
/// store could not answer. A busy store keeps the person's fix (unlock the keyring) rather than
/// becoming "signed out".
fn person_sub_from_load(load: Result<Option<MuxBusCredentials>, StoreError>) -> Result<Option<String>, String> {
    match load {
        Ok(creds) => Ok(creds.map(|c| c.user_sub).filter(|s| !s.is_empty())),
        Err(e) if is_keyring_busy(&e) => Err(KEYRING_BUSY.to_string()),
        Err(e) => Err(format!("the MuxBus sign-in store could not be read: {e}")),
    }
}

/// The person id the computer of `pairing`, another person's, knows this one by, when it is one this computer has had. Such a computer goes
/// on being told that one, whatever this computer goes by now.
pub(crate) fn known_as(state: &AppState, pairing: &Pairing) -> Option<String> {
    if pairing.relation != Relation::Other {
        return None;
    }
    let known = crate::backend::lan_seal::known_to_peer_as(pairing)?;
    wan(state)?.lan_person_held().ok()?.contains(&known).then_some(known)
}

/// [`known_as`] for the computer that is called with `auth_key`: it can be reached at an address other than its listed one.
pub(crate) fn known_as_at(state: &AppState, auth_key: &str) -> Option<String> {
    let at = state.lan_discovery.get_all_instances().into_iter().find(|p| !auth_key.is_empty() && p.auth_key == auth_key)?;
    known_as(state, &wan(state)?.lan_pairing_get(&at.install_id).ok()??)
}

/// This install and its person. The install key is made when it is first needed, signed in or not.
pub(crate) async fn me(state: &AppState) -> Result<Me, String> {
    let wan = wan(state).ok_or("this machine has no identity store to pair with")?;
    let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| format!("this machine's install key could not be made: {e}"))?;
    let (person_id, name, account) = local_person(state, &wan).await?;
    // Every id this machine has had stays "me" to it, so what was made under one outlives a sign-in or a sign-out.
    let stored = wan.lan_person_get().ok().flatten().map(|(id, _)| id);
    for id in stored.iter().chain([&person_id]) {
        if let Err(e) = wan.lan_person_hold(id) {
            tracing::warn!(error = %e, "lan pairing: this machine's person id could not be kept");
        }
    }
    Ok(Me { id: instance.instance_id, seed: instance.private_key, key: instance.public_key, host: state.hostname.clone(), person_id, name, account })
}

/// The LAN peer that announces `install_id`, if one is on the network now.
pub(crate) fn peer_on_network(state: &AppState, install_id: &str) -> Option<LanInstance> {
    state.lan_discovery.entry_of_install(install_id)
}

pub(crate) fn ip_of(peer: &LanInstance) -> Option<IpAddr> {
    peer.address.parse().ok()
}

/// Send one signed message to a peer's pairing route. The answer is the peer's own sentence when it refused. A message that
/// met no connection or a 401 was not taken: the list is looked at once more, for the entry of a computer that restarted.
pub(crate) async fn post(state: &AppState, peer: &LanInstance, route: &str, msg: &Signed) -> Result<(), String> {
    post_for_answer(state, peer, route, msg).await.map(|_| ())
}

/// [`post`], with what the peer answered.
async fn post_for_answer(state: &AppState, peer: &LanInstance, route: &str, msg: &Signed) -> Result<serde_json::Value, String> {
    to_computer(state, peer, |peer| post_once(state, peer, route, msg)).await
}

async fn post_once(state: &AppState, peer: LanInstance, route: &str, msg: &Signed) -> Result<serde_json::Value, (String, Reach)> {
    let address = crate::backend::lan::discovery::reach::address_to_call(&peer).await;
    let url = format!("{}{PEER_ROUTE}/{route}", peer_base_url(&address, peer.port));
    let response = state.local_http_client.post(url).header(agentmux_common::AUTH_KEY_HEADER, &peer.auth_key).timeout(std::time::Duration::from_secs(8)).json(msg).send().await;
    let response = response.map_err(|e| (format!("{UNREACHED} {e}"), reach_of_error(&e)))?;
    if response.status().is_success() {
        let body = response.json::<serde_json::Value>().await.ok();
        return Ok(body.and_then(|mut v| v.get_mut("data").map(serde_json::Value::take)).unwrap_or_default());
    }
    let status = response.status();
    let said = response.json::<serde_json::Value>().await.ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
    Err((said.unwrap_or_else(|| format!("that machine answered {status}")), reach_of_status(status)))
}

/// How often a pairing in progress is looked at.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// How the reason starts when the machine that was asked says it could not connect back here. The panels read it.
pub(crate) const NOT_BACK: &str = "couldn't connect back:";

/// One look at the pairing `sid`: whether to look again. A session whose time has run out ends and the panels are told, though nobody
/// read the list. While this machine waits for Pair to be pressed, it asks the other one whether that one failed to connect back.
pub(crate) async fn look(state: &AppState, me: &Me, sid: &str, install_id: &str, now: i64) -> bool {
    let view = {
        let mut sessions = registry();
        sessions.sweep(now);
        sessions.get(sid)
    };
    let Some(view) = view else {
        publish(state, install_id, "", "progress", "the request is gone");
        return false;
    };
    match view.phase {
        Phase::Done => false,
        Phase::Failed => {
            publish(state, install_id, &view.person_id, "failed", view.failed.as_deref().unwrap_or_default());
            false
        }
        Phase::Hello if view.role == Role::Asking => {
            let Some(why) = their_unreached(state, me, sid, install_id).await else { return true };
            let why = format!("{NOT_BACK} {why}");
            if registry().cancel(sid, &why, now) {
                publish(state, install_id, "", "failed", &why);
            }
            false
        }
        _ => true,
    }
}

/// What the machine that was asked says about connecting back here; nothing from one that is away or does not know the question.
async fn their_unreached(state: &AppState, me: &Me, sid: &str, install_id: &str) -> Option<String> {
    let peer = peer_on_network(state, install_id)?;
    let question = wire::sign(&me.seed, wire::STATUS, &me.head(sid, install_id), &NoticeData::default());
    let answer = post_for_answer(state, &peer, "status", &question).await.ok()?;
    let why = clean(answer.get("unreached")?.as_str()?, 300);
    (!why.is_empty()).then_some(why)
}

/// Look at the pairing `sid` until it is over.
pub(crate) fn watch(state: &AppState, me: &Me, sid: &str, install_id: &str) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let (state, me, sid, install_id) = (state.clone(), me.clone(), sid.to_string(), install_id.to_string());
    runtime.spawn(async move {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            if !look(&state, &me, &sid, &install_id, self::now()).await {
                break;
            }
        }
    });
}

/// Tell the windows, and Chat, that a pairing or a session changed (`lan:pairing`).
pub(crate) fn publish(state: &AppState, install_id: &str, person_id: &str, what: &str, reason: &str) {
    state.broker.publish_event::<LanPairing>(&LanPairingEvent::new(install_id, person_id, what, reason), vec![], 1);
}

pub(crate) fn ok(extra: serde_json::Value) -> Response {
    // `data` is where the host's relay and the browser's request read the answer from.
    Json(json!({ "ok": true, "data": extra })).into_response()
}

pub(crate) fn no(status: StatusCode, reason: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": reason }))).into_response()
}

/// The answer to a call the session registry refused.
pub(crate) fn refused(why: &Refusal) -> Response {
    let status = match why {
        Refusal::Blocked | Refusal::RateLimited | Refusal::Full => StatusCode::TOO_MANY_REQUESTS,
        Refusal::Unknown => StatusCode::NOT_FOUND,
        _ => StatusCode::CONFLICT,
    };
    no(status, &why.reason())
}

/// A nonce from its hex.
pub(crate) fn nonce_of(hex_text: &str) -> Option<[u8; 16]> {
    hex::decode(hex_text).ok()?.try_into().ok()
}

/// A fresh session id.
pub(crate) fn new_sid() -> String {
    hex::encode(crate::backend::viewer::pairing::random_bytes::<16>())
}
