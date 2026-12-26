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
use crate::backend::user_sync::ops;
use crate::backend::user_sync::within::Identity;
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::{seal, sharing, sharing_rejoin, sharing_remove, sharing_review, sharing_stop, sync_pass};
use crate::backend::vault::sharing_question;

/// Turns LAN on for the Vault `vault_id` (Personal too: its collection gets an id of its own). Refuses a Vault that is not here
/// or is already shared, and an install that does not hold the computer's sync lock, with a reason the person can read. Runs on a
/// blocking thread, as a host op does.
pub(crate) fn turn_on_lan(state: &AppState, vault_id: &str) -> Result<(), String> {
    // Nothing is made for a Vault (no collection, no key) while Vault sync is off.
    if !super::sync_ops::vault_sync_on(state) {
        return Err("sharing Vaults on your network is not turned on here (network:vault_sync in the settings)".to_string());
    }
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let here = crate::backend::reactive::registry::local_host_label();
    with_ctx(&state.identity_store, &wan, false, |ctx| sharing::turn_on_lan(ctx, vault_id, &here)).map_err(|e| e.message)?.map_err(|e| e.to_string())?;
    // The person's other machines are told there is a Vault to offer, so they look now and not in a few minutes.
    super::sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { super::sync_loop::knock_peers(&told).await });
    Ok(())
}

/// The person allows a machine that asked to join the shared Vault `vault_id`: the join is signed by this machine and the machine is
/// given the keys when it asks again (the Approve path of the sync layer). Runs on a blocking thread, as a host op does.
pub(crate) fn allow_join(state: &AppState, vault_id: &str, machine: &str) -> Result<(), String> {
    if !super::sync_ops::vault_sync_on(state) {
        return Err("sharing Vaults on your network is not turned on here (network:vault_sync in the settings)".to_string());
    }
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    with_ctx(&state.identity_store, &wan, false, |ctx| -> Result<(), String> {
        let shared = sharing::get(ctx.conn, vault_id).map_err(|e| e.to_string())?.ok_or_else(|| "this Vault is not shared".to_string())?;
        ops::approve(ctx, &shared.collection, machine).map(|_| ()).map_err(|e| match e {
            ops::OpError::Bad => "that machine is no longer asking to join".to_string(),
            ops::OpError::Locked => "the Vault is locked: try again once it is open".to_string(),
            other => format!("not allowed ({})", other.code()),
        })
    })
    .map_err(|e| e.message)??;
    // The machine asks again at its next look; it is told to look now.
    super::sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { super::sync_loop::knock_peers(&told).await });
    Ok(())
}

/// Stops this machine taking part in the shared Vault `vault_id` (`sharing_stop`): a Vault that arrived loses its copy here, one made
/// here stays. Runs on a blocking thread, as a host op does.
pub(crate) fn stop_syncing(state: &AppState, vault_id: &str) -> Result<sharing_stop::Stopped, String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let key = seal::cached();
    let profiles = person_profiles();
    // Asked here and again whatever the question before the person's yes heard: the maker can change between them.
    let maker_shares = maker_still_shares(state, &id, vault_id);
    sharing_stop::stop(&state.identity_store, &id, key.as_ref(), &Known(&profiles), vault_id, agentmux_common::time::now_ms(), maker_shares).map_err(|e| e.to_string())
}

/// How many entries the shared Vault `vault_id` has and how many would stay here if this machine stopped now (`sharing_stop`):
/// what its question says. Nothing is changed.
pub(crate) fn stop_preview(state: &AppState, vault_id: &str) -> Result<(usize, usize), String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let key = seal::cached().ok_or_else(|| "the Vault is locked on this machine: open it first".to_string())?;
    let profiles = person_profiles();
    let maker_shares = maker_still_shares(state, &id, vault_id);
    sharing_stop::preview(&state.identity_store, &id, &key, &Known(&profiles), vault_id, agentmux_common::time::now_ms(), maker_shares).map_err(|e| e.to_string())
}

/// Whether the machine that made the shared Vault `vault_id` says now that it still shares it with this one. Asked over
/// the network before the store is held for the stop.
fn maker_still_shares(state: &AppState, me: &Identity, vault_id: &str) -> bool {
    sharing_stop::maker_to_ask(&state.identity_store, me, vault_id, agentmux_common::time::now_ms())
        .is_some_and(|(collection, maker)| super::sync_loop::still_names(state, &maker, &collection))
}

/// This machine's browser profiles, which a sign-in's entry names by name.
pub(super) fn person_profiles() -> Vec<crate::backend::browser_profiles_store::BrowserProfile> {
    crate::backend::browser_profiles_store::profiles_file_path().and_then(|p| crate::backend::browser_profiles_store::read_profiles(&p).ok()).unwrap_or_default()
}

/// Removes the machine `machine` from the shared Vault `vault_id` (`sharing_remove`): a new key epoch that the machine is never given, and the
/// list of what it could read. Not tied to the setting: it is the person's way to cut a machine off, and nothing is sent from here. The loop is woken, and
/// the person's other machines are told, so they take the removal and the new key now. Runs on a blocking thread, as a host op does.
pub(crate) fn remove_machine(state: &AppState, vault_id: &str, machine: &str) -> Result<sharing_remove::Removed, String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let key = seal::cached().ok_or_else(|| "the Vault is locked on this machine: open it first".to_string())?;
    let removed = sharing_remove::remove_machine(&state.identity_store, &id, &key, vault_id, machine, agentmux_common::time::now_ms()).map_err(|e| e.to_string())?;
    super::sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { super::sync_loop::knock_peers(&told).await });
    Ok(removed)
}

/// The person's answer to which computers leave the shared Vault `vault_id` (`sharing_question`). The loop is woken and the other
/// machines are told. Runs on a blocking thread, as a host op does.
pub(crate) fn answer_question(state: &AppState, vault_id: &str, asked: &[String], out: &[String]) -> Result<(), String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let key = seal::cached().ok_or_else(|| "the Vault is locked on this machine: open it first".to_string())?;
    sharing_question::answer(&state.identity_store, &id, &key, vault_id, asked, out, agentmux_common::time::now_ms()).map_err(|e| e.to_string())?;
    super::sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { super::sync_loop::knock_peers(&told).await });
    Ok(())
}

/// Keeps the machine `machine` in the shared Vault `vault_id` when removing it did not go through and nobody can sign that
/// removal again (`sharing_remove::keep_machine`): the person's own yes. The loop is woken and the other machines are told,
/// so what was held back goes out. Runs on a blocking thread, as a host op does.
pub(crate) fn keep_machine(state: &AppState, vault_id: &str, machine: &str) -> Result<String, String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let key = seal::cached().ok_or_else(|| "the Vault is locked on this machine: open it first".to_string())?;
    let name = sharing_remove::keep_machine(&state.identity_store, &id, &key, vault_id, machine, agentmux_common::time::now_ms()).map_err(|e| e.to_string())?;
    super::sync_loop::wake();
    let told = state.clone();
    tokio::spawn(async move { super::sync_loop::knock_peers(&told).await });
    Ok(name)
}

/// The person asks to join the shared Vault `vault_id` again, after this machine was removed from it (`sharing_rejoin`): nothing is sent from
/// here. The loop asks the machines in the Vault until one lets this machine in, which a person on it does. Runs on a blocking thread, as a host op does.
pub(crate) fn ask_rejoin(state: &AppState, vault_id: &str) -> Result<(), String> {
    if !super::sync_ops::vault_sync_on(state) {
        return Err("sharing Vaults on your network is not turned on here (network:vault_sync in the settings)".to_string());
    }
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    sharing_rejoin::ask(&state.identity_store, &id, vault_id, agentmux_common::time::now_ms()).map_err(|e| e.to_string())?;
    super::sync_loop::wake();
    Ok(())
}

/// The person's answer for an entry only this machine still has (`sharing_review`): kept, the others get it again; deleted, it goes
/// here. Nothing is sent from here: the loop is woken. Runs on a blocking thread, as a host op does.
pub(crate) fn answer_only_here(state: &AppState, vault_id: &str, entry_id: &str, keep: bool) -> Result<(), String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global).ok_or_else(|| "this install has no identity yet".to_string())?;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
    let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
    let now = agentmux_common::time::now_ms();
    if keep {
        let key = seal::cached().ok_or_else(|| "the Vault is locked on this machine: open it first".to_string())?;
        sharing_review::keep(&state.identity_store, &id, &key, vault_id, entry_id, now).map_err(|e| e.to_string())?;
    } else {
        sharing_review::delete(&state.identity_store, &id, vault_id, entry_id, now).map_err(|e| e.to_string())?;
    }
    super::sync_loop::wake();
    Ok(())
}

/// This machine's install id, when it has one (a pane's list does not make one).
pub(crate) fn own_machine(state: &AppState) -> Option<String> {
    let wan = state.mstore.wan_identity().or_else(wan_identity::global)?;
    wan.instance_get().ok().flatten().map(|i| i.instance_id)
}

/// One pass of the Vault's side of sync (`sync_pass`): what changed in the shared Vaults goes into the log, and what the rounds
/// brought into it goes into the Vaults. It answers whether it changed anything (the loop looks at its peers again when it
/// did) and whether it put a record off (the loop runs every round again before that record is taken). It does
/// nothing before the Vault key has been read this run (a pass never asks the keychain), or on a machine that shares no Vault.
pub(crate) async fn pass(state: &AppState, after_round: bool, verified: &std::collections::BTreeSet<String>) -> (bool, bool) {
    let Some(wan) = state.mstore.wan_identity().or_else(wan_identity::global) else { return (false, false) };
    let Some(key) = seal::cached() else { return (false, false) };
    let store = state.identity_store.clone();
    let verified = verified.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<sync_pass::Pass, String> {
        let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).map_err(|e| e.to_string())?;
        let id = Identity { instance_id: &me.instance_id, public_key: me.public_key, private_key: me.private_key };
        let profiles = person_profiles();
        sync_pass::run(&store, &id, &key, &Known(&profiles), agentmux_common::time::now_ms(), after_round, Some(&verified))
    })
    .await;
    match done {
        Ok(Ok(pass)) => {
            // What the pane says of records that wait (`sharing_history::sync_line`) is read again.
            if pass.waiting + pass.unreadable > 0 {
                crate::server::vault_handlers::publish_event(&state.broker);
            }
            if pass.taken + pass.waiting > 0 || pass.changed() {
                tracing::debug!(vaults = pass.vaults, taken = pass.taken, waiting = pass.waiting, written = pass.captured.written, ended = pass.captured.tombstoned, "sync: a pass over the shared Vaults");
            }
            (pass.changed(), pass.put_off > 0)
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "sync: a pass over the shared Vaults did not finish");
            crate::server::vault_handlers::publish_event(&state.broker);
            (false, false)
        }
        Err(_) => (false, false),
    }
}
