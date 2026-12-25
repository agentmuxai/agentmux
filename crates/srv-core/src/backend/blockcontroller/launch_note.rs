// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a harness's session came from, for every harness but Claude.
//!
//! Claude's persistent controller records each spawn as a segment of its agent's conversation (provider, config dir,
//! working directory, the provider's session id): the record the sweep and the resume gate read. A spawn of any other
//! harness (codex, gemini, the ACP harnesses, Muse) knows the same things when it builds its environment, and learns
//! the session id later, when the provider reports it. This module joins the two: the spawn leaves a [`note`] for its
//! pane, and [`core::persist_session_id`](super::core::persist_session_id), which every controller calls with a new id,
//! records one segment per session id from it. Best-effort: a failed write is logged and never affects the process.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::backend::continuity_segments as segs;
use crate::backend::storage::store::Store;

/// What a spawn knew when it built its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub provider: String,
    pub agent_uid: String,
    pub config_dir: Option<String>,
    pub cwd: String,
}

fn notes() -> &'static Mutex<HashMap<String, Launch>> {
    static NOTES: OnceLock<Mutex<HashMap<String, Launch>>> = OnceLock::new();
    NOTES.get_or_init(Default::default)
}

/// The provider's config directory in `env`: its own variable, else none. (A provider that keeps no files outside its
/// project has none; Claude's persistent controller has its own, wider reading.)
pub(crate) fn config_dir_of(provider: &str, env: &HashMap<String, String>) -> Option<String> {
    let var = crate::backend::providers::get_provider(provider)?.auth_config_dir_env_var;
    env.get(var).filter(|v| !v.is_empty()).cloned()
}

/// Leaves the note for `block_id`'s next session id: the spawn's provider (from the pane's meta), agent, config dir
/// and working directory. A spawn without an agent uid, and a Claude spawn (recorded by its own controller), leave none.
pub(crate) fn note(block_id: &str, mstore: &Option<std::sync::Arc<Store>>, env: &HashMap<String, String>, cwd: &str) {
    let Some(store) = mstore else { return };
    let Ok(Some(block)) = store.get::<crate::backend::obj::Block>(block_id) else { return };
    let provider = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    let uid = env.get("AGENTMUX_AGENT_UID").map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    let mut notes = notes().lock().unwrap();
    match uid {
        Some(agent_uid) if !provider.is_empty() && provider != "claude" => {
            notes.insert(block_id.to_string(), Launch { config_dir: config_dir_of(&provider, env), provider, agent_uid, cwd: cwd.to_string() });
        }
        _ => {
            notes.remove(block_id);
        }
    }
}

/// Drops the note of a pane that is gone.
pub(crate) fn forget(block_id: &str) {
    notes().lock().unwrap().remove(block_id);
}

/// The note a pane's last spawn left.
pub(crate) fn launch_of(block_id: &str) -> Option<Launch> {
    notes().lock().unwrap().get(block_id).cloned()
}

/// A session id the pane's provider just reported: a segment each time it changes, none for the one already latest. Called by
/// `persist_session_id` after the id is saved.
pub(crate) fn record_session(store: &Store, block_id: &str, sid: &str) {
    if sid.is_empty() {
        return;
    }
    let (Some(launch), Some(gfs)) = (launch_of(block_id), crate::backend::agent_session::global_transcript_store()) else { return };
    // Compared with the harness's latest only: an agent that goes back to an earlier session records it again, so the
    // newest segment of a harness is always the session it resumes (the sweep relies on it).
    if segs::segments(gfs, &launch.agent_uid).iter().rev().find(|s| s.start.provider == launch.provider).is_some_and(|s| s.start.provider_session_id.as_deref() == Some(sid)) {
        return;
    }
    let meta = store.get::<crate::backend::obj::Block>(block_id).ok().flatten().map(|b| b.meta).unwrap_or_default();
    // A pane that became another harness since the note was left (Claude's controller leaves none) is not that provider's.
    if crate::backend::obj::meta_get_string(&meta, "agentProvider", "") != launch.provider {
        return;
    }
    let zone = crate::backend::agent_session::agent_zone_for_block_meta(&meta);
    let start = segs::Start {
        segment_id: String::new(),
        agent_uid: launch.agent_uid.clone(),
        definition_id: Some(crate::backend::obj::meta_get_string(&meta, "agentId", "")).filter(|d| !d.is_empty()),
        provider: launch.provider.clone(),
        config_dir: launch.config_dir.clone(),
        provider_session_id: Some(sid.to_string()),
        cwd: launch.cwd.clone(),
        channel: crate::backend::reactive::registry::local_channel_id(),
        agentmux_version: crate::backend::base::get_version().to_string(),
        block_id: block_id.to_string(),
        byte_start: zone.as_deref().and_then(|z| gfs.line_state(z, crate::backend::agent_session::OUTPUT_FILE).ok().flatten().map(|s| s.size)),
        zone,
        started_at_ms: agentmux_common::time::now_ms(),
        continuity_rung: segs::Rung::Fresh,
        predecessor_segment_id: None,
        lease_epoch: None,
        identity_key: None,
        forked_from: None,
    };
    if let Err(e) = segs::record_start(gfs, start) {
        tracing::warn!(block_id = %block_id, provider = %launch.provider, error = %e, "continuity: a session of a harness other than Claude was not recorded");
    }
}

#[cfg(test)]
#[path = "launch_note_tests.rs"]
mod tests;
