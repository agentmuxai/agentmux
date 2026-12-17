// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which install sent a request on a LAN route (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 5.1), in the order of the
//! spec: the install envelope, then the install behind the agent key that signed the jekt (its certificate and
//! `lan_install_sig`, or the install its pin is bound to), and otherwise unproven.
//!
//! An agent's name alone never says which install it came from: only a jekt whose signature verified is attributed
//! by the agent that signed it, and an unsigned or unverified one only by its envelope.

use axum::http::HeaderMap;

use crate::backend::lan::envelope;
use crate::backend::reactive::types::LanOrigin;
use crate::server::AppState;

/// This install's own id, made when this machine first needs it (an install key is created when it is absent, signed in
/// or not). `None` only when there is no identity store at all.
pub(crate) fn own_install_id(state: &AppState) -> Option<String> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok().map(|i| i.instance_id)
}

/// What a request's envelope came to. `body` is the request body when it was read (a streamed one is not).
pub(crate) fn from_headers(state: &AppState, method: &str, path_and_query: &str, headers: &HeaderMap, body: Option<&[u8]>) -> LanOrigin {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    if header(envelope::KEY_HEADER).is_none() {
        return LanOrigin::NoEnvelope;
    }
    let Some(me) = own_install_id(state) else { return LanOrigin::NoEnvelope };
    match envelope::verify(header, method, path_and_query, body, &me, agentmux_common::time::now_secs()) {
        Ok(verified) => LanOrigin::Install(verified.install_id),
        Err(why) => {
            tracing::warn!(reason = why.reason(), "LAN request carried an install envelope that did not hold");
            LanOrigin::Refused(why.reason())
        }
    }
}

/// How long the account's directory must have listed an install live before a quote from it is taken as my person's words with no stored
/// pairing to say so. A pairing is a person's own act; a listing is only the account's word, and a sign-in that is not the person's can
/// register an install, so a new one gets `unattested` until it has stood on the account this long.
pub(crate) const ACCOUNT_QUOTE_AFTER_SECS: i64 = 7 * 24 * 3600;

/// [`install_key`] for an install the signed-in account lists live: only once the directory has listed it for [`ACCOUNT_QUOTE_AFTER_SECS`].
pub(crate) fn account_install_key(state: &AppState, headers: &HeaderMap, install_id: &str, now: i64) -> Option<[u8; 32]> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    let first = wan.lan_live_first_at(install_id).ok().flatten()?;
    (now - first >= ACCOUNT_QUOTE_AFTER_SECS).then(|| install_key(headers, install_id)).flatten()
}

/// The key an envelope that held came with, for the install `install_id` it proved: `None` unless the key's own id is that install.
pub(crate) fn install_key(headers: &HeaderMap, install_id: &str) -> Option<[u8; 32]> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    let key: [u8; 32] = BASE64.decode(headers.get(envelope::KEY_HEADER)?.to_str().ok()?).ok()?.try_into().ok()?;
    (agentmux_common::jekt_sign::wan_instance_id(&key) == install_id).then_some(key)
}

/// The install behind another person's agent `claimed`, when the install that sent the request shared it with this machine: the key a person's
/// jekt was checked against is the one that install gave over the pairing, so the install is the one that sent it.
pub(crate) fn person_signer(state: &AppState, envelope_install: Option<&str>, claimed: &str) -> Option<String> {
    let id = envelope_install?;
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    wan.lan_person_agent_key(id, claimed).ok().flatten().map(|_| id.to_string())
}

/// The install behind the agent `claimed`, for a jekt whose signature verified under the key `claimed` is pinned to: the
/// install the pin is bound to, else the install whose certificate for exactly that key the agent itself confirms
/// (`lan_install_sig`). `None` when nothing proves one.
pub(crate) fn install_of_verified_agent(state: &AppState, claimed: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    let (pinned_key, _) = state.mstore.lan_peer_pubkey_pin_since(claimed).ok().flatten()?;
    if let Ok(Some(bound)) = state.mstore.lan_pin_installed(claimed) {
        return Some(bound.instance_id);
    }
    let cert = state.lan_discovery.cached_lan_cert(claimed)?;
    let key = BASE64.decode(&pinned_key).ok()?;
    let fresh = crate::server::reactive::lan_continuity::check_cert(&cert, claimed, &key, 0, agentmux_common::time::now_secs()).is_ok();
    (fresh && crate::server::reactive::lan_continuity::agent_says_hosted_by(state, claimed, &pinned_key, &cert)).then_some(cert.instance_id)
}
