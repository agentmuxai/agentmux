// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Turning LAN on for a Vault (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md, 2.2): the person's act, made from the
//! Vault pane's switch, never an agent's. This machine founds the Vault's collection and its first key in the identity store,
//! where the Vault lives, and wakes the loop, which offers the Vault to the person's other machines that are proven to be
//! theirs. Nothing is sent from here.

use super::sync_ops::with_ctx;
use super::AppState;
use crate::backend::storage::wan_identity;
use crate::backend::vault::sharing;

/// Turns LAN on for the Vault `vault_id` (Personal too: its collection gets an id of its own). Refuses a Vault that is not here
/// or is already shared, and an install that does not hold the computer's sync lock, with a reason the person can read.
#[allow(dead_code)]
pub(crate) async fn turn_on_lan(state: &AppState, vault_id: &str) -> Result<(), String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let (store, vault_id) = (state.identity_store.clone(), vault_id.to_string());
    let here = crate::backend::reactive::registry::local_host_label();
    tokio::task::spawn_blocking(move || {
        with_ctx(&store, &wan, false, |ctx| sharing::turn_on_lan(ctx, &vault_id, &here)).map_err(|e| e.message)?.map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("turning LAN on did not finish: {e}"))??;
    // The person's other machines are told there is a Vault to offer, so they look now and not in a few minutes.
    super::sync_loop::wake();
    super::sync_loop::knock_peers(state).await;
    Ok(())
}
