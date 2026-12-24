// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Session-id capture and hydration state machine for [`SubprocessController`].
//!
//! Two independent sources can set `inner.session_id`:
//!   - `hydrate_session_id_from_config`: best-effort seed from the picker
//!     "My Agents" reattach path (config-supplied, may be stale).
//!   - `record_captured_session_id[_inner]`: authoritative capture from the
//!     CLI's own stdout init event — always wins, and always overwrites a
//!     prior hydrated value.

use std::sync::Mutex;

use super::{SubprocessController, SubprocessControllerInner};

impl SubprocessController {
    /// Record an authoritative session id captured from the CLI's
    /// stdout init/`thread.started` event. The CLI is the source of
    /// truth for which session is live, so this ALWAYS overwrites
    /// any prior value of `inner.session_id` — including values
    /// previously hydrated from config on a picker reattach (which
    /// may be stale by the time the CLI speaks).
    ///
    /// Free-function form (taking `&Arc<Mutex<…Inner>>` instead of
    /// `&self`) so the spawn_turn stdout-reader tokio task can call
    /// it without holding an `Arc<Self>` reference. The
    /// `&SubprocessController` method below just delegates.
    ///
    /// Returns `true` when the value changed (caller should
    /// broadcast the meta update + persist to block meta). Returns
    /// `false` when the new id matches the current one — common
    /// when the CLI emits the same `session_id` on every NDJSON
    /// frame within a single turn.
    ///
    /// `pub(super)` (not `pub(crate)`): only called from the
    /// `subprocess` module tree (`mod.rs`/`host_spawn`/`container_spawn`/
    /// `tests`) — matching the module-private `SubprocessControllerInner`
    /// parameter's own reachability avoids a `private_interfaces` lint.
    pub(super) fn record_captured_session_id_inner(
        inner: &Mutex<SubprocessControllerInner>,
        sid: &str,
    ) -> bool {
        if sid.is_empty() {
            return false;
        }
        let mut guard = inner.lock().unwrap();
        let differs = guard.session_id.as_deref() != Some(sid);
        if differs {
            guard.session_id = Some(sid.to_string());
        }
        differs
    }

    /// `&self` convenience wrapper around
    /// `record_captured_session_id_inner` — used by tests that
    /// already hold a `SubprocessController`.
    #[cfg(test)]
    pub(crate) fn record_captured_session_id(&self, sid: &str) -> bool {
        Self::record_captured_session_id_inner(&self.inner, sid)
    }

    /// Hydrate `inner.session_id` from a config-supplied id when the
    /// controller hasn't seen a value yet.
    ///
    /// Picker reattach path: a fresh `SubprocessController` is
    /// registered for the new block, so its `inner.session_id` is
    /// `None`. The frontend persisted the prior block's session id
    /// into `agent:sessionid` meta, the websocket / app_api caller
    /// read it into `SubprocessSpawnConfig::session_id`, and this
    /// method copies it to inner so the spawn_turn args-builder
    /// appends `--resume <sid>` on the FIRST turn.
    ///
    /// **Hydration is best-effort, not authoritative.** If
    /// `inner.session_id` is already `Some` we no-op (don't overwrite
    /// a value already in place — could be a captured-from-stdout
    /// id from an earlier turn, or a prior hydration on the same
    /// reattach). Critically, the **CLI's stdout-emitted session id
    /// is authoritative** and overwrites any prior value at capture
    /// time (see the stdout-reader block in `spawn_turn`). So if the
    /// hydrated value is stale, the FIRST turn passes the stale id
    /// via `--resume` (likely accepted as a no-op or rejected with a
    /// "no such session" error from the CLI), the CLI then emits its
    /// own session id in the init event, and `inner.session_id` is
    /// overwritten with that authoritative value for subsequent
    /// turns. Without the capture overwrite, a stale hydrated id
    /// would be re-used forever — that was the bug codex flagged on
    /// PR #1018 first cut.
    ///
    /// Empty `&str` is treated as "no value" so the caller can use
    /// it unconditionally without filtering.
    pub(crate) fn hydrate_session_id_from_config(&self, config_sid: Option<&str>) {
        let Some(sid) = config_sid.filter(|s| !s.is_empty()) else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        if inner.session_id.is_some() {
            return;
        }
        if inner.retired_sessions.iter().any(|r| r == sid) {
            return;
        }
        tracing::info!(
            block_id = %self.block_id,
            session_id = %sid,
            "hydrated session_id from config (picker reattach)"
        );
        inner.session_id = Some(sid.to_string());
    }
}

impl SubprocessController {
    /// This turn's process was just spawned, resuming the session `resumed`.
    pub(super) fn note_turn_spawned(&self, resumed: Option<&str>) {
        note_turn_start(&self.mstore, &self.block_id, &self.health_monitor, resumed);
    }
}

/// Starts the count of one turn's own process, host or container. On a model route its dollars are what the gateway is
/// charged while it runs, counted from zero for this turn and put on its `result` line ([`route_result_line`]).
pub(super) fn note_turn_start(
    mstore: &Option<std::sync::Arc<crate::backend::storage::store::Store>>,
    block_id: &str,
    health: &crate::backend::blockcontroller::TurnActivityTracker,
    resumed: Option<&str>,
) {
    match route_agent(mstore, block_id) {
        Some(agent) => {
            crate::backend::model_gateway::spend::reset_session(&agent);
            // Nothing of the session's earlier turns is in the gateway's figure, so all of it is this turn's.
            health.note_turn_spawned(None, false);
        }
        None => health.note_turn_spawned(resumed, harness_price_unknown(mstore, block_id)),
    }
}

/// The agent of the pane `block_id`, when the pane is on a model route.
fn route_agent(mstore: &Option<std::sync::Arc<crate::backend::storage::store::Store>>, block_id: &str) -> Option<String> {
    let store = mstore.as_ref()?;
    let block = store.get::<crate::backend::obj::Block>(block_id).ok().flatten()?;
    if !crate::backend::model_gateway::launch::pane_on_route(&block.meta) {
        return None;
    }
    crate::identity::resolver::block_agent_id(store, block_id)
}

/// `line`, when it is the `result` of a turn on a model route, with the gateway's charge in place of the CLI's figure,
/// which prices a model it does not know as one of its own.
pub(super) fn route_result_line(
    mstore: &Option<std::sync::Arc<crate::backend::storage::store::Store>>,
    block_id: &str,
    line: &str,
) -> Option<String> {
    if !line.contains("\"result\"") {
        return None;
    }
    let agent = route_agent(mstore, block_id)?;
    crate::backend::model_gateway::spend::rewrite_result_total(line, &agent, true)
}

/// Whether the dollars the harness of the pane `block_id` reports are not what its calls cost: the pane is on a model
/// route or a model server of the agent's own, and the harness prices such a model as one of its own. An API key with
/// the harness's own models keeps its figure.
pub(super) fn harness_price_unknown(mstore: &Option<std::sync::Arc<crate::backend::storage::store::Store>>, block_id: &str) -> bool {
    let Some(block) = mstore.as_ref().and_then(|s| s.get::<crate::backend::obj::Block>(block_id).ok().flatten()) else { return false };
    crate::backend::model_gateway::launch::pane_on_route(&block.meta)
        || crate::backend::spawn_env::endpoint::own_claude_endpoint_of(&block.meta)
}
