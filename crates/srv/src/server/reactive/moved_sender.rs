// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message from an agent that was moved from this computer to another one.
//!
//! It is judged by its LAN proof when all of this holds, each established by this srv and none taken from what the
//! request says:
//! - it came in on the LAN peer route;
//! - its LAN signature verified, and the install that sent it is the one the name's pinned key is bound to;
//! - no agent of the name lives here: none is running on this computer, and every agent of the name defined here (or,
//!   with none defined, one deleted here) is marked as moved.

use std::collections::BTreeSet;
use std::path::Path;

use super::{agent_registry, former_slug, AppState, InjectionRequest};
use crate::backend::reactive::types::LanOrigin;
use crate::registry::{Handover, RetiredMark};
use crate::server::ReactiveAuthVia;

/// Run after the LAN signature check and the gate: drops the local-key verdict for a sender that moved away.
pub(in crate::server) fn settle(state: &AppState, auth_via: ReactiveAuthVia, req: &mut InjectionRequest) {
    let shared_dir = crate::registry::resolve_shared_reactive_dir();
    settle_in(state, auth_via, req, shared_dir.as_deref());
}

/// [`settle`] with the shared registry dir injected.
fn settle_in(state: &AppState, auth_via: ReactiveAuthVia, req: &mut InjectionRequest, shared_dir: Option<&Path>) {
    if auth_via != ReactiveAuthVia::LanKey || req.lan_verified != Some(true) || req.sig_verified != Some(false) {
        return;
    }
    let Some(claimed) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else {
        return;
    };
    if from_pinned_install(state, claimed, &req.lan_origin) && moved_away(state, claimed, shared_dir) {
        req.sig_verified = None;
    }
}

/// Whether the install that sent the request is the one the pinned key of `name` is bound to.
fn from_pinned_install(state: &AppState, name: &str, origin: &LanOrigin) -> bool {
    let LanOrigin::Install(sent_by) = origin else {
        return false;
    };
    matches!(state.mstore.lan_pin_installed(name), Ok(Some(bound)) if bound.instance_id == *sent_by)
}

/// Whether no agent named `name` lives on this computer because it moved to another. Anything that can't be read says no.
fn moved_away(state: &AppState, name: &str, shared_dir: Option<&Path>) -> bool {
    let running = state.reactive_handler.has_live_name(name)
        || shared_dir.is_some_and(|dir| !agent_registry::lookup_all_shared(dir, name).is_empty());
    if running || former_slug::owner(state, name).is_some() {
        return false;
    }
    let (Ok(rows), Ok(defs)) = (state.mstore.rows_answering_to(name), state.mstore.agent_def_list()) else {
        return false;
    };
    let route = agentmux_common::slug::agent_route_name(name);
    let mut ids: BTreeSet<String> = rows.into_iter().map(|r| r.id).collect();
    ids.extend(
        defs.into_iter()
            .filter(|d| d.slug.eq_ignore_ascii_case(name) || agentmux_common::slug::agent_route_name(&d.name).eq_ignore_ascii_case(&route))
            .map(|d| d.id),
    );
    if ids.is_empty() {
        return state.mstore.agent_retired_marks_of_slug(name).is_ok_and(|marks| marks.iter().any(is_move));
    }
    ids.iter().all(|id| marked_as_moved(state, id))
}

/// Whether agent `id`'s shared record says it moved: the live record, or the one kept when it was deleted. A deletion from
/// another channel on this computer leaves this channel its row and takes the mark with the kept record.
fn marked_as_moved(state: &AppState, id: &str) -> bool {
    match state.mstore.agent_handover_get(id) {
        Ok(Some(mark)) => is_move(&mark),
        Ok(None) => matches!(state.mstore.agent_retired_mark_get(id), Ok(RetiredMark::Marked(mark)) if is_move(&mark)),
        Err(_) => false,
    }
}

/// A mark that says the agent went somewhere: moved, or on its way. A retired agent went nowhere, and a mark that
/// names no destination (one this build could not read) is not taken as a move.
fn is_move(mark: &Handover) -> bool {
    (mark.state == Handover::MOVED || mark.state == Handover::HANDED_OVER) && !mark.to.is_empty()
}

#[cfg(test)]
#[path = "../tests/reactive/moved_sender_tests.rs"]
mod tests;
