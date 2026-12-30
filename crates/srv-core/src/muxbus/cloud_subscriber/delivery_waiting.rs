// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Relayed messages left at the relay only because their agent waits to be started. Each is claimed once, given back, and
//! not claimed again while its agent still waits. Nothing is wrong with such an agent, so no note is owed for them.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::PendingResp;
use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::InjectionRequest;
use crate::backend::storage::store::Store;
use crate::muxbus::server_hooks::ServerHooks;

/// By agent, then injection id: what the start rule reads of each message.
type Waiting = HashMap<String, HashMap<String, InjectionRequest>>;

fn waiting() -> MutexGuard<'static, Waiting> {
    static MAP: LazyLock<Mutex<Waiting>> = LazyLock::new(Default::default);
    MAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The injection `id`, delivered as `req`, went back to the relay to wait for `agent` to be started.
pub(super) fn remember(agent: &str, id: &str, req: &InjectionRequest) {
    let asked = InjectionRequest {
        target_agent: req.target_agent.clone(),
        source_agent: req.source_agent.clone(),
        audit_source_uid: req.audit_source_uid.clone(),
        reply: req.reply.clone(),
        priority: req.priority.clone(),
        ..Default::default()
    };
    waiting().entry(agent.to_string()).or_default().insert(id.to_string(), asked);
}

/// Takes out of `body` what was given back to wait and still waits, so it is not claimed, and forgets what waits no longer
/// or is not offered any more. `true` when that leaves nothing to claim.
pub(super) fn leave_waiting(hooks: &dyn ServerHooks, mstore: &Store, handler: &ReactiveHandler, agent: &str, body: &mut PendingResp) -> bool {
    let Some(mut mine) = waiting().remove(agent) else { return false };
    mine.retain(|id, req| body.injections.iter().any(|inj| inj.id == *id) && hooks.waits_for_a_start(mstore, handler, req));
    body.injections.retain(|inj| !mine.contains_key(&inj.id));
    if !mine.is_empty() {
        waiting().insert(agent.to_string(), mine);
    }
    body.injections.is_empty()
}
