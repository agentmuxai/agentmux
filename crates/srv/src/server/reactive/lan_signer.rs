// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The key a LAN peer's agent signs with, as this machine trusts it: asked of the
//! peers, pinned only when a trusted install vouches for it, and moved only the same
//! way (`lan_continuity`). Shared by the LAN jekt check (`verify_lan_signature`) and
//! the remote-operation check (`remote_ops::receive`), so the two can't judge a
//! sender's key differently.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::lan_continuity;
use super::AppState;
use crate::backend::lan::discovery::LanPubkeyLookup;

/// What became of looking up `claimed`'s signing key.
pub(crate) enum SignerKey {
    /// The key the peers show and this machine's pin accepts.
    Pinned(Vec<u8>),
    /// No peer has a key on file for that name: nothing to check against.
    Unknown,
    /// First contact: the name has no pin and no trusted install vouched for the key it shows. Nothing is
    /// pinned and the message is not proven; the person accepts the key once on the pin screen.
    Unproven,
    /// A key can't be had or can't be trusted (renamed, rate-limited, pin
    /// unreadable, or a different key nobody vouched for): counts as a failure.
    Refused,
}

/// [`resolve`] for a request that came from `origin`. A request from another person's paired install is checked only against the keys that
/// install shared with this machine over the pairing (`lan_person_agents`): never asked of the peers, never pinned with, or moving, a pin of my own
/// fleet, so another person's agent that is named like one of mine is never taken for it.
pub(crate) async fn resolve_for(state: &AppState, claimed: &str, origin: &crate::backend::reactive::types::LanOrigin) -> SignerKey {
    if let crate::backend::reactive::types::LanOrigin::Install(id) = origin {
        if let Some(key) = person_key(state, id, claimed) {
            return key;
        }
        return resolve_from(state, claimed, Some(id)).await;
    }
    resolve(state, claimed).await
}

/// `Some` when `install_id` is another person's paired install: the key it shared for `claimed`, or `Unknown` when it shared none.
fn person_key(state: &AppState, install_id: &str, claimed: &str) -> Option<SignerKey> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    let pairing = wan.lan_pairing_get(install_id).ok().flatten().filter(|p| p.relation == crate::backend::storage::wan_identity::pairings::Relation::Other)?;
    Some(match wan.lan_person_agent_key(&pairing.install_id, claimed) {
        Ok(Some(key)) => BASE64.decode(key).ok().filter(|k| k.len() == 32).map_or(SignerKey::Refused, SignerKey::Pinned),
        Ok(None) => SignerKey::Unknown,
        Err(_) => SignerKey::Refused,
    })
}

/// Ask the LAN peers for `claimed`'s key and check it against this machine's pin.
pub(crate) async fn resolve(state: &AppState, claimed: &str) -> SignerKey {
    resolve_from(state, claimed, None).await
}

/// [`resolve`] for a request whose envelope proved `install`: that machine is asked first, and among several answers the pinned
/// key is preferred, so another of my machines with an agent of the same name is not asked for this one's.
async fn resolve_from(state: &AppState, claimed: &str, install: Option<&str>) -> SignerKey {
    // Only a preference: the pin itself is read and judged below.
    let pinned = state.mstore.lan_peer_pubkey_pin_since(claimed).ok().flatten().and_then(|(key, _)| BASE64.decode(key).ok());
    let observed_key = match state.lan_discovery.find_agent_lan_pubkey_for(claimed, install, pinned.as_deref(), &state.local_http_client).await {
        LanPubkeyLookup::Found(key) => key,
        // Genuinely unknown sender: nothing to check against, not a red flag on its own.
        LanPubkeyLookup::NotFound => return SignerKey::Unknown,
        LanPubkeyLookup::Renamed(current) => {
            tracing::warn!(agent_id = %claimed, current = %current, "LAN jekt signed as a name its agent was renamed from, which never signs: counted as failed");
            return SignerKey::Refused;
        }
        // The lookup was skipped (rate-limited), not genuinely absent: a signature WAS
        // presented, so "we didn't check" must not collapse into "nothing to check", or an
        // attacker could exhaust the limiter to slip a forged identity through unverified.
        LanPubkeyLookup::RateLimited => {
            tracing::warn!(agent_id = %claimed, "LAN pubkey lookup was rate-limited while verifying a signature: treating as failed rather than passing it through");
            return SignerKey::Refused;
        }
    };
    // mDNS discovery is unauthenticated and a lookup answer is not signed, so an answer alone proves nothing.
    // A name is pinned only when a trusted install vouches for its key (a certificate); a LATER, DIFFERENT
    // key is a red flag that moves the pin only when the pin's own install vouches for it, never silently.
    let observed_key_b64 = BASE64.encode(&observed_key);
    let Ok(pin) = state.mstore.lan_peer_pubkey_pin_since(claimed) else {
        tracing::warn!(agent_id = %claimed, "LAN pubkey pin store unreadable: signature counted as failed");
        return SignerKey::Refused; // fail closed
    };
    match pin {
        Some((pinned_key_b64, _)) => {
            // TRUST-16: On the local network, a message signed with another key than the pinned one fails, unless the pin's own install, or its successor, vouches for the new key.
            if pinned_key_b64 != observed_key_b64 {
                if !lan_continuity::on_mismatch(state, claimed, &observed_key).await {
                    return SignerKey::Refused;
                }
            } else {
                // The pinned key is the one this name shows: a change asked for at the same time is two installs speaking for it.
                crate::backend::pin_seen::note("lan", claimed, "");
            }
        }
        None if !lan_continuity::on_first_contact(state, claimed, &observed_key).await => return SignerKey::Unproven,
        None => {}
    }
    SignerKey::Pinned(observed_key)
}
