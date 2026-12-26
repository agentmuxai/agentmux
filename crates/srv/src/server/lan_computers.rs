// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one of my other computers may do here now
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` sections 5 and 6): its list, as the person
//! ticked it, cut to nothing while every computer is blocked or while the install is not one of mine.
//!
//! The list is stored in `wan.db` (`storage::wan_identity::computers`); which install is one of mine is the LAN gate's
//! rule (`server::lan_gate::classify`).

use std::sync::Arc;

use crate::backend::storage::wan_identity::computers::ComputerGrant;
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::classify;
use crate::server::AppState;

/// The setting that refuses every computer, whatever its list says. Off by default; only the person changes it.
pub(crate) const SETTING_BLOCK_COMPUTERS: &str = "viewer:blockcomputers";

pub(crate) fn blocked(state: &AppState) -> bool {
    state.config_watcher.get_settings().extra.get(SETTING_BLOCK_COMPUTERS).and_then(|v| v.as_bool()).unwrap_or(false)
}

pub(crate) fn identity(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

/// Whether `install_id` is one of my own computers now, from what is already known: not revoked, and either the
/// account's directory listed it within the last ten minutes or it is paired here as my own.
fn is_mine(wan: &WanIdentityStore, install_id: &str, now: i64) -> bool {
    match wan.known_instance_get(install_id) {
        Ok(Some(k)) if k.revoked_at.is_some() => return false,
        Err(_) => return false,
        _ => {}
    }
    classify::listed_within_answer_ttl(install_id, now)
        || matches!(wan.lan_pairing_get(install_id), Ok(Some(p)) if p.relation == Relation::Own)
}

/// Whether `install_id` is one of my own computers now, from what is already known.
pub(crate) fn is_mine_now(state: &AppState, install_id: &str) -> bool {
    identity(state).is_some_and(|wan| is_mine(&wan, install_id, agentmux_common::time::now_secs()))
}

/// What `install_id` may do now, from what is already known: for a check that cannot wait (a feed's next event).
/// Nothing is ticked in the answer when the computer may do nothing.
pub(crate) fn allowed_now(state: &AppState, install_id: &str) -> ComputerGrant {
    let nothing = ComputerGrant { install_id: install_id.to_string(), ..Default::default() };
    if blocked(state) {
        return nothing;
    }
    let Some(wan) = identity(state) else { return nothing };
    if !is_mine(&wan, install_id, agentmux_common::time::now_secs()) {
        return nothing;
    }
    wan.lan_grant_get(install_id).unwrap_or(nothing)
}

/// [`allowed_now`], after asking the gate what the install is (the account's directory, when its answer is stale).
pub(crate) async fn allowed(state: &AppState, install_id: &str) -> ComputerGrant {
    refresh(state, install_id).await;
    allowed_now(state, install_id)
}

/// Bring what is known of `install_id` up to date. The gate keeps the directory's answer for ten minutes, so this
/// asks no more often than that.
pub(crate) async fn refresh(state: &AppState, install_id: &str) {
    let _ = classify::classify(state, install_id).await;
}
