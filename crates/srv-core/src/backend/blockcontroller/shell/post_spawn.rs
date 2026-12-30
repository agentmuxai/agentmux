// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `start` does once the shell's PTY child exists: records it, registers the pane with
//! jekt and seeds its working directory.

use super::controller::ShellController;
use crate::backend::obj::{self, MetaMapType};

impl ShellController {
    /// Registers the child's PID with the per-pane metrics and records its spawn metadata.
    pub(super) fn record_spawn(
        &self,
        pid: Option<u32>,
        is_agent: bool,
        runs_shell: bool,
        prog_name: &str,
        agent_id: Option<String>,
        spawn_ts_ms: i64,
    ) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(pid) = pid {
                super::super::pidregistry::register(&self.block_id, pid);
                if is_agent {
                    crate::backend::process_tracker::registry::track_spawned_agent(
                        &self.block_id,
                        pid,
                    );
                } else {
                    crate::backend::process_tracker::registry::track_spawned(&self.block_id, pid);
                }
                inner.child_pid = Some(pid);
            }
            inner.runs_shell = runs_shell;
            inner.spawn_ts_ms = Some(spawn_ts_ms);
            inner.shell_name = prog_name.to_string();
            inner.is_agent_pane = is_agent;
            inner.agent_id = agent_id;
        }
        if pid.is_some() && !is_agent && self.the_person_opened_it() {
            if let Some(registry) = crate::backend::process_tracker::registry::global() {
                registry.mark_persons_terminal(&self.block_id);
            }
        }
    }

    /// Whether this pane's terminal is the person's: no agent opened the pane, and it is not the Shell drawer of an
    /// agent's pane, which the agent types in too. A pane that can't be read is not taken for theirs.
    fn the_person_opened_it(&self) -> bool {
        let pane = self.mstore.as_ref().and_then(|s| s.get::<obj::Block>(&self.block_id).ok().flatten());
        pane.is_some_and(|b| !b.meta.contains_key(crate::backend::host_grant::META_KEY_OPENED_BY_AGENT))
            && self.agent_block_of_shell().is_none()
    }

    /// Maps `agent_id` to this pane in the jekt handler (and the cross-instance registry), so
    /// jekt can deliver to this PTY without a separate register call.
    pub(super) fn register_agent_with_jekt(&self, agent_id: &str) {
        // The same rule as the register route: a pane with no agent does not take an agent's name.
        let taken = |store: &std::sync::Arc<crate::backend::storage::store::Store>| {
            crate::backend::agent_resolve::uid_for_block(store, &self.block_id).is_none() && store.name_is_an_agents(agent_id)
        };
        if self.mstore.as_ref().is_some_and(taken) {
            tracing::warn!(block_id = %self.block_id, agent_id = %agent_id, "jekt: not auto-registered: an agent's name registers only that agent's own pane");
            return;
        }
        // Identity M2: a PTY pane has no `db_agents` row, so no UID —
        // registered by name only, counted (spec §4.4.1 row 4).
        match crate::backend::reactive::get_global_handler().register_agent_full(
            agent_id,
            &self.block_id,
            Some(&self.tab_id),
            0,
            None,
            None,
            "registration.no_uid.shell_pane",
        ) {
            Ok(()) => {
                tracing::info!(
                    block_id = %self.block_id,
                    agent_id = %agent_id,
                    "jekt: auto-registered"
                );
                // Also write to cross-instance file registry, and its
                // host-global sibling (Tier 2b, issue #1916) — this
                // auto-register path bypasses the HTTP register handler
                // entirely, so it needs its own mirror call too.
                if let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") {
                    let data_dir = crate::backend::base::get_mux_data_dir();
                    crate::backend::reactive::registry::write(
                        &data_dir,
                        agent_id,
                        &local_url,
                        &self.block_id,
                    );
                    crate::backend::reactive::registry::write_shared_from_env(
                        agent_id,
                        &local_url,
                        &self.block_id,
                    );
                }
            }
            Err(e) => tracing::warn!(
                block_id = %self.block_id,
                agent_id = %agent_id,
                error = %e,
                "jekt: auto-register failed"
            ),
        }
    }

    /// Seeds `cmd:cwd` in the block meta right after spawn so drag-and-drop works before the shell
    /// emits its first OSC 7 (or for shells without integration).
    pub(super) fn seed_cmd_cwd(&self, cwd: &str, remote: bool) {
        tracing::info!(
            block_id = %self.block_id,
            mstore_present = self.mstore.is_some(),
            event_bus_present = self.event_bus.is_some(),
            "[dnd-debug] pre-seed state after spawn"
        );

        // Seed cmd:cwd in block meta immediately after spawn so drag-and-drop works
        // before the shell emits its first OSC 7 (or for shells without integration).
        // Not for an SSH, WSL or container pane: its cwd is a path on the other side, and
        // this machine's directory would be sent there on the next launch.
        if let Some(store) = self.mstore.as_ref().filter(|_| !remote) {
            let effective_cwd = cwd.to_string(); // spawn_cwd: never empty for a local shell
            tracing::debug!(block_id = %self.block_id, cwd = %effective_cwd, "seeding cmd:cwd");
            if !effective_cwd.is_empty() {
                let oref_str = format!("block:{}", self.block_id);
                let mut meta_update = MetaMapType::new();
                meta_update.insert(
                    super::super::META_KEY_CMD_CWD.to_string(),
                    serde_json::Value::String(effective_cwd),
                );
                // Only set if not already populated — don't clobber a restored session CWD
                match store.must_get::<crate::backend::obj::Block>(&self.block_id) {
                    Ok(block)
                        if obj::meta_get_string(
                            &block.meta,
                            super::super::META_KEY_CMD_CWD,
                            "",
                        )
                        .is_empty() =>
                    {
                        match crate::backend::wcore::object_meta::update_object_meta(
                            store,
                            &oref_str,
                            &meta_update,
                        ) {
                            Ok(()) => {
                                // Re-read updated block and broadcast obj:update so the
                                // frontend Jotai atom refreshes (update_object_meta only writes
                                // to SQLite — it does NOT send a WebSocket event on its own).
                                if let Ok(updated_block) =
                                    store.must_get::<crate::backend::obj::Block>(&self.block_id)
                                {
                                    if let Some(ref event_bus) = self.event_bus {
                                        let update = obj::MuxObjUpdate {
                                            updatetype: "update".into(),
                                            otype: "block".into(),
                                            oid: self.block_id.clone(),
                                            obj: Some(obj::mux_obj_to_value(&updated_block)),
                                        };
                                        event_bus.broadcast_event(
                                            &crate::backend::eventbus::EventBus::typed_ws_event::<
                                                crate::backend::mps_events::MuxObjUpdated,
                                            >(
                                                &update, oref_str.clone()
                                            ),
                                        );
                                        tracing::info!(block_id = %self.block_id, "cmd:cwd seeded and broadcast to frontend");
                                    } else {
                                        tracing::warn!(block_id = %self.block_id, "cmd:cwd written to store but no event_bus to broadcast — frontend won't update");
                                    }
                                }
                            }
                            Err(e) => {
                                tracing::warn!(block_id = %self.block_id, error = %e, "failed to seed cmd:cwd in store");
                            }
                        }
                    }
                    Ok(_) => {
                        tracing::debug!(block_id = %self.block_id, "cmd:cwd already set, skipping seed");
                    }
                    Err(e) => {
                        tracing::warn!(block_id = %self.block_id, error = %e, "failed to read block for cmd:cwd seed");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod persons_terminal_tests {
    use super::*;
    use crate::backend::storage::store::Store;
    use std::sync::Arc;

    fn add(store: &Store, oid: &str, parentoref: &str, meta: MetaMapType) {
        let mut block = obj::Block { oid: oid.into(), parentoref: parentoref.into(), meta, ..Default::default() };
        store.insert(&mut block).unwrap();
    }

    fn persons(store: &Arc<Store>, id: &str) -> bool {
        ShellController::new("shell".into(), "tab".into(), id.into(), None, None, Some(store.clone()), None, "key".into())
            .the_person_opened_it()
    }

    #[test]
    fn a_pane_an_agent_opened_and_an_agents_drawer_are_not_the_persons_terminal() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        add(&store, "own-terminal", "", Default::default());
        let mut opened = MetaMapType::new();
        crate::backend::host_grant::note_opener(&mut opened, Some("uid-agent"));
        add(&store, "opened-by-agent", "", opened);
        add(&store, "agent-pane", "", Default::default());
        add(&store, "agent-drawer", "block:agent-pane", Default::default());
        let mut parent = store.get::<obj::Block>("agent-pane").unwrap().unwrap();
        parent.subblockids = Some(vec!["agent-drawer".to_string()]);
        store.update(&mut parent).unwrap();

        assert!(persons(&store, "own-terminal"));
        assert!(!persons(&store, "opened-by-agent"));
        assert!(!persons(&store, "agent-drawer"));
        assert!(!persons(&store, "no-such-pane"));
    }
}
