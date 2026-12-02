// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A name that moved to another computer, as a computer that pinned it learns of it (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER
//! section 6.5). The source install tells its peers with a signed statement (`agent_move::handover`); a peer that holds the
//! name keeps what it accepted here, and the pin rule (`lan_continuity`) lets the **destination install** vouch for the new
//! key when it shows up, as the install the pin was bound to would have.
//!
//! What is accepted is narrow: from the install the name's pin is bound to, naming the key the pin holds now, newer than the
//! pin, unexpired, and from an install this computer still trusts. It moves nothing by itself: the new key is pinned only
//! when it is shown with the destination's own certificate, through the same checks as any move of a pin. It is kept in
//! memory: a computer that restarts before the new key appears falls back to accepting the key by hand.
//!
//! What was true when it was taken is checked again when it is used ([`allows`]): the pin must still hold the key the statement was
//! about and still be older than it (the person may have accepted another key since), and the source install must still be
//! trusted (it may have been revoked since). A statement that fails either is of no use and is dropped.

use std::sync::{Mutex, MutexGuard};

use agentmux_common::jekt_sign::decode_public_key_b64;

use super::lan_continuity::{fingerprint, instance_trust};
use super::AppState;
use crate::backend::agent_move::handover::HandoverCertificate;

/// Statements kept at once: a flood from a paired computer cannot make this grow.
const MAX_KEPT: usize = 256;

struct Accepted {
    name: String,
    new_key: String,
    source_install: String,
    dest_install: String,
    expires_at: i64,
    /// The fingerprint of the key the name's pin held when the statement was taken, and when the statement was issued: the pin
    /// must still be that key, and still older than the statement, for the statement to move it.
    old_fp: String,
    issued_at: i64,
}

fn kept() -> MutexGuard<'static, Vec<Accepted>> {
    static KEPT: Mutex<Vec<Accepted>> = Mutex::new(Vec::new());
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the statement `cert`, sent by an agent of `from_install` and already verified under that install's key. Why not, in
/// a sentence, when it is not taken.
pub(crate) async fn accept(state: &AppState, from_install: &str, cert: &HandoverCertificate, now: i64) -> Result<(), String> {
    if cert.source_install != from_install || cert.dest_install == cert.source_install {
        return Err("the statement is not from the install that sent it, or names no other install".to_string());
    }
    if decode_public_key_b64(&cert.new_key).is_none() {
        return Err("the new key is not a key".to_string());
    }
    let (pinned, since) = state
        .mstore
        .lan_peer_pubkey_pin_since(&cert.name)
        .map_err(|e| format!("the pin could not be read: {e}"))?
        .ok_or("this computer holds no pin for that name")?;
    let bound = state.mstore.lan_pin_installed(&cert.name).map_err(|e| format!("the pin's install could not be read: {e}"))?;
    if !bound.is_some_and(|b| b.instance_id == cert.source_install) {
        return Err("the name is not pinned under the install that sent this: only that install may say it moved".to_string());
    }
    if fingerprint(&pinned) != cert.old_fp {
        return Err("the statement is not about the key this computer holds for the name".to_string());
    }
    if cert.issued_at <= since {
        return Err("the statement is older than the pin".to_string());
    }
    // An install that was revoked cannot hand a name on.
    instance_trust(state, &cert.source_install).await.map_err(|e| format!("the install is not trusted: {e}"))?;
    let mut all = kept();
    all.retain(|a| a.expires_at > now);
    all.retain(|a| !(a.name == cert.name && a.source_install == cert.source_install));
    if all.len() >= MAX_KEPT {
        return Err("too many statements are waiting".to_string());
    }
    all.push(Accepted {
        name: cert.name.clone(),
        new_key: cert.new_key.clone(),
        source_install: cert.source_install.clone(),
        dest_install: cert.dest_install.clone(),
        expires_at: cert.expires_at,
        old_fp: cert.old_fp.clone(),
        issued_at: cert.issued_at,
    });
    Ok(())
}

/// Whether a statement kept here still holds for the pin as it is now: it is about the key the pin holds and was issued after the pin.
fn about_the_pin(a: &Accepted, pinned: &(String, i64)) -> bool {
    fingerprint(&pinned.0) == a.old_fp && a.issued_at > pinned.1
}

/// Whether the install `certifying` may vouch for `observed_key` as `agent`'s key: the install the pin is bound to (`bound`)
/// said, in a statement taken here, that the name went to exactly that install and exactly that key, and that still holds: the
/// pin is the key it was about and older than it, and `bound` is still an install this computer trusts.
pub(crate) async fn allows(state: &AppState, agent: &str, bound: &str, certifying: &str, observed_key: &str, now: i64) -> bool {
    let Ok(Some(pinned)) = state.mstore.lan_peer_pubkey_pin_since(agent) else { return false };
    let found = {
        let all = kept();
        all.iter()
            .any(|a| a.name == agent.to_lowercase() && a.source_install == bound && a.dest_install == certifying && a.new_key == observed_key && a.expires_at > now && about_the_pin(a, &pinned))
    };
    if !found {
        return false;
    }
    match instance_trust(state, bound).await {
        Ok(_) => {}
        Err(why) if why == super::lan_continuity::REVOKED => {
            // A source that is revoked says nothing any more: what it said is dropped, not kept for the rest of its days.
            kept().retain(|a| a.source_install != bound);
            return false;
        }
        // The directory could not be asked, or this machine is signed out: nothing is known against the source, so what it said
        // is kept for when the answer comes, and is not used meanwhile.
        Err(_) => return false,
    }
    true
}

#[cfg(test)]
pub(crate) fn forget_all_for_tests() {
    kept().clear();
}
