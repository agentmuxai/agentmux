// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! LAN key continuity (`docs/specs/SPEC_LAN_KEY_CONTINUITY_2026_10_29.md`): a
//! pinned name whose agent now shows a different key moves to it with no
//! person in the loop, but only when the install that hosts the agent vouches
//! for the key with a certificate, and this machine already trusts that
//! install. Anything else stays refused.
//!
//! The same certificate is what makes a name's FIRST pin: a name with no pin is pinned only when a
//! trusted install vouches for the key it shows ([`on_first_contact`]); an unvouched first key is
//! never pinned by itself and its messages stay unproven until the person accepts it.
//!
//! The sending half is [`issue_cert`]: the lookup answer for an agent carries
//! `lan_cert`, a [`WanKeyRecord`] (channel `lan`) signed by the install's own
//! key. The receiving half is [`move_if_vouched`], called when the name pin
//! and the key just shown disagree, and by the agent route of `pins.adopt`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use agentmux_common::jekt_sign::WanKeyRecord;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::json;

use super::AppState;
use crate::backend::storage::lan_peer_pin_installs::PinInstall;

/// The channel a LAN key's certificate names.
pub(crate) const CERT_CHANNEL: &str = "lan";
/// How far from now a certificate's time may be: it is signed when the answer
/// is given, so an old copy is a replay.
pub(crate) const CERT_MAX_AGE_SECS: i64 = 600;
/// An unvouched key is not looked into again for this long, so a peer that
/// keeps showing one cannot make this machine ask the directory every time.
const RECHECK_AFTER_SECS: i64 = 60;
/// At most this many unvouched keys are remembered at once; past it a key is simply looked into again.
const MAX_UNVOUCHED: usize = 1024;

/// What made the issuing install trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Path {
    /// This machine had already pinned the install for some agent.
    PinnedInstance,
    /// The signed-in account's install list shows it live and not revoked.
    AccountDirectory,
}

impl Path {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Path::PinnedInstance => "pinned-instance",
            Path::AccountDirectory => "account-directory",
        }
    }
}

/// The certificate for `agent`'s LAN key (`public_key_b64`), signed by this
/// install now. `None` when this install has no WAN identity or the key is not
/// a key.
pub(crate) fn issue_cert(state: &AppState, agent: &str, public_key_b64: &str) -> Option<WanKeyRecord> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok()?;
    let key: [u8; 32] = BASE64.decode(public_key_b64).ok()?.try_into().ok()?;
    WanKeyRecord::certify(&instance.private_key, agent, CERT_CHANNEL, &key, &instance.host_hint, agentmux_common::time::now_secs())
}

/// The pin and the key just shown disagree: move the pin if the hosting install vouches for the key,
/// else record why it stays refused. `true` means carry on verifying under the (moved) pin.
pub(super) async fn on_mismatch(state: &AppState, claimed: &str, observed_key: &[u8]) -> bool {
    let cert = state.lan_discovery.cached_lan_cert(claimed);
    match move_if_vouched(state, claimed, observed_key, cert.as_ref(), "automatic", false).await {
        Ok(_) => true,
        Err(why) => {
            super::lan_refusals::pin_mismatch_with(claimed, &BASE64.encode(observed_key), cert, Some(why));
            false
        }
    }
}

/// A name has no pin and shows `observed_key`: pin it only if a trusted install vouches for it. `true`
/// means carry on verifying under the (new) pin. `false` leaves the name unpinned and the message
/// unproven, and keeps the key for the pin screen, which asks the person once to accept it.
pub(super) async fn on_first_contact(state: &AppState, claimed: &str, observed_key: &[u8]) -> bool {
    let cert = state.lan_discovery.cached_lan_cert(claimed);
    match move_if_vouched(state, claimed, observed_key, cert.as_ref(), "automatic", false).await {
        Ok(_) => true,
        Err(why) => {
            super::lan_refusals::first_contact_with(claimed, &BASE64.encode(observed_key), cert, Some(why));
            false
        }
    }
}

/// A machine's sender-key lookup answer with this install's certificate for the key, as an agent's key is answered, so a
/// peer that trusts the install pins it at first contact (a Swarm broadcast, a quiet note) instead of waiting for the person.
pub(super) fn with_sender_cert(state: &AppState, mut sender: serde_json::Value) -> serde_json::Value {
    let shown = sender.get("agent_id").zip(sender.get("lan_public_key")).and_then(|(a, k)| Some((a.as_str()?.to_string(), k.as_str()?.to_string())));
    // Only this install's own sender name, and only for the key stored for it: nothing else is ever certified here.
    let own = |agent: &str, key: &str| {
        agent == crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname) && state.mstore.agent_lan_public_key_load(agent).ok().flatten().as_deref() == Some(key)
    };
    if let (Some((agent, key)), Some(obj)) = (shown, sender.as_object_mut()) {
        if own(&agent, &key) {
            add_cert(state, &agent, &key, obj);
        }
    }
    sender
}

/// Put this install's certificate for `public_key_b64` into a lookup answer as `lan_cert`.
pub(super) fn add_cert(state: &AppState, agent: &str, public_key_b64: &str, answer: &mut serde_json::Map<String, serde_json::Value>) {
    // An agent that moved to another computer is no longer vouched for from here: the old key gets no certificate and no
    // statement that this install hosts it, so a copy of it gains nothing.
    if moved_off(state, agent) {
        return;
    }
    if let Some(cert) = issue_cert(state, agent, public_key_b64) {
        // The agent's own word that this install hosts it: another install can wrap the public key in a
        // certificate of its own, but cannot sign for the agent.
        let pair = state.mstore.agent_lan_key_ensure(agent).ok().filter(|p| p.public_key == public_key_b64);
        let private = pair.and_then(|p| BASE64.decode(p.private_key).ok());
        if let Some(sig) = private.and_then(|k| agentmux_common::lan_install_binding::sign_lan_install_binding(&k, agent, &cert.instance_id, cert.issued_at)) {
            answer.insert("lan_install_sig".to_string(), json!(sig));
        }
        answer.insert("lan_cert".to_string(), json!(cert));
    }
}

/// Whether the agent named `agent` was moved to another computer from this one (its record carries the `moved` mark).
fn moved_off(state: &AppState, agent: &str) -> bool {
    let Ok(uid) = crate::backend::agent_resolve::resolve_agent_named(&state.mstore, agent) else { return false };
    matches!(state.mstore.agent_handover_get(&uid), Ok(Some(mark)) if mark.state == crate::registry::Handover::MOVED)
}

/// The certificate's own checks, none of which need the network: it is a
/// chain-valid certificate by some install, for this agent and channel `lan`
/// and exactly the key shown, issued close to now and after the pin it would
/// replace. Whether the install is trusted is [`instance_trust`]'s.
pub(crate) fn check_cert(cert: &WanKeyRecord, agent: &str, observed_key: &[u8], pin_since: i64, now: i64) -> Result<(), &'static str> {
    let Some(certified) = cert.check_chain() else { return Err("the certificate does not verify") };
    if cert.agent_id != agent.to_lowercase() {
        return Err("the certificate names another agent");
    }
    if cert.channel != CERT_CHANNEL {
        return Err("the certificate is not for a LAN key");
    }
    if certified.as_slice() != observed_key {
        return Err("the certificate is for another key");
    }
    if (now - cert.issued_at).abs() > CERT_MAX_AGE_SECS {
        return Err("the certificate is not fresh");
    }
    if cert.issued_at <= pin_since {
        return Err("the certificate is older than the pin it would replace");
    }
    Ok(())
}

/// The refusal [`instance_trust`] gives for an install known to be revoked: the only one that says the install itself is no longer
/// trusted, as against a directory that could not be asked.
pub(crate) const REVOKED: &str = "the install is revoked";

/// Whether this machine trusts the install `instance_id`: pinned here for some
/// agent already, else live in the account's directory. An install this machine
/// knows to be revoked is trusted by neither way, and a pin does not outlive a
/// revocation the directory holds.
pub(crate) async fn instance_trust(state: &AppState, instance_id: &str) -> Result<Path, String> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    if let Some(wan) = &wan {
        let known = wan.known_instance_get(instance_id).map_err(|e| format!("the known installs could not be read: {e}"))?;
        if known.is_some_and(|k| k.revoked_at.is_some()) {
            return Err(REVOKED.to_string());
        }
    }
    let pinned = match &wan {
        Some(wan) => wan
            .agent_instance_pins_list()
            .map_err(|e| format!("the WAN pins could not be read: {e}"))?
            .iter()
            .any(|p| p.instance_id == instance_id),
        None => false,
    };
    within(DIRECTORY_WAIT, pinned, instance_id, ask_directory(state, wan.as_deref(), instance_id, pinned)).await
}

/// How long a check of a message from another machine waits on the account's directory: the sign-in token
/// (which can sit behind a refresh that hangs) and the lookups. The sender gives up on its forward after
/// 10 s, so a longer wait only ends in a lost message (task #2512).
const DIRECTORY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// `asking`, within `wait`. Past it the answer is exactly what it is when the directory cannot be asked at all (no
/// sign-in): a pinned install is trusted as pinned (`Path::PinnedInstance`), claiming nothing from a lookup that did
/// not happen, and an unpinned one is not trusted, with the reason. An install already known locally to be revoked
/// was refused before this was asked.
async fn within(wait: std::time::Duration, pinned: bool, instance_id: &str, asking: impl std::future::Future<Output = Result<Path, String>>) -> Result<Path, String> {
    match tokio::time::timeout(wait, asking).await {
        Ok(answer) => answer,
        Err(_) => {
            tracing::warn!(instance = %instance_id, pinned, wait_secs = wait.as_secs_f32(), "lan check: the account's directory did not answer in time; going on without it");
            if pinned {
                Ok(Path::PinnedInstance)
            } else {
                Err("the install is not pinned here and the account's directory did not answer in time".to_string())
            }
        }
    }
}

/// [`instance_trust`]'s asks of the account's directory: the token, the revocation of a pinned install, the
/// listing of an unpinned one.
async fn ask_directory(state: &AppState, wan: Option<&crate::backend::storage::wan_identity::WanIdentityStore>, instance_id: &str, pinned: bool) -> Result<Path, String> {
    use crate::muxbus::wan_verify::{instance_is_live_install, instance_is_revoked, Directory, GLOBAL_BUDGET};
    let token = match crate::broker::get_global() {
        Some(scheduler) => crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await,
        None => None,
    };
    let base_url = crate::muxbus::relay::rest_base_url();
    let dir = token.as_ref().map(|token| Directory { base_url: &base_url, http: &state.http_client, token, budget: &GLOBAL_BUDGET });
    if pinned {
        if let Some(dir) = &dir {
            if instance_is_revoked(dir, instance_id).await == Some(true) {
                if let Some(wan) = wan {
                    remember_revoked(wan, instance_id, agentmux_common::time::now_secs());
                }
                return Err(REVOKED.to_string());
            }
        }
        return Ok(Path::PinnedInstance);
    }
    let Some(dir) = dir else {
        return Err("the install is not pinned here and this machine is not signed in to ask the account's directory".to_string());
    };
    match instance_is_live_install(&dir, instance_id).await {
        Some(true) => Ok(Path::AccountDirectory),
        Some(false) => Err("the install is not pinned here and the account's directory does not list it as a live install".to_string()),
        None => Err("the install is not pinned here and the account's directory could not be read".to_string()),
    }
}

/// Keep a revocation learned from the directory, so it still stands when the directory cannot be
/// asked. The install may have no known-install row yet (a pin the user adopted never went through
/// WAN verification), and recording a check updates a row only, so make the row first.
fn remember_revoked(wan: &crate::backend::storage::wan_identity::WanIdentityStore, instance_id: &str, now: i64) {
    let _ = wan.known_instance_observe(instance_id, "?", now);
    let _ = wan.known_instance_record_revocation_check(instance_id, true, now);
}

static UNVOUCHED: LazyLock<Mutex<HashMap<(String, String), (i64, String)>>> = LazyLock::new(Default::default);

fn unvouched() -> std::sync::MutexGuard<'static, HashMap<(String, String), (i64, String)>> {
    UNVOUCHED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Move `agent`'s name pin to `observed_key` if `cert` vouches for it; for a name with no pin, make its
/// first pin the same way. The UID
/// pins beside the name pin go with the old key and are set again by the next
/// message that verifies under the new one (`lan_peer_pubkey_pin_replace`).
/// Returns what vouched, or why nothing did. `by` is who asked, for the audit
/// line: `"automatic"` for a message that arrived, an agent's id for the route.
///
/// `force` skips the wait after an unvouched answer (the agent route asks for it
/// on purpose).
pub(crate) async fn move_if_vouched(
    state: &AppState,
    agent: &str,
    observed_key: &[u8],
    cert: Option<&WanKeyRecord>,
    by: &str,
    force: bool,
) -> Result<Path, String> {
    let now = agentmux_common::time::now_secs();
    let observed_b64 = BASE64.encode(observed_key);
    // A key the name moved off is not taken back, whoever asks and whatever certificate comes with it.
    if let Some(why) = retired_reason(state, agent, observed_key) {
        return Err(why);
    }
    // Per certifying install too: one install's refusal says nothing of another's certificate for the same key.
    let marker = (agent.to_lowercase(), format!("{observed_b64}|{}", cert.map_or("", |c| c.instance_id.as_str())));
    // Asked a moment ago and not vouched: say the same reason again, without asking again.
    if !force {
        if let Some((_, why)) = unvouched().get(&marker).filter(|(at, _)| now - at < RECHECK_AFTER_SECS) {
            return Err(why.clone());
        }
    }
    let result = vouch(state, agent, observed_key, cert, now).await;
    match &result {
        Ok(_) => {
            unvouched().remove(&marker);
        }
        Err(why) => {
            // Only the last minute matters, so a peer that shows a new key every time cannot make this grow.
            let mut seen = unvouched();
            seen.retain(|_, (at, _)| now - *at < RECHECK_AFTER_SECS);
            if seen.len() < MAX_UNVOUCHED {
                seen.insert(marker, (now, why.clone()));
            }
        }
    }
    let (path, cert, pinned) = result?;
    let Some((old, old_since)) = pinned else {
        return pin_first(state, agent, &observed_b64, &cert, path, by);
    };
    // Kept from the later of now and the certificate's own time: with the host's clock ahead of
    // ours, an older certificate of the same host (still inside the freshness window) is then
    // older than this pin too, and cannot move it back.
    let since = agentmux_common::time::now_secs().max(cert.issued_at);
    let moved = state
        .mstore
        .lan_peer_pubkey_pin_move(agent, (&old, old_since), &observed_b64, since)
        .map_err(|e| format!("the pin could not be moved: {e}"))?;
    if !moved {
        // The pin changed while the install was being asked about (a newer move, or the user's own
        // change): never write over it from an older check. If it already holds this key, done.
        return match state.mstore.lan_peer_pubkey_pin_since(agent) {
            Ok(Some((k, _))) if k == observed_b64 => {
                super::lan_refusals::clear(agent);
                Ok(path)
            }
            _ => Err("the pin changed while the key was being checked; it was not moved".to_string()),
        };
    }
    super::lan_refusals::clear(agent);
    bind_to(state, agent, &observed_b64, &cert);
    retire(state, agent, &old, &cert.instance_id);
    let entry = json!({
        "action": "continuity",
        "kind": "lan",
        "agent": agent.to_lowercase(),
        "from": fingerprint(&old),
        "to": fingerprint(&observed_b64),
        "by": by,
        "vouched_by": { "instance": cert.instance_id, "host": cert.host_hint, "path": path.as_str(), "issued_at": cert.issued_at },
    });
    audit(&entry);
    tracing::warn!(agent_id = %agent, path = path.as_str(), instance = %cert.instance_id, by, "LAN key moved: the install that hosts the agent vouched for its new key");
    Ok(path)
}

/// First contact: pinned only now that a trusted install vouched, and bound to that install. `get_or_set`
/// keeps whichever key got there first, so a concurrent first contact cannot be overwritten from an older check.
fn pin_first(state: &AppState, agent: &str, observed_b64: &str, cert: &WanKeyRecord, path: Path, by: &str) -> Result<Path, String> {
    let since = agentmux_common::time::now_secs().max(cert.issued_at);
    let held = state.mstore.lan_peer_pubkey_pin_get_or_set_at(agent, observed_b64, since).map_err(|e| format!("the pin could not be set: {e}"))?;
    if held != observed_b64 {
        return Err("another key was pinned for the name while this one was being checked; it was not pinned".to_string());
    }
    super::lan_refusals::clear(agent);
    bind_to(state, agent, observed_b64, cert);
    audit(&json!({
        "action": "first-pin",
        "kind": "lan",
        "agent": agent.to_lowercase(),
        "to": fingerprint(observed_b64),
        "by": by,
        "vouched_by": { "instance": cert.instance_id, "host": cert.host_hint, "path": path.as_str(), "issued_at": cert.issued_at },
    }));
    Ok(path)
}

/// Record that the install behind `cert` vouched for the key `agent` is pinned to. Best effort: a pin left
/// unbound is bound by the next message that verifies under it ([`bind_after_verified`]) and moves by hand until then.
fn bind_to(state: &AppState, agent: &str, key_b64: &str, cert: &WanKeyRecord) {
    if !agent_says_hosted_by(state, agent, key_b64, cert) {
        return;
    }
    let install = PinInstall { instance_id: cert.instance_id.clone(), host_hint: cert.host_hint.clone() };
    if let Err(e) = state.mstore.lan_pin_bind(agent, key_b64, &install, agentmux_common::time::now_secs()) {
        tracing::warn!(agent_id = %agent, error = %e, "LAN pin could not be bound to its install");
    }
}

/// Whether the agent itself, under the key `key_b64`, says the install behind `cert` hosts it: the statement
/// the host adds to its lookup answer. A certificate alone proves only that some trusted install wrapped the
/// key in one, which any of the account's installs can do for a public key it merely saw.
fn agent_says_hosted_by(state: &AppState, agent: &str, key_b64: &str, cert: &WanKeyRecord) -> bool {
    let (Some(sig), Ok(key)) = (state.lan_discovery.cached_lan_install_sig(agent), BASE64.decode(key_b64)) else { return false };
    let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else { return false };
    agentmux_common::lan_install_binding::verify_lan_install_binding(&key, agent, &cert.instance_id, cert.issued_at, &sig)
}

/// Remember that `agent` moved off `old_b64`, so a message signed with it later is refused as retired.
pub(crate) fn retire(state: &AppState, agent: &str, old_b64: &str, by: &str) {
    if let Err(e) = state.mstore.lan_retired_put(agent, &fingerprint(old_b64), agentmux_common::time::now_secs(), by) {
        tracing::warn!(agent_id = %agent, error = %e, "LAN retired key could not be recorded");
    }
}

/// Why `observed_key` is refused when `agent` once moved off it, in a sentence; `None` if it never did.
pub(crate) fn retired_reason(state: &AppState, agent: &str, observed_key: &[u8]) -> Option<String> {
    let retired = state.mstore.lan_retired_get(agent, &fingerprint(&BASE64.encode(observed_key))).ok()??;
    let day = chrono::DateTime::from_timestamp(retired.retired_at, 0).unwrap_or_default().format("%Y-%m-%d");
    Some(format!("this key was retired on {day} by {}: the name moved to another key, and a retired key is not taken back", retired.retired_by))
}

/// A message just verified under `agent`'s pinned key (`key`). If the pin is bound to no install yet, bind it
/// to the install behind the certificate the peer shows for exactly that key, when this machine trusts that
/// install. Binding on a verified message keeps it as strong as the pin: a certificate alone proves nothing,
/// since anyone can wrap a public key in a certificate of an install of their own.
pub(crate) async fn bind_after_verified(state: &AppState, agent: &str, key: &[u8]) {
    let key_b64 = BASE64.encode(key);
    if !matches!(state.mstore.lan_peer_pubkey_pin_since(agent), Ok(Some((k, _))) if k == key_b64) {
        return;
    }
    if !matches!(state.mstore.lan_pin_installed(agent), Ok(None)) {
        return;
    }
    let Some(cert) = state.lan_discovery.cached_lan_cert(agent) else { return };
    if !agent_says_hosted_by(state, agent, &key_b64, &cert) {
        return;
    }
    let now = agentmux_common::time::now_secs();
    // Not asked again for a minute after an install that is not trusted, as for an unvouched key.
    let marker = (agent.to_lowercase(), format!("bind:{}", cert.instance_id));
    if unvouched().get(&marker).is_some_and(|(at, _)| now - at < RECHECK_AFTER_SECS) {
        return;
    }
    if check_cert(&cert, agent, key, 0, now).is_ok() && instance_trust(state, &cert.instance_id).await.is_ok() {
        bind_to(state, agent, &key_b64, &cert);
        return;
    }
    let mut seen = unvouched();
    seen.retain(|_, (at, _)| now - *at < RECHECK_AFTER_SECS);
    if seen.len() < MAX_UNVOUCHED {
        seen.insert(marker, (now, String::new()));
    }
}

async fn vouch(
    state: &AppState,
    agent: &str,
    observed_key: &[u8],
    cert: Option<&WanKeyRecord>,
    now: i64,
) -> Result<(Path, WanKeyRecord, Option<(String, i64)>), String> {
    let cert = cert.ok_or("the peer sent no certificate for the key")?;
    // `None`: the name has no pin yet, and this certificate is what would make its first one.
    let pinned = state.mstore.lan_peer_pubkey_pin_since(agent).map_err(|e| format!("the pin could not be read: {e}"))?;
    check_cert(cert, agent, observed_key, pinned.as_ref().map_or(0, |p| p.1), now).map_err(str::to_string)?;
    let path = instance_trust(state, &cert.instance_id).await?;
    if pinned.is_some() {
        bound_install_allows(state, agent, &cert.instance_id, &BASE64.encode(observed_key)).await?;
    }
    // The pin this check was made against: the move is conditional on it still being the pin.
    Ok((path, cert.clone(), pinned))
}

/// A pin moves only on the say of the install that vouched for it, or one that install handed over to (it
/// signed a revocation naming the new one as its successor). A pin bound to no install yet does not move on
/// its own: it binds on the next verified message, and until then a person accepts the key.
async fn bound_install_allows(state: &AppState, agent: &str, certifying: &str, observed_b64: &str) -> Result<(), String> {
    let bound = state.mstore.lan_pin_installed(agent).map_err(|e| format!("the pin's install could not be read: {e}"))?;
    let Some(bound) = bound else {
        return Err("the pin is not bound to an install yet: it binds when the agent next sends a message that verifies under it, and until then the new key is accepted by hand".to_string());
    };
    // Or the bound install said, in a statement of its own about this name, that the name moved to exactly this install and key.
    if bound.instance_id == certifying
        || super::lan_handover::allows(state, agent, &bound.instance_id, certifying, observed_b64, agentmux_common::time::now_secs()).await
        || handed_over(state, &bound.instance_id, certifying).await
    {
        return Ok(());
    }
    Err(format!(
        "the pin was vouched for by the install on {} and only that install, or one it handed over to, can move it: a certificate from another install does not",
        if bound.host_hint.is_empty() { "another host" } else { bound.host_hint.as_str() }
    ))
}

/// Whether the account's directory holds a revocation `from` signed that names `to` as its successor.
async fn handed_over(state: &AppState, from: &str, to: &str) -> bool {
    tokio::time::timeout(DIRECTORY_WAIT, handed_over_asking(state, from, to)).await.unwrap_or(false)
}

async fn handed_over_asking(state: &AppState, from: &str, to: &str) -> bool {
    use crate::muxbus::wan_verify::{instance_handed_over_to, Directory, GLOBAL_BUDGET};
    let token = match crate::broker::get_global() {
        Some(scheduler) => crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await,
        None => None,
    };
    let base_url = crate::muxbus::relay::rest_base_url();
    let Some(token) = token.as_ref() else { return false };
    let dir = Directory { base_url: &base_url, http: &state.http_client, token, budget: &GLOBAL_BUDGET };
    instance_handed_over_to(&dir, from).await.is_some_and(|successor| successor == to)
}

/// A short fingerprint of a base64 key: enough to tell two keys apart on a
/// screen, never the key. (Not a prefix of the key: it is a hash of it.)
pub(crate) fn fingerprint(key_b64: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(key_b64.as_bytes())[..5])
}

/// One line to `logs/pin-changes.log`, best effort. Fingerprints and labels
/// only: never a key.
pub(crate) fn audit(entry: &serde_json::Value) {
    tracing::warn!(change = %entry, "pin changed");
    // Tests keep the entries they cause instead of writing the real log.
    #[cfg(test)]
    AUDITED.lock().unwrap_or_else(|e| e.into_inner()).push(entry.clone());
    #[cfg(not(test))]
    if let Ok(root) = agentmux_common::data_paths::agentmux_root() {
        write_audit(&root.join("logs"), entry);
    }
}

/// Append one line for `entry` to `pin-changes.log` in `dir`.
pub(crate) fn write_audit(dir: &std::path::Path, entry: &serde_json::Value) {
    let line = json!({ "at": agentmux_common::time::now_secs(), "change": entry });
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("pin-changes.log")) {
        use std::io::Write;
        let _ = f.write_all(format!("{line}
").as_bytes());
    }
}

#[cfg(test)]
pub(crate) static AUDITED: LazyLock<Mutex<Vec<serde_json::Value>>> = LazyLock::new(Default::default);

#[cfg(test)]
mod tests;
