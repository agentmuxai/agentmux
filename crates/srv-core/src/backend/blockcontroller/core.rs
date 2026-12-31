// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shared helpers used by all block controllers (persistent, subprocess, acp).
//!
//! Extracted to avoid copy-paste across the four controller files. Each
//! controller keeps only its transport-specific logic (PTY / stream-json / ACP)
//! and delegates the common mechanics here.

use std::collections::HashMap;
use std::sync::Arc;

use crate::backend::eventbus::EventBus;
use crate::backend::storage::store::Store;

/// Block metadata key for the persisted agent session ID.
/// Used by the "My Agents" reattach path on the frontend: after a tab reload
/// the picker reads `block.meta["agent:sessionid"]` and passes it as the
/// `--resume` value so the CLI picks up the prior conversation.
pub const META_SESSION_ID: &str = "agent:sessionid";

/// Block meta: whether the agent should be running, `running` or `stopped`. The server layer writes it (`agent_attach`).
pub const META_DESIRED: &str = "agent:desired";
pub const DESIRED_STOPPED: &str = "stopped";
/// Block meta beside a `stopped` that AgentMux decided by itself (idle with no view, to make room, a duplicate pane), saying why.
pub const META_STOPPED_BY_AGENTMUX: &str = "agent:stopped_by_agentmux";

/// Whether the block records a stop that somebody chose: `stopped`, and not decided by AgentMux itself.
pub fn stopped_on_purpose(meta: &crate::backend::obj::MetaMapType) -> bool {
    use crate::backend::obj::meta_get_string;
    meta_get_string(meta, META_DESIRED, "") == DESIRED_STOPPED && meta_get_string(meta, META_STOPPED_BY_AGENTMUX, "").is_empty()
}

/// Whether the pane's last failure says it was closed for an agent open in another pane (`open_in_other_pane`).
pub fn closed_for_another_pane(meta: &crate::backend::obj::MetaMapType) -> bool {
    meta.get(META_LAST_FAILURE).and_then(|f| f.get("code")).and_then(|c| c.as_str()) == Some("open_in_other_pane")
}

/// The signal that ended a process, when one did: its exit code is then not reported.
pub(super) fn exit_signal(status: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(status);
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Block metadata key for the last classified agent failure.
/// Written on every non-zero / in-band-error exit; cleared on clean success.
/// The frontend reads this on pane mount so the recovery banner survives
/// tab switches and page reloads without requiring the MPS event to be
/// received in real time.
pub const META_LAST_FAILURE: &str = "agent:last_failure";
/// The field of the stored failure that says when it was recorded (unix ms).
pub(crate) const META_FAILURE_AT_MS: &str = "atMs";
/// The field that says when it was last hit (unix ms): the same failure hit again keeps [`META_FAILURE_AT_MS`] and moves this.
pub(crate) const META_FAILURE_LAST_AT_MS: &str = "lastAtMs";
/// Where a pane's model API calls go when that is not srv's own address: `{service, url}`
/// (`connectivity::endpoint_meta`). Absent for a pane that calls the default.
pub(crate) const META_API_ENDPOINT: &str = "agent:api_endpoint";

/// Expand the working directory, create it if missing, set it on `cmd`, and
/// apply all env-var overrides from `env_vars`.
///
/// Call this from each controller's spawn routine BEFORE any transport-specific
/// `Command` flags (e.g. `CREATE_NO_WINDOW` on Windows, which must come after
/// the env setup in some implementations).
pub(crate) fn apply_working_dir(
    cmd: &mut tokio::process::Command,
    block_id: &str,
    working_dir: &str,
    env_vars: &HashMap<String, String>,
) {
    if !working_dir.is_empty() {
        let expanded_dir = expand_home_dir(working_dir);
        let dir_path = std::path::Path::new(&expanded_dir);
        if !dir_path.exists() {
            if let Err(e) = std::fs::create_dir_all(dir_path) {
                tracing::warn!(
                    block_id = %block_id,
                    dir = %expanded_dir,
                    error = %e,
                    "failed to create working directory",
                );
            }
        }
        if dir_path.exists() {
            cmd.current_dir(&expanded_dir);
            // Warn loudly if the agent workspace contains a nested .git (e.g.
            // an unintended `git clone` inside ~/.agentmux/agents/). A stale
            // nested clone can confuse agents into reading old code and waste
            // gigabytes of disk. Single fs::metadata call — no directory walk.
            let looks_like_agent_workspace = expanded_dir.contains("/.agentmux/agents/")
                || expanded_dir.contains("\\.agentmux\\agents\\");
            if looks_like_agent_workspace {
                let git_dir = dir_path.join(".git");
                if git_dir.exists() {
                    tracing::warn!(
                        block_id = %block_id,
                        cwd = %expanded_dir,
                        ".git detected inside agent workspace — this is usually \
                         an unintended nested clone and can waste gigabytes of \
                         disk. Clean up with: rm -rf {}/.git",
                        expanded_dir,
                    );
                }
            }
        }
    }
    // Strip this instance's identity before applying the caller's overlay.
    // `tokio::process::Command` inherits srv's environment wholesale, so an
    // agent pane — and every process the agent launches from its shell tool —
    // otherwise receives this instance's channel, data dir and cache dir.
    // See `backend::pane_env`.
    crate::backend::pane_env::sanitize_process_command(cmd);

    for (k, v) in env_vars {
        // A login variable the endpoint step emptied is taken out of the child itself: the inherited copy of
        // srv's own environment is the person's, and must not reach a server the agent was pointed at. So is a
        // credential-named variable whose Vault reference was refused (`spawn_env::vault_refs`): the child is left
        // without that credential, not with srv's own.
        if v.is_empty() && (crate::backend::spawn_env::endpoint::is_account_variable(k) || crate::backend::agent_env::is_credential_name(k)) {
            cmd.env_remove(k);
            continue;
        }
        let expanded = crate::backend::base::expand_home_dir_safe(v);
        cmd.env(k, expanded.to_string_lossy().as_ref());
    }
}

/// Expand a leading `~/` or bare `~` to the user's home directory.
pub fn expand_home_dir(dir: &str) -> String {
    if let Some(under_override) = crate::backend::base::expand_under_home_override(dir) {
        return under_override.to_string_lossy().to_string();
    }
    if dir.starts_with("~/") || dir == "~" {
        if let Some(home) = agentmux_common::home::dir() {
            return home
                .join(dir.trim_start_matches("~/"))
                .to_string_lossy()
                .to_string();
        }
    }
    dir.to_string()
}

/// Persist a newly captured session ID to block metadata and broadcast the
/// `waveobj:update` event so the frontend reflects the change immediately.
///
/// Every controller that captures a session id goes through this one path
/// (persistent/stdout_reader.rs and stderr_reader.rs, subprocess/host_spawn.rs
/// and container_spawn.rs, acp.rs, app_server_controller.rs); ACP used to only set
/// `inner.session_id` in memory.
///
/// Also writes through to the matching `db_agent_instances` row's
/// `session_id` column (SPEC_PANE_CLOSE_REOPEN_CONTINUITY_GUARANTEE_2026_07_27.md
/// §4.1). Without this, that column was set to `""` at instance creation and
/// never updated again in production — `ListRecentSessionsCommand` prefers
/// the local row over the shared registry whenever both exist, so the "My
/// Agents" picker's reattach flow (`AgentPicker.tsx`'s `handleReattach`) was
/// handed an empty session id even mid-session, and — per
/// `agent-model.ts`'s own documented invariant that an empty
/// `continueSessionId` clears `agent:sessionid` on the new block — silently
/// started a genuinely fresh conversation instead of resuming. Best-effort:
/// logs and continues on failure, since the block-meta write above (the
/// live-turn source of truth) already succeeded.
///
/// No-ops silently when `mstore` is `None` (e.g. in unit tests that don't wire
/// up a store).
pub(crate) fn persist_session_id(
    block_id: &str,
    sid: &str,
    mstore: &Option<Arc<Store>>,
    event_bus: &Option<Arc<EventBus>>,
) {
    let Some(ref store) = mstore else {
        return;
    };
    let oref_str = format!("block:{}", block_id);
    let mut meta_update = crate::backend::obj::MetaMapType::new();
    meta_update.insert(
        META_SESSION_ID.to_string(),
        serde_json::Value::String(sid.to_string()),
    );
    match crate::backend::wcore::object_meta::update_object_meta(store, &oref_str, &meta_update) {
        Err(e) => {
            tracing::warn!(
                block_id = %block_id,
                error = %e,
                "failed to persist agent:sessionid",
            );
        }
        Ok(_) => {
            sync_instance_session_id(store, block_id, sid);
            // A harness other than Claude records the session as a segment of its agent's conversation, as
            // Claude's controller does at its spawn: the record the provider-file proof starts from.
            super::launch_note::record_session(store, block_id, sid);

            let Some(ref event_bus) = event_bus else {
                return;
            };
            broadcast_block_update(store, event_bus, block_id);
        }
    }
}

/// Forget the session a pane would resume, for a pane with no controller (a stopped agent): its next start has no id
/// to resume and begins a new session. A running pane's controller does this itself in `start_fresh_session`, which
/// also stops its process; this is for the pane that has nothing to stop.
pub fn forget_saved_session(block_id: &str, mstore: &Arc<Store>, event_bus: &Arc<EventBus>) {
    persist_session_id(block_id, "", &Some(mstore.clone()), &Some(event_bus.clone()));
}

/// Write `sid` into the `db_agent_instances` row for `block_id`, if one
/// exists. Best-effort — no-ops (with a debug log, not a warn — most turns
/// on a block with no matching instance row are expected, e.g. terminal
/// panes never have one) when there's nothing to update.
fn sync_instance_session_id(store: &Arc<Store>, block_id: &str, sid: &str) {
    let instance = match store.instance_get_by_block_id(block_id) {
        Ok(Some(i)) => i,
        Ok(None) => return,
        Err(e) => {
            tracing::debug!(
                block_id = %block_id,
                error = %e,
                "sync_instance_session_id: instance lookup failed"
            );
            return;
        }
    };
    let upd = crate::backend::storage::InstanceUpdate {
        session_id: Some(sid.to_string()),
        ..Default::default()
    };
    if let Err(e) = store.instance_update_partial(&instance.id, &upd) {
        tracing::warn!(
            block_id = %block_id,
            instance_id = %instance.id,
            error = %e,
            "sync_instance_session_id: failed to write session_id"
        );
    }
}

/// What a finished turn says about its provider's model API (`connectivity`). Called where a turn ends, not from
/// [`persist_last_failure`], which is also called to clear a stored failure when no request was made. Claude's own
/// frames report theirs.
pub(crate) fn report_provider_turn(
    block_id: &str,
    failure: Option<&crate::agents::failure::AgentFailure>,
    mstore: &Option<Arc<Store>>,
) {
    let Some(store) = mstore else { return };
    if let Ok(block) = store.must_get::<crate::backend::obj::Block>(block_id) {
        let provider = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
        let url = block.meta.get(META_API_ENDPOINT).and_then(|v| v.get("url")).and_then(|v| v.as_str());
        crate::connectivity::observe_provider_turn(&provider, failure, url);
    }
}

/// Works out, as a pane's CLI starts, which model API address it was given (`env` is what the process
/// gets), tracks that address as its own service when it is not srv's, and keeps it in the block's meta
/// for the pane and for the turn reports. Returns the service the pane's calls go to, or `None` for a
/// provider srv doesn't track.
pub(crate) fn attach_model_api(
    block_id: &str,
    env: &HashMap<String, String>,
    mstore: &Option<Arc<Store>>,
    event_bus: &Option<Arc<EventBus>>,
) -> Option<crate::connectivity::Service> {
    let store = mstore.as_ref()?;
    let block = store.must_get::<crate::backend::obj::Block>(block_id).ok()?;
    let provider = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    let api = crate::connectivity::model_api_of(&provider)?;
    let service = crate::connectivity::service_for_env(api, env);
    let endpoint = crate::connectivity::endpoint_meta(&service);
    let stored = block.meta.get(META_API_ENDPOINT).filter(|v| !v.is_null());
    if endpoint.as_ref() != stored {
        let mut update = crate::backend::obj::MetaMapType::new();
        update.insert(META_API_ENDPOINT.to_string(), endpoint.unwrap_or(serde_json::Value::Null));
        match crate::backend::wcore::object_meta::update_object_meta(store, &format!("block:{block_id}"), &update) {
            Ok(_) => {
                if let Some(bus) = event_bus {
                    broadcast_block_update(store, bus, block_id);
                }
            }
            Err(e) => tracing::warn!(block_id = %block_id, error = %e, "failed to persist agent:api_endpoint"),
        }
    }
    if matches!(service, crate::connectivity::Service::ModelApiAt(..)) {
        crate::connectivity::track(service.clone());
    }
    Some(service)
}

/// Persist or clear the last agent failure in block metadata.
///
/// Pass `Some(failure)` on a failed exit to write `agent:last_failure` into the
/// block's meta so the pane can recover the recovery banner on any future load
/// without needing the ephemeral MPS event. Pass `None` on a clean exit to
/// remove the key (setting it to JSON null triggers `merge_meta`'s delete path).
/// Broadcasts a `waveobj:update` so active frontend subscribers see the change
/// immediately via the block atom, not just on next full load.
pub fn persist_last_failure(
    block_id: &str,
    failure: Option<&crate::agents::failure::AgentFailure>,
    mstore: &Option<Arc<Store>>,
    event_bus: &Option<Arc<EventBus>>,
) {
    let Some(ref store) = mstore else {
        return;
    };
    // On a clean exit (failure=None), only write null (which merge_meta uses to
    // delete the key) if the key actually exists — otherwise every successful
    // turn would trigger a redundant DB write + waveobj:update broadcast.
    if failure.is_none() {
        let key_exists = store
            .must_get::<crate::backend::obj::Block>(block_id)
            .ok()
            .and_then(|b| b.meta.get(META_LAST_FAILURE).cloned())
            .map(|v| !v.is_null())
            .unwrap_or(false);
        if !key_exists {
            return;
        }
    }
    // Every classified agent failure gets exactly one log line, here at the
    // shared choke point rather than at the call sites. Deliberately does not
    // enumerate or count them: a draft of the accompanying spec said "three",
    // review found more, a recount said "nine", and review caught that the
    // recount was wrong too. Every path funnels through this function, so this
    // covers them all — including the ones nobody counted correctly, and the
    // next one added.
    //
    // Before this, a classified failure left NO trace in the srv log at all:
    // none of those sites logged, and the only logged classification was
    // `agents/runner.rs`'s "agent run failed", which is a different path that a
    // controller-driven turn never takes. That made a whole class of question
    // unanswerable from logs — "did my cron agent hit a 429 overnight?" had no
    // answer, and an empty grep looked like "it never happens" rather than
    // "it is never recorded". See
    // docs/specs/SPEC_HEADLESS_TRANSIENT_RETRY_2026_08_31.md §Phase 0.
    //
    // A usage limit carries when it lifts, from the provider's own report
    // (`agents::limit_reset`), here too so every path stores it.
    let enriched = failure.map(|f| crate::agents::limit_reset::with_reset(block_id, f));
    let failure = enriched.as_ref();
    // A usage limit with a known reset gets its wake (`limit_wake`).
    if let Some(f) = failure {
        crate::backend::limit_wake::on_failure(block_id, f, store);
    }
    // Logged only for `Some` — this is also called with `None` after every
    // clean turn, and that is not an event worth a line.
    if let Some(f) = failure {
        tracing::warn!(
            target: "agent-failure",
            block_id = %block_id,
            code = ?f.code,
            retryable = f.retryable,
            resets_at_ms = ?f.resets_at_ms,
            "agent failure classified: {}",
            f.title,
        );
    }

    let oref_str = format!("block:{}", block_id);
    let mut meta_update = crate::backend::obj::MetaMapType::new();
    let val = match failure {
        Some(f) => match serde_json::to_value(f) {
            Ok(mut v) => {
                // When it was recorded, so the agent's state has a `since` that survives a restart;
                // the same failure hit again keeps the first time.
                let first_at = store
                    .must_get::<crate::backend::obj::Block>(block_id)
                    .ok()
                    .and_then(|b| b.meta.get(META_LAST_FAILURE).cloned())
                    .filter(|old| old.get("code") == v.get("code"))
                    .and_then(|old| old.get(META_FAILURE_AT_MS).cloned());
                let now = serde_json::json!(agentmux_common::time::now_ms_u64());
                if let Some(o) = v.as_object_mut() {
                    o.insert(META_FAILURE_AT_MS.to_string(), first_at.unwrap_or_else(|| now.clone()));
                    o.insert(META_FAILURE_LAST_AT_MS.to_string(), now);
                }
                v
            }
            Err(e) => {
                tracing::warn!(
                    block_id = %block_id,
                    error = %e,
                    "failed to serialize AgentFailure for agent:last_failure — skipping meta write",
                );
                return;
            }
        },
        None => serde_json::Value::Null, // null → merge_meta removes the key
    };
    meta_update.insert(META_LAST_FAILURE.to_string(), val);
    match crate::backend::wcore::object_meta::update_object_meta(store, &oref_str, &meta_update) {
        Err(e) => {
            tracing::warn!(
                block_id = %block_id,
                error = %e,
                "failed to persist agent:last_failure",
            );
        }
        Ok(_) => {
            if failure.is_none() {
                crate::backend::reactive::start_wait::end(block_id); // A cleared failure can free held messages.
                crate::backend::reactive::held_jekt_wake().notify_one();
            }
            let Some(ref bus) = event_bus else {
                return;
            };
            broadcast_block_update(store, bus, block_id);
        }
    }
}

/// Broadcast the block's current state as a `waveobj:update` on `block:<id>`,
/// so an open pane sees a meta write live. Does nothing if the block can't be read.
pub fn broadcast_block_update(store: &Store, event_bus: &EventBus, block_id: &str) {
    let Ok(block) = store.must_get::<crate::backend::obj::Block>(block_id) else {
        return;
    };
    let update = crate::backend::obj::MuxObjUpdate {
        updatetype: "update".into(),
        otype: "block".into(),
        oid: block_id.to_string(),
        obj: Some(crate::backend::obj::mux_obj_to_value(&block)),
    };
    event_bus.broadcast_event(&crate::backend::eventbus::EventBus::typed_ws_event::<crate::backend::mps_events::MuxObjUpdated>(&update, format!("block:{block_id}")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::{Block, MetaMapType};
    use crate::backend::storage::store::AgentDefinition;

    /// Minimal definition satisfying `db_agent_instances`'s FK on
    /// `definition_id` — field values otherwise irrelevant to these tests.
    fn sample_agent(id: &str) -> AgentDefinition {
        AgentDefinition {
            icon: "✦".to_string(),
            ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
        }
    }

    /// A block for `provider` with the given extra meta, in a fresh store.
    fn pane_of(provider: &str, extra: serde_json::Value) -> (Arc<Store>, String) {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let block_id = "66666666-6666-6666-6666-666666666666".to_string();
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        meta.insert("agentProvider".to_string(), serde_json::json!(provider));
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            meta.insert(k, v);
        }
        let mut block = Block { oid: block_id.clone(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        store.insert(&mut block).unwrap();
        (store, block_id)
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_pane_pointed_at_a_proxy_keeps_its_service_in_its_meta_and_is_tracked() {
        let (store, block_id) = pane_of("claude", serde_json::json!({}));
        let mstore = Some(store.clone());
        let service = attach_model_api(&block_id, &env(&[("ANTHROPIC_BASE_URL", "https://proxy.example.com")]), &mstore, &None).unwrap();
        assert_eq!(service.id(), "model_api:anthropic@proxy.example.com");
        let block: Block = store.get(&block_id).unwrap().unwrap();
        assert_eq!(
            block.meta.get(META_API_ENDPOINT),
            Some(&serde_json::json!({ "service": "model_api:anthropic@proxy.example.com", "url": "https://proxy.example.com" }))
        );
        assert!(
            crate::connectivity::status().services.iter().any(|s| s.service == "model_api:anthropic@proxy.example.com"),
            "its address is listed from the start, not only after a request"
        );
    }

    #[test]
    fn a_pane_moved_back_to_the_default_address_loses_the_entry() {
        let (store, block_id) = pane_of("claude", serde_json::json!({ META_API_ENDPOINT: { "service": "model_api:anthropic@old.example.com", "url": "https://old.example.com" } }));
        let mstore = Some(store.clone());
        let service = attach_model_api(&block_id, &env(&[]), &mstore, &None).unwrap();
        assert_eq!(service, crate::connectivity::Service::ModelApi(&crate::connectivity::ANTHROPIC));
        let block: Block = store.get(&block_id).unwrap().unwrap();
        assert!(block.meta.get(META_API_ENDPOINT).is_none_or(|v| v.is_null()));
    }

    #[test]
    fn a_provider_srv_does_not_track_has_no_service() {
        let (store, block_id) = pane_of("opencode", serde_json::json!({}));
        assert!(attach_model_api(&block_id, &env(&[("ANTHROPIC_BASE_URL", "https://proxy.example.com")]), &Some(store), &None).is_none());
    }

    /// SPEC_PANE_CLOSE_REOPEN_CONTINUITY_GUARANTEE_2026_07_27.md §4.1: this
    /// is the end-to-end assertion that `persist_session_id` (the live-turn
    /// call site every controller uses) keeps `db_agent_instances.session_id`
    /// current, not just the block's own `agent:sessionid` meta — closing the
    /// gap where "My Agents"'s reattach flow saw a permanently-empty local
    /// session id.
    #[test]
    fn persist_session_id_writes_through_to_the_instance_row() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let block_id = "55555555-5555-5555-5555-555555555555";
        let mut block = Block {
            oid: block_id.to_string(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta: {
                let mut m = MetaMapType::new();
                m.insert("view".to_string(), serde_json::json!("agent"));
                m
            },
            subblockids: None,
        };
        store.insert(&mut block).unwrap();

        let mut def = sample_agent("def-live");
        store.agent_def_insert(&mut def).unwrap();

        let inst = crate::backend::storage::agents::test_agent_instance("inst-live", "def-live", block_id, 1000);
        store.instance_create(&inst).unwrap();

        persist_session_id(block_id, "sess-abc", &Some(store.clone()), &None);

        // Block meta: the pre-existing behavior.
        let updated_block: Block = store.get(block_id).unwrap().unwrap();
        assert_eq!(
            updated_block.meta.get(META_SESSION_ID).and_then(|v| v.as_str()),
            Some("sess-abc"),
        );

        // Instance row: the new write-through.
        let updated_instance = store.instance_get_by_block_id(block_id).unwrap().unwrap();
        assert_eq!(updated_instance.session_id, "sess-abc");
    }

    /// A block with no matching instance row (e.g. a terminal pane) must not
    /// cause persist_session_id to error or panic — sync_instance_session_id
    /// is best-effort and silently no-ops.
    #[test]
    fn persist_session_id_is_a_noop_for_a_block_with_no_instance_row() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let block_id = "66666666-6666-6666-6666-666666666666";
        let mut block = Block {
            oid: block_id.to_string(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta: MetaMapType::new(),
            subblockids: None,
        };
        store.insert(&mut block).unwrap();

        // Must not panic.
        persist_session_id(block_id, "sess-xyz", &Some(store.clone()), &None);

        let updated_block: Block = store.get(block_id).unwrap().unwrap();
        assert_eq!(
            updated_block.meta.get(META_SESSION_ID).and_then(|v| v.as_str()),
            Some("sess-xyz"),
            "block meta write still happens regardless of instance-row presence",
        );
    }
}
