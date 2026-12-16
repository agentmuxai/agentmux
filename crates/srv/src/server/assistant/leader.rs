// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The leader of a connected assistant (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D1 and D2): the one agent it may
//! message, and the one that may answer it.
//!
//! A connection has one leader, kept per connection in a file in the config folder. The choice is deterministic: the leaders
//! of this computer (the agents whose seat says leader), sorted by name, the first one. It is written the first time it is
//! needed, so it does not change when another leader is added later, and it is kept while that agent still exists.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::server::AppState;

const FILE_NAME: &str = "assistant-leaders.json";

fn path() -> PathBuf {
    crate::backend::base::get_mux_config_dir().join(FILE_NAME)
}

/// The leaders `path` holds, by connection id; none when there is no file or it cannot be read.
fn read_file(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = std::fs::read(path) else { return BTreeMap::new() };
    let v = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    v.as_ref()
        .and_then(|v| v.get("leaders"))
        .and_then(|m| m.as_object())
        .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default()
}

fn slot() -> MutexGuard<'static, BTreeMap<String, String>> {
    static S: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    // A test never reads or writes the real config folder.
    S.get_or_init(|| Mutex::new(if cfg!(test) { BTreeMap::new() } else { read_file(&path()) })).lock().unwrap_or_else(|p| p.into_inner())
}

/// The agents whose seat is leader, as route ids, sorted by name.
pub(super) fn leader_ids(state: &AppState) -> Vec<String> {
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    let mut leaders: Vec<(String, String)> = defs
        .iter()
        .filter(|d| state.mstore.agent_seat_get(&d.id).is_some_and(|s| s.role == "leader"))
        .map(|d| (d.name.to_lowercase(), d.slug.clone()))
        .filter(|(_, slug)| crate::backend::reactive::sanitize::validate_agent_id(slug))
        .collect();
    leaders.sort();
    leaders.into_iter().map(|(_, slug)| slug).collect()
}

/// Whether an agent of this computer has this route id.
fn exists(state: &AppState, slug: &str) -> bool {
    state.mstore.agent_def_list().unwrap_or_default().iter().any(|d| d.slug == slug)
}

/// The leader of the connection: the one recorded while that agent still exists, else the deterministic choice, which is then
/// recorded. `None` when this computer has no leader.
pub(super) fn leader_of(state: &AppState, connection_id: &str) -> Option<String> {
    if let Some(kept) = slot().get(connection_id).cloned() {
        if exists(state, &kept) {
            return Some(kept);
        }
    }
    let chosen = leader_ids(state).into_iter().next()?;
    let _ = record(connection_id, &chosen);
    Some(chosen)
}

/// Writes the connection's leader down. Kept before it is applied: one that could not be written is not recorded.
pub(super) fn record(connection_id: &str, leader: &str) -> Result<(), String> {
    if !crate::backend::reactive::sanitize::validate_agent_id(leader) {
        return Err("that is not an agent id".to_string());
    }
    let mut all = slot();
    let mut next = all.clone();
    next.insert(connection_id.to_string(), leader.to_string());
    if !cfg!(test) {
        let body = serde_json::json!({ "leaders": next });
        std::fs::write(path(), body.to_string()).map_err(|e| format!("could not keep the leader: {e}"))?;
    }
    *all = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leaders_file_is_read_as_names_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("assistant-leaders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_file(&dir.join("missing.json")).is_empty());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "nope").unwrap();
        assert!(read_file(&bad).is_empty());
        let good = dir.join("good.json");
        std::fs::write(&good, r#"{"leaders":{"conn_a":"agenty","conn_b":3}}"#).unwrap();
        assert_eq!(read_file(&good), [("conn_a".to_string(), "agenty".to_string())].into_iter().collect());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recorded_leader_must_be_an_agent_id() {
        assert!(record("conn_LeaderT1", "agenty").is_ok());
        assert!(record("conn_LeaderT1", "assistant:conn_x").is_err());
        assert!(record("conn_LeaderT1", "").is_err());
        assert_eq!(slot().get("conn_LeaderT1").map(String::as_str), Some("agenty"));
    }
}
