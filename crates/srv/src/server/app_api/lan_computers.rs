// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The window's side of what each of my other computers may do here
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md`). Both commands are the window's alone:
//! neither is in `rpc::action_access::OPEN`, so an agent cannot list or change a list.

use std::collections::BTreeMap;

use super::*;
use crate::backend::lan::gate::PeerState;
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::server::lan_computers::{self, short_fingerprint};
use crate::server::lan_viewer_offer;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_list(engine, state);
    register_set(engine, state);
}

struct Row {
    name: String,
    paired: bool,
    on_network: bool,
}

/// My other computers: those paired here as my own, and those on the network that the account lists.
pub(crate) async fn list_impl(state: &AppState) -> Result<LanComputersResult, String> {
    let wan = lan_computers::identity(state).ok_or("this computer has no identity store")?;
    let error = |e: crate::backend::storage::StoreError| format!("lan.computers.list: {e}");
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for p in wan.lan_pairings_list().map_err(error)? {
        if p.relation == Relation::Own {
            let name = if p.nickname.is_empty() { p.host_hint } else { p.nickname };
            rows.insert(p.install_id, Row { name, paired: true, on_network: false });
        }
    }
    let own = crate::server::lan_gate::origin::own_install_id(state);
    let now = agentmux_common::time::now_secs_u64();
    for found in state.lan_discovery.get_all_instances() {
        if found.install_id.is_empty() || own.as_deref() == Some(found.install_id.as_str()) {
            continue;
        }
        // One that has quit is still announced for a while: it is shown as not there.
        let here = !found.stopped_answering(now);
        if let Some(row) = rows.get_mut(&found.install_id) {
            row.on_network |= here;
            continue;
        }
        if crate::server::lan_gate::classify::classify(state, &found.install_id).await.state == PeerState::Account {
            rows.insert(found.install_id.clone(), Row { name: found.hostname.clone(), paired: false, on_network: here });
        }
    }
    // One with a list that is not here now is still shown, so it can be unticked.
    for grant in wan.lan_grants_list().map_err(error)? {
        if grant.watch && !rows.contains_key(&grant.install_id) {
            let name = short_fingerprint(&grant.install_id);
            rows.insert(grant.install_id, Row { name, paired: false, on_network: false });
        }
    }
    let names: Vec<String> = rows.values().map(|r| r.name.to_lowercase()).collect();
    let mut computers = Vec::new();
    for (install_id, row) in rows {
        let grant = wan.lan_grant_get(&install_id).map_err(error)?;
        // A computer with a view open here is reached, whatever was last learnt of telling it.
        let watching = wan.lan_grant_devices(&install_id).map_err(error)?.iter().any(|d| state.viewer.has_feed(d));
        // Why a ticked computer cannot watch yet, when something is known to stand in the way.
        let why_not = match grant.watch {
            false => None,
            true if state.viewer.advertised_port().is_none() => Some("not_listening"),
            true if watching => None,
            true if !row.on_network => Some("away"),
            true => state.viewer.offer_trouble.lock().get(&install_id).copied(),
        };
        computers.push(LanComputerInfo {
            why_not: why_not.map(str::to_string),
            fingerprint: short_fingerprint(&install_id),
            first_seen_ms: wan.lan_live_first_at(&install_id).map_err(error)?.map(|at| at * 1000),
            same_name: names.iter().filter(|n| **n == row.name.to_lowercase()).count() > 1,
            relation: if row.paired { "paired" } else { "account" }.to_string(),
            name: row.name,
            on_network: row.on_network,
            watch: grant.watch,
            drive: grant.drive,
            install_id,
        });
    }
    computers.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.install_id.cmp(&b.install_id)));
    Ok(LanComputersResult { computers, blocked: lan_computers::blocked(state) })
}

/// Replace one computer's list, and do at once what follows from it. Telling the computer is left to the caller.
pub(crate) async fn set_impl(state: &AppState, cmd: &CommandLanComputersSetData) -> Result<LanComputersSetResult, String> {
    // A new tick needs one of my computers. Taking one off is always taken, also while the computer is away or the
    // account can't be asked.
    let wan = lan_computers::identity(state).ok_or("this computer has no identity store")?;
    let was = wan.lan_grant_get(&cmd.install_id).map_err(|e| format!("lan.computers.set: {e}"))?;
    if (cmd.watch && !was.watch) || (cmd.watch && cmd.drive && !was.drive) {
        lan_computers::refresh(state, &cmd.install_id).await;
        if !lan_computers::is_mine_now(state, &cmd.install_id) {
            return Err("That computer is not one of yours: pair it as your own computer, or sign it in to your account.".to_string());
        }
    }
    let grant = lan_computers::change(state, &cmd.install_id, cmd.watch, cmd.drive, "operator", "set by the person at this computer")?;
    Ok(LanComputersSetResult { watch: grant.watch, drive: grant.drive })
}

fn register_list(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_LAN_COMPUTERS_LIST, move |_req: Option<NoArgsReq>, _ctx| {
        let state = state.clone();
        async move { list_impl(&state).await }
    });
}

fn register_set(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_LAN_COMPUTERS_SET, move |cmd: CommandLanComputersSetData, _ctx| {
        let state = state.clone();
        async move {
            let result = set_impl(&state, &cmd).await?;
            // The other computer is told in the background: the list holds here whether or not it can be.
            let told = state.clone();
            tokio::spawn(async move {
                if let Err(e) = lan_viewer_offer::send(&told, &cmd.install_id).await {
                    tracing::info!(error = %e, "lan computers: the other computer was not told yet");
                }
            });
            Ok(result)
        }
    });
}
